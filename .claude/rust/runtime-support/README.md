# agent-runtime-support

Unpublished library (`publish = false`, no `license` field on purpose, like the owner packages) with the Python-compatible
typed data and text semantics that several owner Rust packages share: `pystr` (code-point text with lone surrogates), `pyvalue`
(the JSON/YAML value type, key kinds, NaN identity, `repr`, JSON writers), `pyjson` (the JSON reader and its errors),
`yaml` (the YAML 1.2 core reader and the line-by-line block writer over `yaml-rust2`, below), `pynumber`/`pyops`/`pydyn`/`pysort`/`pyformat`
(`int`/`float` grammars, operators, dynamic operations, ordering, `%`-formatting), `pylower` (`str.lower()`), the Unicode 15
tables they need, and `failure::Failure` (class name plus message).

It contains no skill, node, topology, serving or orchestration rule, starts no process, opens no connection and reads no file or
credential (the YAML reader takes the bytes its caller read). Owner packages depend on it by path
(`../../../rust/runtime-support` from `.claude/skills/<skill>/rust`) and use the modules by these paths. The benchmark owner
keeps `sweep_stop::pyjson`, `sweep_stop::pystr` and `sweep_stop::pyvalue` for its CLI, wire and Rust callers. Dependencies are
`num-bigint`, `num-traits` and, for the native layer below, `serde_json` (feature `preserve_order`; `arbitrary_precision` stays off) and `serde`.
Third-party notices (PSF, Unicode License V3, and the retired PyYAML MIT port) are in `notices/`.

YAML (campaign evs-rust-261122, cell c12, approvals h10 and h29): `yaml` is the one YAML layer. `from_str`/`from_slice` read one document
into a `serde_json::Value` on the `yaml-rust2` 0.13.0 event parser (YAML 1.2 core; plain `<<` merge done by the adapter in PyYAML's
`flatten_mapping` order; `.nan`/`.inf`, non-core tags, non-string and duplicate keys, self references, an alias landing deeper than the
nesting cap and a second document are `YamlError`s with line and column); `to_block_text` writes a `Value` as block YAML line by line (no
80-column folding), plain unless the grammar, this reader or a YAML 1.1 reader would retype the string (addresses and dotted versions stay
plain), floats in Python's `repr` spelling, a plain scalar document closed with `...`, keys past the reader's 1024-character simple-key limit
as explicit `? key` pairs. The PyYAML port that used to be here (`src/pyyaml/`) is no longer part of the build: `lib.rs` does not
declare it, and its files stay in the tree as a retirement candidate. Contract tests: `checks/yaml_cases.rs`.

Native layer (campaign evs-rust-261122, cell c13), beside the `py*` modules that it will replace: `serde_json` is re-exported
(`agent_runtime_support::serde_json::{Value, Map, Number}`) so every consumer shares one feature set; `json` has the duplicate-key-refusing
reader (`from_str_unique`) and the output shapes (`pretty`, `pretty_indent`, `tight`, `python_default`); `value_bridge` converts
`Value -> PyValue` (total `From`) and `&PyValue -> Value` (`TryFrom`, refusing what JSON cannot carry); `schema_value` is the Draft-07
subset validator over `Value`, checked against the `PyValue` validator in `checks/value_layer_cases.rs`. Both expose the
same `schema::SchemaError` and `schema::Violation` types and use the exact diagnostic spelling in `repr_text::exact`.

Checks: `cargo test --release --lib` (47 unit tests, moved with their modules); the behavioural checks of every consumer
run in the consumer's own `checks/`.

`pyjson::loads_text_unique` is `json.loads(text, object_pairs_hook=hook)` for a hook that refuses an object holding a key twice: the
same reader as `loads_text`, reporting the first repeated key of an object when that object has been read to its closing brace
(innermost first, empty objects included). It exists for the recipe owner's MXFP4 header validation; the plain readers are unchanged.

Two tiny public helpers (`PyStr::is_blank`, `PyDict::set`) carry an ordinary `#[inline]` so consumer crates can compile them into
their own loops; this is a codegen boundary only (R22b), not a semantic change.

Two further generic helpers exist for the recipe owner's model scripts (R24 fix round; no owner or network rule in them):
`pynumber::int_true_divide` is Python's `int / int` (the exact quotient rounded once, half to even, subnormals at their own precision,
`OverflowError` beyond the float range, `ZeroDivisionError`, `0 / -n` is `-0.0`), and `pydyn::dict_key` is the `dict` key a hashable value stands
for (`1`, `1.0` and `True` one key, integral floats by exact value, a NaN equal only to the same object). Each has a unit test with
values taken from CPython.

`pycall` is the binding of a Python call to a function's parameters as plain data (R25): ordinary positional-or-keyword parameters, trailing
defaults, an optional `**rest`, supplied values borrowed from the caller, CPython 3.12's `TypeError`s in CPython's order (an unexpected or
repeated keyword, then too many positionals, then missing ones). It is generic: it knows no function of any owner and does no file, network or
clock work. The older owner binders (numeric `Arguments`, model `Call`) are unchanged; the generation owner uses this one for signatures of up to
eleven parameters with five defaults and for `recipe_from_candidate(candidate, **extra)`. Checks: `cargo test --release --test pycall_cases`
(binding messages taken from CPython 3.12.3 with one stdlib-only probe) next to the 47 library unit tests.
