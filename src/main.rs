mod args;
mod edit;
mod io;

use args::{Args, Failure, Outcome};
use kivo::{
    canonical, decode_external, encode_external, format, read_document, validate, with_limits,
    Association, ConversionOptions, FileGrant, FileResolver, FormatMode, Limits, Options,
    ResourceKind,
};
use std::{path::PathBuf, sync::Arc};

const HELP: &str = "\
Kivo CLI (language specification 1.0)
Usage: kivo <command> [options] [file|-] [path]

Commands:
  validate  Resolve and validate against associated or explicit schemas
  convert   Convert between kivo, json, jsonld, xml, yaml and toml
  fmt       Format source (--mode standard|inline|compact, or --canonical)
  inspect   Print the resolved native envelope as JSON
  get       Print the canonical value at a JSON Pointer
  set       Set a value at a JSON Pointer (--value KIVO)
  remove    Remove a value at a JSON Pointer

Options:
  --allow-import DIR   Authorise imports under DIR (repeatable)
  --allow-schema DIR   Authorise schemas under DIR (repeatable)
  --allow-context DIR  Authorise JSON-LD contexts under DIR (repeatable)
  --schema FILE        Associate a schema with validate (repeatable)
  --mapping PROFILE    native (default) or json-compatible for validation
  --require-schema     Fail validation if no schema is associated
  --from FORMAT        Conversion input format (default kivo)
  --to FORMAT          Conversion output format
  --lossless           Use lossless conversion
  --unordered          Allow unordered JSON-LD conversion
  --options FILE       JSON conversion options (including vocabulary mappings)
  --mode MODE          Source formatting mode
  --canonical          Resolve and canonically serialise for fmt
  --check              Check fmt output without writing
  --write              Replace the input file for fmt, set or remove
  --value KIVO         Kivo expression for set
  --native-path        Interpret path as a JSON array of tagged native segments
  --discard-schema     Allow set/remove to drop schema associations
  --limits FILE        JSON object overriding resource budgets
  --spec-version VER   Language version (default 1.0)
  --diagnostics FORMAT text (default) or json, on stderr
  --help, -h           Show help
  --version, -V        Show CLI version

Input defaults to stdin. File access for imports, schemas and contexts is denied
unless explicitly authorised. Paths for get/set/remove use JSON Pointer syntax.
";

fn run(a: Args) -> Outcome<Vec<u8>> {
    let limits = io::limits(a.one("limits"))?;
    with_limits(limits, || Ok(execute(&a, limits))).map_err(Failure::from)?
}

