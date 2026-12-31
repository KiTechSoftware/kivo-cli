# Kivo CLI

The standalone Rust CLI uses the native Rust Kivo library for parsing,
resolution, validation, conversion and formatting. It defaults to Kivo 1.0.
Run `kivo --help` for the command and option list.

## Build and install

Install Rust 1.96 or newer and run from the repository root.

```sh
cargo build --locked --release
cargo install --locked --path .
```

The executable is `target/release/kivo` (`kivo.exe` on Windows).
The binary is built for the current platform.

## Commands

```sh
kivo validate app.kivo
kivo validate --schema schema.json --mapping json-compatible app.kivo
kivo validate --schema schema.kivo --require-schema app.kivo
kivo convert --to json app.kivo
kivo convert --from yaml --to kivo settings.yaml
kivo convert --to xml --lossless app.kivo
kivo fmt --mode inline app.kivo
kivo fmt --check app.kivo
kivo fmt --canonical app.kivo
kivo inspect app.kivo
kivo get app.kivo /server/port
kivo set app.kivo /server/port --value 8081
kivo remove app.kivo /server/port
```

Input defaults to standard input. Use `-` explicitly when a path argument is
needed, as in `kivo get - /server/port`. Successful validation writes nothing.
Validation checks associated schemas and any repeated `--schema FILE`
arguments. Explicit schemas must be local `.kivo` files containing a native
schema value or `.json` files containing a JSON Schema. JSON Schema validation
requires the explicit `json-compatible` mapping. Use `--require-schema` to
reject documents with no schema association.

Conversion supports `kivo`, `json`, `jsonld`, `xml`, `yaml` and `toml`.
The default input format is `kivo`. Ordinary conversion can reject values
that cannot be represented. Use `--lossless` in both directions to select the
lossless mapping. JSON-LD requires appropriate vocabulary mappings when
applicable. Supply conversion options with `--options FILE`, a JSON object
using the Rust library's `ConversionOptions` fields in camelCase. For example

```json
{
  "vocabulary": [
    {"name": {"local": "person"}, "iri": "https://example.org/person", "role": "property"},
    {"name": {"local": "name"}, "iri": "https://example.org/name", "role": "property"}
  ]
}
```

`--unordered` explicitly permits unordered JSON-LD conversion. It never
changes native Kivo array semantics. Lossless conversion rejects options
that would discard information.

`fmt` preserves source layout information as specified by the selected mode.
`--canonical` resolves the document and serialises its native data. `inspect`
prints the resolved native envelope as JSON. `get`, `set` and `remove` operate
on resolved data and produce canonical Kivo. They do not retain comments,
definitions or imports. Set accepts a Kivo expression, and `-` as the final
array pointer segment appends an unnamed element. The empty pointer selects
the root. Pointer names refer to unqualified properties. Escape `~` as `~0`
and `/` as `~1`.

For attributes and qualified names, pass `--native-path` and a JSON array of
segments. For example, the following path selects the `lang` attribute on
`title`.

```json
[
  {"kind": "property", "name": {"local": "title"}},
  {"kind": "attribute", "name": {"local": "lang"}}
]
```

Names may include a `namespace` URI. Array segments use
`{"kind":"index","index":0}` and retain an existing element's name when
replacing its value.

`fmt`, `set` and `remove` write to standard output by default. Use `--write`
to replace an input file explicitly. For `set` and `remove`, this replaces
the source with resolved canonical data. Review the output first if source
comments or declarations matter. Symlink inputs cannot be replaced.

Edits would discard associated schemas along with source declarations.
When a document has a schema association, `set` and `remove` therefore fail
unless `--discard-schema` is explicitly supplied. This applies to standard
output and `--write`. Validate the edited data separately when needed.

## Resource authority

The CLI does not implicitly authorise imports, schemas or JSON-LD contexts.
Grant a file or directory for the relevant resource kind with
`--allow-import`, `--allow-schema` or `--allow-context`. Each flag can be
repeated. Explicit `--schema` files are authorised individually. Relative
imports are resolved against the input file. Standard input has no file
identity. Network retrieval is unavailable.

```sh
kivo validate --allow-import ./config --allow-schema ./schemas ./app.kivo
```

`--limits FILE` accepts a JSON object overriding Rust library budgets, for
example `{"sourceBytes":2097152,"visits":200000}`. Unspecified fields use
library defaults. Unsupported limits are rejected. See
[the resource budgets](https://github.com/KiTechSoftware/kivo-lib-rust/blob/main/src/limits.rs) for fields and bounds.
`--spec-version 1.0` selects the language version explicitly.
Inspection output, including indentation and its final newline, is bounded by
`expansionBytes`.

## Diagnostics and exit status

Diagnostics go to standard error. `--diagnostics json` emits an object with
a `diagnostics` array containing codes, phases, paths and messages, plus
source locations when available. Normal command output remains on standard
output.

| Status | Meaning |
| --- | --- |
| 0 | Success |
| 1 | Processing or I/O failure |
| 2 | Invalid command, options or path |
| 3 | `fmt --check` found a difference |

## OCI container

Build with Docker or Podman from the repository root.

```sh
docker build -f containers/Dockerfile -t kivo-cli .
printf 'port = 8080\n' | docker run --rm -i --network none kivo-cli convert --to json
docker run --rm --network none -v "$PWD:/work:ro" kivo-cli validate app.kivo
```

Replace `docker` with `podman` for Podman. The image runs as a non-root user.
Mount only the files needed for the operation and explicitly grant any
resource directories inside the container. Use a writable mount when
requesting `--write`. Local builds do not publish images. The release workflow publishes the image
to GitHub Container Registry after the matching crate version is published.

```sh
docker run --rm ghcr.io/kitechsoftware/kivo-cli:0.1.0 --version
```

Release images use the crate version as their tag. Stable releases also update
`latest`.

## Development and qualification

```sh
cargo fmt -- --check --style-edition 2021
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
```

Integration tests execute the built binary, covering command errors,
diagnostics, schema selection, resource grants, all conversion formats,
formatting, edits and configurable limits. The CI workflow builds and exercises the OCI image on Linux and runs Rust checks on Linux, Windows and macOS.
The library's separate shared conformance suite remains the authority for
language processing qualification.
