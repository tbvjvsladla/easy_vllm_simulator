# Third-party notices for `agent-runtime-support`

| Material | Source | License and use |
|---|---|---|
| `src/sort_schedule.rs` | CPython v3.12.3, `Objects/listobject.c` | [PSF License](CPython-3.12.3-LICENSE.txt). The Rust implementation preserves the order of fallible comparisons. |
| Decimal and digit ranges in `src/decimal.rs` and character ranges used by text boundaries | Unicode Character Database 15.0.0, as exposed by CPython 3.12.3 | [Unicode License V3](Unicode-License-V3.txt). The extracted values identify character ranges. |

Cargo dependencies are used under their own licenses. `Cargo.lock` pins the resolved versions.

The [PyYAML MIT notice](PyYAML-6.0.3-LICENSE.txt) covers the historical loader and emitter in Git. That port was removed in C18.
The PSF and Unicode notices accompany copies of the source and data derived from those projects.
