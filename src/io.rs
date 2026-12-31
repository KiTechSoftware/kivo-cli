use crate::args::{Args, Failure, Outcome};
use kivo::{ConversionOptions, Limits};
use serde_json::Value;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

pub struct Input {
    pub bytes: Vec<u8>,
    pub identity: String,
    path: Option<PathBuf>,
}

fn bounded(reader: impl Read, limit: usize) -> Outcome<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(Failure::io)?;
    if bytes.len() > limit {
        return Err(Failure::resource());
    }
    Ok(bytes)
}
fn read_file(path: &Path, limit: usize) -> Outcome<Vec<u8>> {
    let file = File::open(path).map_err(Failure::io)?;
    if !file.metadata().map_err(Failure::io)?.is_file() {
        return Err(Failure::usage("expected a regular file"));
    }
    bounded(file, limit)
}
pub fn input(name: &str, limit: usize) -> Outcome<Input> {
    if name == "-" {
        return Ok(Input {
            bytes: bounded(std::io::stdin().lock(), limit)?,
            identity: String::new(),
            path: None,
        });
    }
    let path = PathBuf::from(name);
    let identity = fs::canonicalize(&path)
        .map_err(Failure::io)?
        .to_string_lossy()
        .into_owned();
    Ok(Input {
        bytes: read_file(&path, limit)?,
        identity,
        path: Some(path),
    })
}
fn config(name: &str) -> Outcome<Value> {
    let bytes = read_file(Path::new(name), 1 << 20)?;
    serde_json::from_slice(&bytes).map_err(Failure::json)
}
pub fn limits(name: Option<&str>) -> Outcome<Limits> {
    let Some(name) = name else {
        return Ok(Limits::default());
    };
    let overrides = config(name)?;
    let overrides = overrides
        .as_object()
        .ok_or_else(|| Failure::usage("limits must be a JSON object"))?;
    let mut defaults = serde_json::to_value(Limits::default()).map_err(Failure::json)?;
    let map = defaults.as_object_mut().unwrap();
    for (key, value) in overrides {
        if !map.contains_key(key) {
            return Err(Failure::usage(format!("unknown limit {key}")));
        }
        map.insert(key.clone(), value.clone());
    }
    serde_json::from_value(defaults).map_err(Failure::json)
}
pub fn json_options(name: Option<&str>) -> Outcome<ConversionOptions> {
    match name {
        Some(name) => {
            let value = config(name)?;
            let map = value
                .as_object()
                .ok_or_else(|| Failure::usage("conversion options must be a JSON object"))?;
            if let Some(key) = map.keys().find(|k| {
                !matches!(
                    k.as_str(),
                    "mode"
                        | "attributes"
                        | "namedElements"
                        | "namespaces"
                        | "namespaceWrapper"
                        | "omitAttributes"
                        | "unordered"
                        | "vocabulary"
                        | "selectedNode"
                )
            }) {
                return Err(Failure::usage(format!("unknown conversion option {key}")));
            }
            serde_json::from_value(value).map_err(Failure::json)
        }
        None => Ok(ConversionOptions::default()),
    }
}

/// Serialize CLI JSON output without allowing the output buffer to exceed its budget.
pub fn json_output(value: &Value, limit: usize) -> Outcome<Vec<u8>> {
    struct Bounded {
        bytes: Vec<u8>,
        limit: usize,
        exceeded: bool,
    }
    impl Write for Bounded {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if bytes.len() > self.limit.saturating_sub(self.bytes.len()) {
                self.exceeded = true;
                return Err(std::io::Error::other("output limit"));
            }
            self.bytes.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut out = Bounded {
        bytes: Vec::new(),
        limit,
        exceeded: false,
    };
    let result = serde_json::to_writer_pretty(&mut out, value);
    if out.exceeded {
        return Err(Failure::output_resource());
    }
    result.map_err(Failure::json)?;
    out.write_all(b"\n")
        .map_err(|_| Failure::output_resource())?;
    Ok(out.bytes)
}

/// Write only on explicit request, using a same-directory temporary file.
pub fn output(args: &Args, input: &Input, bytes: Vec<u8>) -> Outcome<Vec<u8>> {
    if !args.has("write") {
        return Ok(bytes);
    }
    let path = input
        .path
        .as_ref()
        .ok_or_else(|| Failure::usage("--write requires an input file"))?;
    let meta = fs::symlink_metadata(path).map_err(Failure::io)?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err(Failure::usage(
            "--write requires a regular, non-symlink file",
        ));
    }
    if read_file(path, input.bytes.len())? != input.bytes {
        return Err(Failure::usage("input changed before writing"));
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = None;
    for i in 0..100 {
        let candidate = parent.join(format!(".kivo-{}-{i}.tmp", std::process::id()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                temp = Some((candidate, file));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Failure::io(e)),
        }
    }
    let (tmp, mut file) = temp.ok_or_else(|| Failure::usage("cannot create temporary file"))?;
    let result: Outcome<()> = (|| {
        file.write_all(&bytes).map_err(Failure::io)?;
        file.set_permissions(meta.permissions())
            .map_err(Failure::io)?;
        file.sync_all().map_err(Failure::io)?;
        drop(file);
        fs::rename(&tmp, path).map_err(Failure::io)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result?;
    Ok(vec![])
}
