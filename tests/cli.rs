use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "kivo-cli-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn file(&self, name: &str, data: &str) -> String {
        let path = self.0.join(name);
        fs::write(&path, data).unwrap();
        path.to_str().unwrap().into()
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn run(args: &[&str], input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_kivo"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}
fn ok(args: &[&str], input: &[u8]) -> Vec<u8> {
    let out = run(args, input);
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stderr.is_empty());
    out.stdout
}
fn code(out: &Output) -> i32 {
    out.status.code().unwrap()
}

#[test]
fn help_errors_and_diagnostics() {
    assert!(String::from_utf8(ok(&["--help"], b""))
        .unwrap()
        .contains("convert"));
    assert!(String::from_utf8(ok(&["--version"], b""))
        .unwrap()
        .contains(env!("CARGO_PKG_VERSION")));
    assert_eq!(code(&run(&["unknown"], b"")), 2);
    assert_eq!(code(&run(&["fmt", "--mode", "invalid"], b"x = 1")), 2);
    assert_eq!(code(&run(&["fmt", "--check"], b"x=1")), 3);
    assert_eq!(
        code(&run(&["validate", "--spec-version", "2.0"], b"x = 1")),
        2
    );
    let out = run(&["validate", "--diagnostics", "json"], b"x = [");
    assert_eq!(code(&out), 1);
    assert!(out.stdout.is_empty());
    let diag: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(diag["diagnostics"][0]["code"], "KIVO_SYNTAX");
    assert_eq!(code(&run(&["validate", "--require-schema"], b"x = 1")), 2);
}

#[test]
fn formatting_modes_and_writes() {
    let source = b"// note\nserver={port=0x1f90,host='localhost'}\n";
    for mode in ["standard", "inline", "compact"] {
        let formatted = ok(&["fmt", "--mode", mode], source);
        assert!(String::from_utf8_lossy(&formatted).contains("// note"));
        assert_eq!(ok(&["fmt", "--mode", mode], &formatted), formatted);
        assert!(ok(&["fmt", "--mode", mode, "--check"], &formatted).is_empty());
    }
    let dir = Dir::new();
    let file = dir.file("app.kivo", std::str::from_utf8(source).unwrap());
    assert!(ok(&["fmt", "--write", &file], b"").is_empty());
    assert_ne!(fs::read(&file).unwrap(), source);
    assert_eq!(code(&run(&["fmt", "--write"], source)), 2);
    let canonical = ok(&["fmt", "--canonical"], source);
    assert!(!String::from_utf8_lossy(&canonical).contains("// note"));
    assert!(ok(&["fmt", "--canonical", "--check"], &canonical).is_empty());
}

#[test]
fn schema_validation_and_authority() {
    let dir = Dir::new();
    let schema = dir.file("schema.json", r#"{"type":"object","properties":{"port":{"type":"integer","minimum":1}},"required":["port"]}"#);
    assert_eq!(
        code(&run(&["validate", "--schema", &schema], b"port = 1")),
        1
    );
    ok(
        &[
            "validate",
            "--schema",
            &schema,
            "--mapping",
            "json-compatible",
        ],
        b"port = 1",
    );
    let out = run(
        &[
            "validate",
            "--schema",
            &schema,
            "--mapping",
            "json-compatible",
            "--diagnostics",
            "json",
        ],
        b"port = 0",
    );
    assert_eq!(code(&out), 1);
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stderr).unwrap()["diagnostics"][0]["code"],
        "KIVO_VALIDATION"
    );
    let native = dir.file(
        "native.kivo",
        r#"{type = "object", properties = {port = {required = true}}}"#,
    );
    ok(&["validate", "--schema", &native], b"port = 1");
    assert_eq!(code(&run(&["validate", "--schema", &native], b"x = 1")), 1);
    let dep = dir.file("defaults.kivo", "pub define port = 8080\n");
    let app = dir.file(
        "app.kivo",
        "import { port } from \"defaults\"\nport = $port\n",
    );
    let denied = run(&["inspect", &app], b"");
    assert_eq!(code(&denied), 1);
    assert!(String::from_utf8_lossy(&denied.stderr).contains("KIVO_AUTHORITY"));
    let out = ok(&["get", "--allow-import", &dep, &app, "/port"], b"");
    assert_eq!(out, b"8080\n");
}