fn execute(a: &Args, limits: Limits) -> Outcome<Vec<u8>> {
    let input = io::input(a.file(), limits.source_bytes)?;
    let mut grants = Vec::new();
    for (flag, kind) in [
        ("allow-import", ResourceKind::Import),
        ("allow-schema", ResourceKind::Schema),
        ("allow-context", ResourceKind::Context),
    ] {
        for path in a.many(flag) {
            grants.push(FileGrant {
                kind,
                path: PathBuf::from(path),
            });
        }
    }
    let mut associations = Vec::new();
    for path in a.many("schema") {
        let path = std::fs::canonicalize(path).map_err(Failure::io)?;
        let format = match path.extension().and_then(|s| s.to_str()) {
            Some("json") => "json",
            Some("kivo") => "kivo",
            _ => return Err(Failure::usage("--schema requires a .json or .kivo file")),
        };
        grants.push(FileGrant {
            kind: ResourceKind::Schema,
            path: path.clone(),
        });
        associations.push(Association {
            format: format.into(),
            location: path.to_string_lossy().into_owned(),
            native: None,
            json: None,
        });
    }
    let opts = Options {
        version: a.one("spec-version").unwrap_or("1.0").into(),
        identity: input.identity.clone(),
        resolver: if grants.is_empty() {
            None
        } else {
            Some(Arc::new(FileResolver::new(grants)?))
        },
    };
    if opts.version != "1.0" {
        return Err(Failure::usage(
            "unsupported specification version (expected 1.0)",
        ));
    }
    let cmd = a.command.as_str();
    if cmd == "fmt" && !a.has("canonical") {
        let mode = match a.one("mode").unwrap_or("standard") {
            "standard" | "Standard" => FormatMode::Standard,
            "inline" | "Inline" => FormatMode::Inline,
            "compact" | "Compact" => FormatMode::Compact,
            _ => return Err(Failure::usage("invalid formatting mode")),
        };
        let output = format(&input.bytes, mode)?.into_bytes();
        if a.has("check") {
            return if output == input.bytes {
                Ok(vec![])
            } else {
                Err(Failure::check())
            };
        }
        return io::output(a, &input, output);
    }
    if cmd == "convert" {
        let from = a.one("from").unwrap_or("kivo");
        let to = a
            .one("to")
            .ok_or_else(|| Failure::usage("convert requires --to"))?;
        for f in [from, to] {
            if !matches!(f, "kivo" | "json" | "jsonld" | "xml" | "yaml" | "toml") {
                return Err(Failure::usage("unsupported conversion format"));
            }
        }
        let mut options: ConversionOptions = io::json_options(a.one("options"))?;
        if a.has("lossless") {
            options.mode = "lossless".into();
        }
        if a.has("unordered") {
            options.unordered = true;
        }
        if options.unordered && from != "jsonld" && to != "jsonld" {
            return Err(Failure::usage("--unordered requires JSON-LD conversion"));
        }
        let value = if from == "kivo" {
            read_document(&input.bytes, opts)?.root
        } else {
            decode_external(&input.bytes, from, &options, &opts)?
        };
        return if to == "kivo" {
            Ok(canonical(&value)?.into_bytes())
        } else {
            Ok(encode_external(&value, to, &options)?)
        };
    }
    let doc = read_document(&input.bytes, opts)?;
    match cmd {
        "validate" => {
            if a.has("require-schema") && doc.schemas.is_empty() && associations.is_empty() {
                return Err(Failure::usage("no schema associated"));
            }
            let mapping = a.one("mapping").unwrap_or("native");
            if !matches!(mapping, "native" | "json-compatible") {
                return Err(Failure::usage("invalid validation mapping"));
            }
            validate(&doc, &associations, mapping)?;
            Ok(vec![])
        }
        "fmt" => {
            if a.has("check") {
                return if canonical(&doc.root)?.as_bytes() == input.bytes {
                    Ok(vec![])
                } else {
                    Err(Failure::check())
                };
            }
            io::output(a, &input, canonical(&doc.root)?.into_bytes())
        }
        "inspect" => io::json_output(&doc.root.envelope(), limits.expansion_bytes),
        "get" => {
            let path = edit::path(a.path()?, a.has("native-path"))?;
            Ok(canonical(edit::get(&doc.root, &path)?)?.into_bytes())
        }
        "set" | "remove" => {
            if !doc.schemas.is_empty() && !a.has("discard-schema") {
                return Err(Failure::usage(
                    "editing resolved data would discard schema associations; use --discard-schema to proceed",
                ));
            }
            let path = edit::path(a.path()?, a.has("native-path"))?;
            let mut root = doc.root;
            if cmd == "set" {
                let expr = a
                    .one("value")
                    .ok_or_else(|| Failure::usage("set requires --value"))?;
                let source = format!("value = {expr}\n");
                let value_doc = read_document(source.as_bytes(), Options::default())?;
                let value = value_doc
                    .root
                    .get("value")
                    .ok_or_else(|| Failure::usage("invalid value"))?;
                if !matches!(&value_doc.root.kind, kivo::Kind::Object(m) if m.len() == 1)
                    || !value_doc.schemas.is_empty()
                {
                    return Err(Failure::usage("--value must contain one expression"));
                }
                edit::set(&mut root, &path, value.clone())?;
            } else {
                edit::remove(&mut root, &path)?;
            }
            io::output(a, &input, canonical(&root)?.into_bytes())
        }
        _ => unreachable!(),
    }
}

fn main() {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    if raw.is_empty() || raw.iter().any(|s| s == "--help" || s == "-h") {
        print!("{HELP}");
        return;
    }
    if raw.len() == 1 && matches!(raw[0].as_str(), "--version" | "-V") {
        println!("kivo {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let json = raw
        .windows(2)
        .any(|w| w[0] == "--diagnostics" && w[1] == "json");
    let result = Args::parse(&raw).and_then(run);
    let result = result.and_then(|out| {
        use std::io::Write;
        std::io::stdout()
            .lock()
            .write_all(&out)
            .map_err(Failure::io)
    });
    if let Err(error) = result {
        error.report(json);
        std::process::exit(error.status());
    }
}
