use crate::args::{Failure, Outcome};
use kivo::{Kind, Name, Value};
use serde_json::Value as Json;

#[derive(Clone)]
pub enum Segment {
    Pointer(String),
    Property(Name),
    Attribute(Name),
    Index(usize),
}

pub fn path(s: &str, native: bool) -> Outcome<Vec<Segment>> {
    if native {
        let json: Json = serde_json::from_str(s).map_err(Failure::json)?;
        let parts = json
            .as_array()
            .ok_or_else(|| Failure::usage("native path must be an array"))?;
        return parts
            .iter()
            .map(|part| {
                let obj = part
                    .as_object()
                    .ok_or_else(|| Failure::usage("invalid native path segment"))?;
                let kind = part["kind"]
                    .as_str()
                    .ok_or_else(|| Failure::usage("missing segment kind"))?;
                if kind == "index" && obj.len() == 2 {
                    let n = part["index"]
                        .as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .ok_or_else(|| Failure::usage("invalid native index"))?;
                    return Ok(Segment::Index(n));
                }
                if !matches!(kind, "property" | "attribute") || obj.len() != 2 {
                    return Err(Failure::usage("invalid native path segment"));
                }
                let name = part["name"]
                    .as_object()
                    .ok_or_else(|| Failure::usage("missing native name"))?;
                if name
                    .keys()
                    .any(|k| !matches!(k.as_str(), "local" | "namespace"))
                {
                    return Err(Failure::usage("unknown native name field"));
                }
                let local = name
                    .get("local")
                    .and_then(Json::as_str)
                    .ok_or_else(|| Failure::usage("missing local name"))?;
                let namespace = match name.get("namespace") {
                    Some(v) => v
                        .as_str()
                        .ok_or_else(|| Failure::usage("invalid namespace"))?,
                    None => "",
                };
                let n = Name {
                    local: local.into(),
                    namespace: namespace.into(),
                };
                Ok(if kind == "property" {
                    Segment::Property(n)
                } else {
                    Segment::Attribute(n)
                })
            })
            .collect();
    }
    if s.is_empty() {
        return Ok(vec![]);
    }
    if !s.starts_with('/') {
        return Err(Failure::usage("path must be a JSON Pointer"));
    }
    s[1..]
        .split('/')
        .map(|part| {
            let mut out = String::new();
            let mut chars = part.chars();
            while let Some(c) = chars.next() {
                if c != '~' {
                    out.push(c);
                    continue;
                }
                out.push(match chars.next() {
                    Some('0') => '~',
                    Some('1') => '/',
                    _ => return Err(Failure::usage("invalid JSON Pointer escape")),
                });
            }
            Ok(Segment::Pointer(out))
        })
        .collect()
}
fn index(s: &str) -> Outcome<usize> {
    if s.is_empty() || (s.len() > 1 && s.starts_with('0')) || !s.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(Failure::usage("invalid array index"));
    }
    s.parse()
        .map_err(|_| Failure::usage("array index out of range"))
}
fn normalized(v: &Value, key: &Segment) -> Outcome<Segment> {
    Ok(match key {
        Segment::Pointer(s) => match v.kind {
            Kind::Object(_) => Segment::Property(Name::local(s)),
            Kind::Array(_) => Segment::Index(index(s)?),
            _ => return Err(Failure::usage("path traverses a scalar")),
        },
        other => other.clone(),
    })
}
fn child<'a>(v: &'a Value, key: &Segment) -> Outcome<&'a Value> {
    let found = match normalized(v, key)? {
        Segment::Property(n) => match &v.kind {
            Kind::Object(m) => m.get(&n),
            _ => None,
        },
        Segment::Attribute(n) => v.attributes.get(&n),
        Segment::Index(i) => match &v.kind {
            Kind::Array(a) => a.get(i).map(|(_, x)| x),
            _ => None,
        },
        Segment::Pointer(_) => unreachable!(),
    };
    found.ok_or_else(|| Failure::usage("path not found"))
}
fn child_mut<'a>(v: &'a mut Value, key: &Segment) -> Outcome<&'a mut Value> {
    let found = match normalized(v, key)? {
        Segment::Property(n) => match &mut v.kind {
            Kind::Object(m) => m.get_mut(&n),
            _ => None,
        },
        Segment::Attribute(n) => v.attributes.get_mut(&n),
        Segment::Index(i) => match &mut v.kind {
            Kind::Array(a) => a.get_mut(i).map(|(_, x)| x),
            _ => None,
        },
        Segment::Pointer(_) => unreachable!(),
    };
    found.ok_or_else(|| Failure::usage("path not found"))
}
pub fn get<'a>(mut v: &'a Value, path: &[Segment]) -> Outcome<&'a Value> {
    for key in path {
        v = child(v, key)?;
    }
    Ok(v)
}
fn parent<'a, 'b>(
    mut v: &'a mut Value,
    path: &'b [Segment],
) -> Outcome<(&'a mut Value, &'b Segment)> {
    let (last, rest) = path
        .split_last()
        .ok_or_else(|| Failure::usage("empty path"))?;
    for key in rest {
        v = child_mut(v, key)?;
    }
    Ok((v, last))
}
pub fn set(root: &mut Value, path: &[Segment], value: Value) -> Outcome<()> {
    if path.is_empty() {
        *root = value;
        return Ok(());
    }
    let (v, key) = parent(root, path)?;
    if matches!(key, Segment::Pointer(s) if s == "-")
        && let Kind::Array(a) = &mut v.kind
    {
        a.push((None, value));
        return Ok(());
    }
    match normalized(v, key)? {
        Segment::Property(n) => match &mut v.kind {
            Kind::Object(m) => {
                m.insert(n, value);
            }
            _ => return Err(Failure::usage("property requires an object")),
        },
        Segment::Attribute(n) => {
            v.attributes.insert(n, value);
        }
        Segment::Index(i) => match &mut v.kind {
            Kind::Array(a) => {
                a.get_mut(i)
                    .ok_or_else(|| Failure::usage("index out of range"))?
                    .1 = value;
            }
            _ => return Err(Failure::usage("index requires an array")),
        },
        Segment::Pointer(_) => unreachable!(),
    }
    Ok(())
}
pub fn remove(root: &mut Value, path: &[Segment]) -> Outcome<()> {
    let (v, key) = parent(root, path)?;
    match normalized(v, key)? {
        Segment::Property(n) => match &mut v.kind {
            Kind::Object(m) => {
                m.remove(&n)
                    .ok_or_else(|| Failure::usage("property not found"))?;
            }
            _ => return Err(Failure::usage("property requires an object")),
        },
        Segment::Attribute(n) => {
            v.attributes
                .remove(&n)
                .ok_or_else(|| Failure::usage("attribute not found"))?;
        }
        Segment::Index(i) => match &mut v.kind {
            Kind::Array(a) if i < a.len() => {
                a.remove(i);
            }
            _ => return Err(Failure::usage("index out of range")),
        },
        Segment::Pointer(_) => unreachable!(),
    }
    Ok(())
}