#[test]
fn nested_schema_requires_explicit_authority() {
    let dir = Dir::new();
    let schema = dir.file("schema.json", r#"{"$ref":"shared.json"}"#);
    dir.file(
        "shared.json",
        r#"{"type":"object","properties":{"port":{"minimum":1}}}"#,
    );
    let denied = run(
        &[
            "validate",
            "--schema",
            &schema,
            "--mapping",
            "json-compatible",
        ],
        b"port = 2",
    );
    assert_eq!(code(&denied), 1);
    let root = dir.0.to_str().unwrap();
    ok(
        &[
            "validate",
            "--schema",
            &schema,
            "--allow-schema",
            root,
            "--mapping",
            "json-compatible",
        ],
        b"port = 2",
    );
    assert_eq!(
        code(&run(
            &[
                "validate",
                "--schema",
                &schema,
                "--allow-schema",
                root,
                "--mapping",
                "json-compatible"
            ],
            b"port = 0"
        )),
        1
    );
}

#[test]
fn external_roundtrips() {
    let dir = Dir::new();
    let options = dir.file("options.json", r#"{"vocabulary":[{"name":{"local":"person"},"iri":"https://example.org/person","role":"property"},{"name":{"local":"name"},"iri":"https://example.org/name","role":"property"}]}"#);
    let source = b"person { name = \"Alice\" }\n";
    let expected = ok(&["fmt", "--canonical"], source);
    for fmt in ["json", "jsonld", "xml", "yaml", "toml"] {
        for lossless in [false, true] {
            let mut encode = vec!["convert", "--to", fmt];
            let mut decode = vec!["convert", "--from", fmt, "--to", "kivo"];
            if fmt == "jsonld" {
                encode.extend(["--options", &options]);
                decode.extend(["--options", &options]);
            }
            if lossless {
                encode.push("--lossless");
                decode.push("--lossless");
            }
            let data = ok(&encode, source);
            let result = ok(&decode, &data);
            assert_eq!(result, expected, "{fmt}, lossless={lossless}");
        }
    }
    assert_eq!(code(&run(&["convert", "--to", "unknown"], source)), 2);
    assert_eq!(
        code(&run(&["convert", "--to", "json", "--unordered"], source)),
        2
    );
}

#[test]
fn edit_paths_and_metadata() {
    let source = b"server = {port = 8080, tags = [\"a\", \"b\"]}\n";
    assert_eq!(ok(&["get", "-", "/server/port"], source), b"8080\n");
    let updated = ok(&["set", "-", "/server/tags/-", "--value", "\"c\""], source);
    assert_eq!(ok(&["get", "-", "/server/tags/2"], &updated), b"\"c\"\n");
    let removed = ok(&["remove", "-", "/server/tags/0"], &updated);
    assert_eq!(ok(&["get", "-", "/server/tags/0"], &removed), b"\"b\"\n");
    assert_eq!(code(&run(&["get", "-", "/server/tags/01"], source)), 2);
    assert_eq!(code(&run(&["get", "-", "/bad~2"], source)), 2);
    let path = r#"[{"kind":"property","name":{"local":"title"}},{"kind":"attribute","name":{"local":"lang"}}]"#;
    let modified = ok(
        &["set", "-", path, "--native-path", "--value", "\"en\""],
        b"title = \"Hi\"\n",
    );
    assert_eq!(
        ok(&["get", "-", path, "--native-path"], &modified),
        b"\"en\"\n"
    );
    let removed = ok(&["remove", "-", path, "--native-path"], &modified);
    assert_eq!(
        code(&run(&["get", "-", path, "--native-path"], &removed)),
        2
    );
    let escaped = b"\"a/b~c\" = 1\n";
    assert_eq!(ok(&["get", "-", "/a~1b~0c"], escaped), b"1\n");
    let dir = Dir::new();
    let file = dir.file("app.kivo", "x = 1\n");
    ok(&["set", &file, "/x", "--value", "2", "--write"], b"");
    assert_eq!(ok(&["get", &file, "/x"], b""), b"2\n");
    let namespaced = b"namespace ex = \"https://example.org/\"\nex:port = 42\n";
    let qualified =
        r#"[{"kind":"property","name":{"namespace":"https://example.org/","local":"port"}}]"#;
    assert_eq!(
        ok(&["get", "-", qualified, "--native-path"], namespaced),
        b"42\n"
    );
    let updated = ok(
        &["set", "-", qualified, "--native-path", "--value", "43"],
        namespaced,
    );
    assert_eq!(
        ok(&["get", "-", qualified, "--native-path"], &updated),
        b"43\n"
    );
}

#[test]
fn configurable_limits() {
    let dir = Dir::new();
    let limits = dir.file("limits.json", r#"{"sourceBytes":8}"#);
    assert_eq!(
        code(&run(&["validate", "--limits", &limits], b"long = 12345")),
        1
    );
    let invalid = dir.file("invalid.json", r#"{"sourceBytes":0}"#);
    assert_eq!(code(&run(&["validate", "--limits", &invalid], b"x = 1")), 1);
    let unknown = dir.file("unknown.json", r#"{"typo":1}"#);
    assert_eq!(code(&run(&["validate", "--limits", &unknown], b"x = 1")), 2);
}

#[test]
fn conversion_options_reject_unknown_fields() {
    let dir = Dir::new();
    let options = dir.file("options.json", r#"{"unorderd":true}"#);
    assert_eq!(
        code(&run(
            &["convert", "--to", "json", "--options", &options],
            b"x = 1"
        )),
        2
    );
    assert_eq!(
        code(&run(
            &["convert", "--to", "jsonld", "--lossless", "--unordered"],
            b"x = [1, 2]"
        )),
        1
    );
}

#[test]
fn edits_protect_schema_associations() {
    let dir = Dir::new();
    let source =
        "schema {type = \"object\", properties = {port = {required = true}}}\nport = 8080\n";
    let file = dir.file("app.kivo", source);
    ok(&["validate", "--require-schema", &file], b"");
    for command in ["set", "remove"] {
        let mut args = vec![command, &file, "/port", "--write"];
        if command == "set" {
            args.extend(["--value", "8081"]);
        }
        let result = run(&args, b"");
        assert_eq!(code(&result), 2);
        assert!(String::from_utf8_lossy(&result.stderr).contains("--discard-schema"));
        assert_eq!(fs::read_to_string(&file).unwrap(), source);
    }
    assert_eq!(code(&run(&["remove", &file, "/port"], b"")), 2);
    ok(
        &[
            "set",
            &file,
            "/port",
            "--value",
            "8081",
            "--write",
            "--discard-schema",
        ],
        b"",
    );
    assert_eq!(ok(&["get", &file, "/port"], b""), b"8081\n");
    assert_eq!(code(&run(&["validate", "--require-schema", &file], b"")), 2);
}

#[test]
fn inspection_respects_output_budget_including_newline() {
    let dir = Dir::new();
    let output = ok(&["inspect"], b"x = 1\n");
    let small = dir.file("small.json", r#"{"expansionBytes":16}"#);
    let denied = run(
        &["inspect", "--limits", &small, "--diagnostics", "json"],
        b"x = 1\n",
    );
    assert_eq!(code(&denied), 1);
    assert!(denied.stdout.is_empty());
    assert_eq!(
        serde_json::from_slice::<Value>(&denied.stderr).unwrap()["diagnostics"][0]["code"],
        "KIVO_RESOURCE"
    );
    let exact = dir.file(
        "exact.json",
        &format!("{{\"expansionBytes\":{}}}", output.len()),
    );
    assert_eq!(ok(&["inspect", "--limits", &exact], b"x = 1\n"), output);
    let short = dir.file(
        "short.json",
        &format!("{{\"expansionBytes\":{}}}", output.len() - 1),
    );
    assert_eq!(code(&run(&["inspect", "--limits", &short], b"x = 1\n")), 1);
}
