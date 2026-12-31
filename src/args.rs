use serde_json::json;
use std::collections::BTreeMap;

pub type Outcome<T> = Result<T, Failure>;

#[derive(Debug)]
pub struct Failure {
    status: i32,
    code: &'static str,
    message: String,
    diagnostics: Option<Vec<kivo::Diagnostic>>,
}
impl Failure {
    pub fn usage(message: impl Into<String>) -> Self {
        Self {
            status: 2,
            code: "KIVO_CLI_USAGE",
            message: message.into(),
            diagnostics: None,
        }
    }
    pub fn io(e: std::io::Error) -> Self {
        Self {
            status: 1,
            code: "KIVO_CLI_IO",
            message: e.to_string(),
            diagnostics: None,
        }
    }
    pub fn json(e: serde_json::Error) -> Self {
        Self {
            status: 2,
            code: "KIVO_CLI_OPTIONS",
            message: e.to_string(),
            diagnostics: None,
        }
    }
    pub fn check() -> Self {
        Self {
            status: 3,
            code: "KIVO_CLI_FORMAT",
            message: "source is not formatted".into(),
            diagnostics: None,
        }
    }
    pub fn resource() -> Self {
        Self {
            status: 1,
            code: "KIVO_RESOURCE",
            message: "input exceeds the configured byte limit".into(),
            diagnostics: None,
        }
    }
    pub fn output_resource() -> Self {
        Self {
            status: 1,
            code: "KIVO_RESOURCE",
            message: "output exceeds the configured byte limit".into(),
            diagnostics: None,
        }
    }
    pub fn status(&self) -> i32 {
        self.status
    }
    pub fn report(&self, json_output: bool) {
        if json_output {
            let value = match &self.diagnostics {
                Some(ds) => json!({"diagnostics": ds}),
                None => {
                    json!({"diagnostics": [{"code": self.code, "phase": "cli", "path": [], "message": self.message}]})
                }
            };
            eprintln!("{value}");
        } else if let Some(ds) = &self.diagnostics {
            for d in ds {
                eprintln!("{}: {}", d.code, d.message);
            }
        } else {
            eprintln!("{}: {}", self.code, self.message);
        }
    }
}
impl From<kivo::Error> for Failure {
    fn from(e: kivo::Error) -> Self {
        Self {
            status: 1,
            code: "KIVO_CLI",
            message: e.to_string(),
            diagnostics: Some(e.0),
        }
    }
}

pub struct Args {
    pub command: String,
    flags: BTreeMap<String, Vec<String>>,
    positional: Vec<String>,
}
impl Args {
    pub fn parse(raw: &[String]) -> Outcome<Self> {
        let command = raw
            .first()
            .ok_or_else(|| Failure::usage("missing command"))?
            .clone();
        let allowed: &[&str] = match command.as_str() {
            "validate" => &["schema", "mapping", "require-schema"],
            "convert" => &["from", "to", "lossless", "unordered", "options"],
            "fmt" => &["mode", "canonical", "check", "write"],
            "inspect" => &[],
            "get" => &["native-path"],
            "set" => &["value", "write", "native-path", "discard-schema"],
            "remove" => &["write", "native-path", "discard-schema"],
            _ => return Err(Failure::usage("unknown command; use --help")),
        };
        let global = [
            "allow-import",
            "allow-schema",
            "allow-context",
            "limits",
            "spec-version",
            "diagnostics",
        ];
        let bools = [
            "require-schema",
            "lossless",
            "unordered",
            "canonical",
            "check",
            "write",
            "native-path",
            "discard-schema",
        ];
        let repeat = ["allow-import", "allow-schema", "allow-context", "schema"];
        let mut flags: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut positional = Vec::new();
        let mut i = 1;
        let mut end = false;
        while i < raw.len() {
            let arg = &raw[i];
            if !end && arg == "--" {
                end = true;
                i += 1;
                continue;
            }
            if !end && arg.starts_with("--") {
                let name = &arg[2..];
                if !allowed.contains(&name) && !global.contains(&name) {
                    return Err(Failure::usage(format!(
                        "unknown option {arg} for {command}"
                    )));
                }
                if flags.contains_key(name) && !repeat.contains(&name) {
                    return Err(Failure::usage(format!("duplicate option {arg}")));
                }
                let value = if bools.contains(&name) {
                    String::new()
                } else {
                    i += 1;
                    let v = raw
                        .get(i)
                        .ok_or_else(|| Failure::usage(format!("{arg} requires a value")))?;
                    if v.starts_with("--") {
                        return Err(Failure::usage(format!("{arg} requires a value")));
                    }
                    v.clone()
                };
                flags.entry(name.into()).or_default().push(value);
            } else {
                positional.push(arg.clone());
            }
            i += 1;
        }
        let n = if matches!(command.as_str(), "get" | "set" | "remove") {
            2
        } else {
            1
        };
        if positional.len() > n || (n == 2 && positional.len() != 2) {
            return Err(Failure::usage(
                "expected [file|-], followed by a path for get/set/remove",
            ));
        }
        let a = Self {
            command,
            flags,
            positional,
        };
        if !matches!(a.one("diagnostics").unwrap_or("text"), "text" | "json") {
            return Err(Failure::usage("diagnostics must be text or json"));
        }
        if a.has("canonical") && a.has("mode") || a.has("check") && a.has("write") {
            return Err(Failure::usage("incompatible formatting options"));
        }
        Ok(a)
    }
    pub fn has(&self, k: &str) -> bool {
        self.flags.contains_key(k)
    }
    pub fn one(&self, k: &str) -> Option<&str> {
        self.flags
            .get(k)
            .and_then(|v| v.first())
            .map(String::as_str)
    }
    pub fn many(&self, k: &str) -> impl Iterator<Item = &str> {
        self.flags.get(k).into_iter().flatten().map(String::as_str)
    }
    pub fn file(&self) -> &str {
        self.positional.first().map(String::as_str).unwrap_or("-")
    }
    pub fn path(&self) -> Outcome<&str> {
        self.positional
            .get(1)
            .map(String::as_str)
            .ok_or_else(|| Failure::usage("missing path"))
    }
}
