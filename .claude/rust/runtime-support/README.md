# agent-runtime-support

This unpublished crate provides shared encoding, JSON, schema, number and YAML operations. Owner crates depend on it by path and use the
same `serde_json` feature set. Objects retain insertion order with `preserve_order`. See [third-party notices](notices/NOTICE.md).

- `encoding` decodes text and preserves non-UTF-8 OS path bytes at wire boundaries.
- `json` provides the duplicate-key-rejecting reader `from_str_unique` and output profiles `pretty`, `pretty_indent`, `tight` and
  `python_default`. `json::wire` carries exact numbers, ordered fields and escaped surrogates where required. The unique wire reader
  reports duplicate keys in object close order, innermost first.
- `schema_value` validates the supported Draft-07 subset over `serde_json::Value`. Diagnostics use `schema::SchemaError`,
  `schema::Violation` and `repr_text::exact`.
- `decimal` handles the number grammar and exact numeric values required by owner crates. `sort_schedule` preserves comparison order
  for callers whose comparison may fail.
- `fingerprint` is the one shared principle of what decides the next attempt (plan_26120919 S0): computed inputs plus the
  previous result class, never raw measured floats or monotonic counters. It gives the ordered-field digest, the partial digest
  with named axes left out, KV block quantization `floor(clamp_bytes / bytes_per_block)` with a frozen, provenance-tagged block
  size, a dependency-free SHA-256, and the stop-reason and report-status spellings (`.claude/rules/codes.tsv`). Owners declare
  only their field list.
- `yaml` reads a single YAML 1.2 core document with `yaml-rust2` 0.13.0. It resolves plain `<<` merges, rejects duplicate or
  non-string keys and reports parsing errors with line and column. `to_block_text` writes block YAML with explicit keys where the
  simple-key limit requires them.

Run `cargo test --release` to run the library tests and the integration checks declared in Cargo.toml.
