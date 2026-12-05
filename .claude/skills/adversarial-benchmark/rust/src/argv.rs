//! The original program's command line, parsed the way CPython 3.12.3 `argparse` parses it.
//!
//! Ported from `Lib/argparse.py` (<https://github.com/python/cpython/blob/v3.12.3/Lib/argparse.py>, PSF License;
//! see `notices/NOTICE.md`) for parsers made of `-h/--help`, value options and flags only, no positionals,
//! abbreviations allowed. Each original program contributes a [`Spec`] table: `sweep_stop.py` ([`SWEEP_STOP`]:
//! `--state STATE`, `--now-utc NOW_UTC`, `--self-test`) and `parse_bench.py` ([`PARSE_BENCH`]: required
//! `--bench-json`, `--engine-log`, `--json`) and `parse_guidellm.py` ([`PARSE_GUIDELLM`]: spec-axis, health and
//! prefix-cache inputs, `--benchmark-index`, `--max-error-rate`). Option strings are tried in the order argparse
//! registered them, and arguments are code points (Python decodes argv with `surrogateescape`).
//!
//! Usage and help text are laid out by argparse from the terminal width. For a fixed parser that layout is a
//! step function of `COLUMNS`, captured from the original program into `help_layouts*` and looked up by
//! [`Spec::usage`] / [`Spec::help`]; widths beyond the last captured step share its layout. How the width is found is in
//! [`crate::terminal`].

use crate::help_layouts::Layout;
use agent_runtime_support::decimal::is_decimal;
use agent_runtime_support::decimal::{float_from_code_points, int_from_code_points};
use agent_runtime_support::repr_text::exact::repr_str;
use num_bigint::BigInt;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Read the arguments of a command that accepts only text operands.
pub fn text_cli_args() -> Result<Vec<String>, ExitCode> {
    std::env::args_os()
        .skip(1)
        .enumerate()
        .map(|(index, arg)| {
            arg.into_string().map_err(|_| {
                eprintln!("argument {} is not valid UTF-8", index + 1);
                ExitCode::from(2)
            })
        })
        .collect()
}

/// The program name argparse derives from `sys.argv[0]` of the original `sweep_stop.py`.
pub const PROG: &str = "sweep_stop.sh";

/// How an argparse action consumes arguments (`store` with one value, `store_true`, or `help`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Help,
    Value,
    /// `action="append"`: a value option whose every occurrence is kept, in order.
    Append,
    Flag,
}

/// How `argparse` converts the text of a value option (`type=`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conversion {
    Text,
    Path,
    Float,
    Int,
}

/// One registered action. `name` is argparse's `_get_action_name`: the option strings joined with `/`.
#[derive(Clone, Copy, Debug)]
pub struct ActionDef {
    pub name: &'static str,
    pub kind: Kind,
    pub required: bool,
    pub conversion: Conversion,
    /// `choices=`: the allowed texts (empty when unrestricted).
    pub choices: &'static [&'static str],
}

/// An action that takes no restrictions; the base of the tables below.
const PLAIN: ActionDef = ActionDef {
    name: "",
    kind: Kind::Flag,
    required: false,
    conversion: Conversion::Text,
    choices: &[],
};

const fn flag(name: &'static str) -> ActionDef {
    ActionDef {
        name,
        kind: Kind::Flag,
        ..PLAIN
    }
}

const fn text_option(name: &'static str, required: bool) -> ActionDef {
    ActionDef {
        name,
        kind: Kind::Value,
        required,
        ..PLAIN
    }
}

const fn path_option(name: &'static str, required: bool) -> ActionDef {
    ActionDef {
        conversion: Conversion::Path,
        ..text_option(name, required)
    }
}

const fn append_option(name: &'static str) -> ActionDef {
    ActionDef {
        name,
        kind: Kind::Append,
        ..PLAIN
    }
}

const fn number(name: &'static str, conversion: Conversion) -> ActionDef {
    ActionDef {
        name,
        kind: Kind::Value,
        conversion,
        ..PLAIN
    }
}

const fn choice(name: &'static str, choices: &'static [&'static str]) -> ActionDef {
    ActionDef {
        name,
        kind: Kind::Value,
        choices,
        ..PLAIN
    }
}

/// A fixed parser: its program name, actions, option strings in registration order and captured help layouts.
/// The generic part of the port is shared; each original program contributes only this table.
pub struct Spec {
    pub prog: &'static str,
    pub actions: &'static [ActionDef],
    /// Option strings in the order argparse registered them, each with the index of its action.
    pub options: &'static [(&'static str, usize)],
    layouts: &'static [Layout],
}

impl Spec {
    /// A table for a parser whose help layouts live in another module.
    pub(crate) const fn with_layouts(
        prog: &'static str,
        actions: &'static [ActionDef],
        options: &'static [(&'static str, usize)],
        layouts: &'static [Layout],
    ) -> Spec {
        Spec {
            prog,
            actions,
            options,
            layouts,
        }
    }

    fn layout_for(&self, columns: u32) -> &'static Layout {
        self.layouts
            .iter()
            .rev()
            .find(|layout| layout.from_columns <= columns)
            .unwrap_or(&self.layouts[0])
    }

    /// `parser.format_usage()` at the given terminal width (in columns).
    pub fn usage(&self, columns: u32) -> &'static str {
        self.layout_for(columns).usage
    }

    /// `parser.format_help()` at the given terminal width (in columns).
    pub fn help(&self, columns: u32) -> &'static str {
        self.layout_for(columns).help
    }

    fn lookup(&self, option_string: &[u8]) -> Option<(&'static str, usize)> {
        self.options
            .iter()
            .copied()
            .find(|(name, _)| name.as_bytes() == option_string)
    }
}

const HELP_ACTION: usize = 0;
const STATE: usize = 1;
const NOW_UTC: usize = 2;
const SELF_TEST: usize = 3;

/// The original `sweep_stop.py` parser (`-h/--help` is added first by `ArgumentParser`).
pub const SWEEP_STOP: Spec = Spec {
    prog: PROG,
    actions: &[
        ActionDef {
            name: "-h/--help",
            kind: Kind::Help,
            ..PLAIN
        },
        path_option("--state", false),
        text_option("--now-utc", false),
        flag("--self-test"),
    ],
    options: &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--state", STATE),
        ("--now-utc", NOW_UTC),
        ("--self-test", SELF_TEST),
    ],
    layouts: crate::help_layouts::LAYOUTS,
};

/// Index of the `--bench-json` action in [`PARSE_BENCH`].
pub const BENCH_JSON: usize = 1;
/// Index of the `--engine-log` action in [`PARSE_BENCH`].
pub const ENGINE_LOG: usize = 2;
/// Index of the (accepted, unused) `--json` flag in [`PARSE_BENCH`].
pub const JSON_FLAG: usize = 3;

/// The original `parse_bench.py` parser.
pub const PARSE_BENCH: Spec = Spec {
    prog: "parse_bench.sh",
    actions: &[
        ActionDef {
            name: "-h/--help",
            kind: Kind::Help,
            ..PLAIN
        },
        path_option("--bench-json", true),
        path_option("--engine-log", false),
        flag("--json"),
    ],
    options: &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--bench-json", BENCH_JSON),
        ("--engine-log", ENGINE_LOG),
        ("--json", JSON_FLAG),
    ],
    layouts: crate::help_layouts_parse_bench::LAYOUTS,
};

/// Indices of the `lite_metrics.py` actions.
pub mod lite_args {
    pub const RAW_JSON: usize = 1;
    pub const JSON: usize = 2;
    pub const JUDGE: usize = 3;
}

/// The original `lite_metrics.py` parser: required `--raw-json`, the flags `--json` and `--judge`.
pub const LITE_METRICS: Spec = Spec {
    prog: "lite_metrics.sh",
    actions: &[
        ActionDef {
            name: "-h/--help",
            kind: Kind::Help,
            ..PLAIN
        },
        path_option("--raw-json", true),
        flag("--json"),
        flag("--judge"),
    ],
    options: &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--raw-json", lite_args::RAW_JSON),
        ("--json", lite_args::JSON),
        ("--judge", lite_args::JUDGE),
    ],
    layouts: crate::help_layouts_lite_metrics::LAYOUTS,
};

/// Indices of the `resolve_bench_tool.py` actions.
pub mod bench_tool_args {
    pub const TOOL: usize = 1;
    pub const TOOL_VERSION: usize = 2;
    pub const PIN: usize = 3;
    pub const PLATFORM: usize = 4;
    pub const JSON: usize = 5;
    pub const SELF_TEST: usize = 6;
}

/// The original `resolve_bench_tool.py` parser: `--tool`, `--tool-version`, `--pin`, `--platform`, `--json`,
/// `--self-test`, all optional.
pub const BENCH_TOOL: Spec = Spec {
    prog: "resolve_bench_tool.sh",
    actions: &[
        ActionDef {
            name: "-h/--help",
            kind: Kind::Help,
            ..PLAIN
        },
        text_option("--tool", false),
        text_option("--tool-version", false),
        path_option("--pin", false),
        text_option("--platform", false),
        flag("--json"),
        flag("--self-test"),
    ],
    options: &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--tool", bench_tool_args::TOOL),
        ("--tool-version", bench_tool_args::TOOL_VERSION),
        ("--pin", bench_tool_args::PIN),
        ("--platform", bench_tool_args::PLATFORM),
        ("--json", bench_tool_args::JSON),
        ("--self-test", bench_tool_args::SELF_TEST),
    ],
    layouts: crate::help_layouts_resolve_bench_tool::LAYOUTS,
};

/// Indices of the `resolve_guidellm.py` actions.
pub mod resolve_guidellm_args {
    pub const VERSION: usize = 1;
    pub const REPO: usize = 2;
    pub const RECORD: usize = 3;
    pub const RECORD_PATH: usize = 4;
    pub const JSON: usize = 5;
    pub const SELF_TEST: usize = 6;
}

/// The original `resolve_guidellm.py` parser: `--version`, `--repo`, `--record`, `--record-path`, `--json`,
/// `--self-test`, all optional (an option may be abbreviated to any unambiguous prefix, as in argparse).
pub const RESOLVE_GUIDELLM: Spec = Spec {
    prog: "resolve_guidellm.sh",
    actions: &[
        ActionDef {
            name: "-h/--help",
            kind: Kind::Help,
            ..PLAIN
        },
        text_option("--version", false),
        text_option("--repo", false),
        flag("--record"),
        path_option("--record-path", false),
        flag("--json"),
        flag("--self-test"),
    ],
    options: &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--version", resolve_guidellm_args::VERSION),
        ("--repo", resolve_guidellm_args::REPO),
        ("--record", resolve_guidellm_args::RECORD),
        ("--record-path", resolve_guidellm_args::RECORD_PATH),
        ("--json", resolve_guidellm_args::JSON),
        ("--self-test", resolve_guidellm_args::SELF_TEST),
    ],
    layouts: crate::help_layouts_resolve_guidellm::LAYOUTS,
};

/// Indices of the `resolve_topology.py` actions.
pub mod resolve_topology_args {
    pub const REPO: usize = 1;
    pub const SELF_TEST: usize = 2;
}

/// The original `resolve_topology.py` parser: `--repo REPO` and `--self-test`, both optional (an option may be
/// abbreviated to any unambiguous prefix, as in argparse).
pub const RESOLVE_TOPOLOGY: Spec = Spec {
    prog: "resolve_topology.sh",
    actions: &[
        ActionDef {
            name: "-h/--help",
            kind: Kind::Help,
            ..PLAIN
        },
        path_option("--repo", false),
        flag("--self-test"),
    ],
    options: &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--repo", resolve_topology_args::REPO),
        ("--self-test", resolve_topology_args::SELF_TEST),
    ],
    layouts: crate::help_layouts_resolve_topology::LAYOUTS,
};

/// Indices of the `turn_budget.py` actions.
pub mod turn_budget_args {
    pub const MAX_TURNS: usize = 1;
    pub const TIMEOUT_SECONDS: usize = 2;
    pub const SOURCE: usize = 3;
    pub const CAPS: usize = 4;
    pub const SELF_TEST: usize = 5;
}

/// The original `turn_budget.py` parser (`main()`): `--max-turns` and `--timeout-seconds` as `type=int`, `--source`, `--caps`
/// and `--self-test`; every option is optional and may be abbreviated to an unambiguous prefix.
pub const TURN_BUDGET: Spec = Spec {
    prog: "turn_budget.sh",
    actions: &[
        ActionDef {
            name: "-h/--help",
            kind: Kind::Help,
            ..PLAIN
        },
        number("--max-turns", Conversion::Int),
        number("--timeout-seconds", Conversion::Int),
        text_option("--source", false),
        flag("--caps"),
        flag("--self-test"),
    ],
    options: &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--max-turns", turn_budget_args::MAX_TURNS),
        ("--timeout-seconds", turn_budget_args::TIMEOUT_SECONDS),
        ("--source", turn_budget_args::SOURCE),
        ("--caps", turn_budget_args::CAPS),
        ("--self-test", turn_budget_args::SELF_TEST),
    ],
    layouts: crate::help_layouts_turn_budget::LAYOUTS,
};

/// Indices of the `classify_cell.py` actions.
pub mod classify_args {
    pub const SERVE_RC: usize = 1;
    pub const MEASURE_RC: usize = 2;
    pub const STARTED_UTC: usize = 3;
    pub const ENDED_UTC: usize = 4;
    pub const EVENTS: usize = 5;
    pub const EVENTS_FROM_REPO: usize = 6;
    pub const TOPOLOGY: usize = 7;
    pub const MANIFEST: usize = 8;
    pub const TOLERANCE_S: usize = 9;
    pub const CROSS_NODE_TOLERANCE_S: usize = 10;
    pub const CROSS_NODE_TOLERANCE_SOURCE: usize = 11;
    pub const SWEEP_INDEX: usize = 12;
    pub const WRITE_BENCH_MODE: usize = 13;
    pub const LITE_RAW: usize = 14;
    pub const JSON: usize = 15;
    pub const SELF_TEST: usize = 16;
}

/// The original `classify_cell.py` parser: the cell-closing and bench-mode options, every one optional (the program
/// itself decides which are required, after parsing).
pub const CLASSIFY_CELL: Spec = Spec {
    prog: "classify_cell.sh",
    actions: &[
        ActionDef {
            name: "-h/--help",
            kind: Kind::Help,
            ..PLAIN
        },
        number("--serve-rc", Conversion::Int),
        text_option("--measure-rc", false),
        text_option("--started-utc", false),
        text_option("--ended-utc", false),
        ActionDef {
            conversion: Conversion::Path,
            ..append_option("--events")
        },
        path_option("--events-from-repo", false),
        choice("--topology", &["single", "multi"]),
        path_option("--manifest", false),
        number("--tolerance-s", Conversion::Int),
        number("--cross-node-tolerance-s", Conversion::Int),
        text_option("--cross-node-tolerance-source", false),
        path_option("--sweep-index", false),
        flag("--write-bench-mode"),
        path_option("--lite-raw", false),
        flag("--json"),
        flag("--self-test"),
    ],
    options: &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--serve-rc", classify_args::SERVE_RC),
        ("--measure-rc", classify_args::MEASURE_RC),
        ("--started-utc", classify_args::STARTED_UTC),
        ("--ended-utc", classify_args::ENDED_UTC),
        ("--events", classify_args::EVENTS),
        ("--events-from-repo", classify_args::EVENTS_FROM_REPO),
        ("--topology", classify_args::TOPOLOGY),
        ("--manifest", classify_args::MANIFEST),
        ("--tolerance-s", classify_args::TOLERANCE_S),
        (
            "--cross-node-tolerance-s",
            classify_args::CROSS_NODE_TOLERANCE_S,
        ),
        (
            "--cross-node-tolerance-source",
            classify_args::CROSS_NODE_TOLERANCE_SOURCE,
        ),
        ("--sweep-index", classify_args::SWEEP_INDEX),
        ("--write-bench-mode", classify_args::WRITE_BENCH_MODE),
        ("--lite-raw", classify_args::LITE_RAW),
        ("--json", classify_args::JSON),
        ("--self-test", classify_args::SELF_TEST),
    ],
    layouts: crate::help_layouts_classify_cell::LAYOUTS,
};

/// Indices of the `parse_guidellm.py` actions.
pub mod guidellm_args {
    pub const BENCHMARKS_JSON: usize = 1;
    pub const ENGINE_LOG: usize = 2;
    pub const BENCHMARK_INDEX: usize = 3;
    pub const ACCEPT_LEN_SRC: usize = 4;
    pub const SPEC_AXIS_ABSENT: usize = 5;
    pub const POST_HEALTH_JSON: usize = 6;
    pub const PREFIX_CACHE_JSON: usize = 7;
    pub const MAX_ERROR_RATE: usize = 8;
    pub const JSON: usize = 9;
    pub const SELF_TEST: usize = 10;
}

/// The original `parse_guidellm.py` parser.
pub const PARSE_GUIDELLM: Spec = Spec {
    prog: "parse_guidellm.sh",
    actions: &[
        ActionDef {
            name: "-h/--help",
            kind: Kind::Help,
            ..PLAIN
        },
        path_option("--benchmarks-json", false),
        path_option("--engine-log", false),
        number("--benchmark-index", Conversion::Int),
        path_option("--accept-len-src", false),
        flag("--spec-axis-absent"),
        path_option("--post-health-json", false),
        path_option("--prefix-cache-json", false),
        number("--max-error-rate", Conversion::Float),
        flag("--json"),
        flag("--self-test"),
    ],
    options: &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--benchmarks-json", 1),
        ("--engine-log", 2),
        ("--benchmark-index", 3),
        ("--accept-len-src", 4),
        ("--spec-axis-absent", 5),
        ("--post-health-json", 6),
        ("--prefix-cache-json", 7),
        ("--max-error-rate", 8),
        ("--json", 9),
        ("--self-test", 10),
    ],
    layouts: crate::help_layouts_parse_guidellm::LAYOUTS,
};

/// Indices of the `roofline.py` actions.
pub mod roofline_args {
    pub const MODEL_PATH: usize = 1;
    pub const NAS_ROOT: usize = 2;
    pub const QUANT_ROOT: usize = 3;
    pub const MANIFEST: usize = 4;
    pub const TP: usize = 5;
    pub const ACCEPT_LEN: usize = 6;
    pub const ACCEPT_LEN_SOURCE: usize = 7;
    pub const ACCEPT_LEN_EVIDENCE: usize = 8;
    pub const BANDWIDTH_GBPS: usize = 9;
    pub const INTERCONNECT_GBPS: usize = 10;
    pub const ACT_DTYPE_BYTES: usize = 11;
    pub const COMM_LATENCY_US_PER_LAYER: usize = 12;
    pub const REALISTIC_FRACTION: usize = 13;
    pub const JSON: usize = 14;
}

/// The `accept_len` provenance vocabulary (`roofline.ACCEPT_LEN_SOURCES`); one list for the parser and the library.
pub const ACCEPT_LEN_SOURCE_NAMES: &[&str] = &["measured", "declared", "declared-absent", "absent"];

/// The original `roofline.py` parser.
pub const ROOFLINE: Spec = Spec {
    prog: "roofline.sh",
    actions: &[
        ActionDef {
            name: "-h/--help",
            kind: Kind::Help,
            ..PLAIN
        },
        path_option("--model-path", true),
        path_option("--nas-root", false),
        path_option("--quant-root", false),
        path_option("--manifest", false),
        number("--tp", Conversion::Int),
        number("--accept-len", Conversion::Float),
        choice("--accept-len-source", ACCEPT_LEN_SOURCE_NAMES),
        text_option("--accept-len-evidence", false),
        number("--bandwidth-gbps", Conversion::Float),
        number("--interconnect-gbps", Conversion::Float),
        number("--act-dtype-bytes", Conversion::Int),
        number("--comm-latency-us-per-layer", Conversion::Float),
        number("--realistic-fraction", Conversion::Float),
        flag("--json"),
    ],
    options: &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--model-path", 1),
        ("--nas-root", 2),
        ("--quant-root", 3),
        ("--manifest", 4),
        ("--tp", 5),
        ("--accept-len", 6),
        ("--accept-len-source", 7),
        ("--accept-len-evidence", 8),
        ("--bandwidth-gbps", 9),
        ("--interconnect-gbps", 10),
        ("--act-dtype-bytes", 11),
        ("--comm-latency-us-per-layer", 12),
        ("--realistic-fraction", 13),
        ("--json", 14),
    ],
    layouts: crate::help_layouts_roofline::LAYOUTS,
};

/// Indices of the `verdict_rule.py` actions.
pub mod verdict_args {
    pub const MEASURED: usize = 1;
    pub const ROOFLINE: usize = 2;
    pub const REFERENCE_TPS: usize = 3;
    pub const TARGET_TPS: usize = 4;
    pub const AUTHORITY: usize = 5;
    pub const TOLERANCE: usize = 6;
    pub const SPEC_SUPPORTED: usize = 7;
    pub const SPEC_DECLARED: usize = 8;
    pub const E_SEARCH: usize = 9;
    pub const NODE_VRAM_GIB: usize = 10;
    pub const BALANCE_TOL: usize = 11;
    pub const SELF_TEST: usize = 12;
    pub const JSON: usize = 13;
}

pub const AUTHORITY_NAMES: &[&str] = &["weak", "explicit", "explore"];
pub const SPEC_DECLARED_NAMES: &[&str] = &["on", "off", "unknown"];
pub const E_SEARCH_NAMES: &[&str] = &["hit", "empty", "no"];

/// The original `verdict_rule.py` parser.
pub const VERDICT_RULE: Spec = Spec {
    prog: "verdict_rule.sh",
    actions: &[
        ActionDef {
            name: "-h/--help",
            kind: Kind::Help,
            ..PLAIN
        },
        path_option("--measured", false),
        path_option("--roofline", false),
        number("--reference-tps", Conversion::Float),
        number("--target-tps", Conversion::Float),
        choice("--authority", AUTHORITY_NAMES),
        number("--tolerance", Conversion::Float),
        flag("--spec-supported"),
        choice("--spec-declared", SPEC_DECLARED_NAMES),
        choice("--e-search", E_SEARCH_NAMES),
        text_option("--node-vram-gib", false),
        number("--balance-tol", Conversion::Float),
        flag("--self-test"),
        flag("--json"),
    ],
    options: &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--measured", 1),
        ("--roofline", 2),
        ("--reference-tps", 3),
        ("--target-tps", 4),
        ("--authority", 5),
        ("--tolerance", 6),
        ("--spec-supported", 7),
        ("--spec-declared", 8),
        ("--e-search", 9),
        ("--node-vram-gib", 10),
        ("--balance-tol", 11),
        ("--self-test", 12),
        ("--json", 13),
    ],
    layouts: crate::help_layouts_verdict_rule::LAYOUTS,
};

/// Indices of the actions of the four `repeat_axis.py` parsers (the top parser and its three subparsers).
pub mod repeat_axis_args {
    pub const SELF_TEST: usize = 1;

    pub mod resolve {
        pub const REPEATS: usize = 1;
        pub const REPEATS_SOURCE: usize = 2;
        pub const CAMPAIGN_ID: usize = 3;
        pub const PRESET_DEFAULT: usize = 4;
        pub const PRESET_SOURCE: usize = 5;
    }

    pub mod record_run {
        pub const RUN_DIR: usize = 1;
        pub const LEVEL: usize = 2;
        pub const RUN: usize = 3;
        pub const STARTED_UTC: usize = 4;
        pub const ENDED_UTC: usize = 5;
        pub const RUN_BENCH_RC: usize = 6;
        pub const PARSE_RC: usize = 7;
    }

    pub mod aggregate_level {
        pub const LEVEL_DIR: usize = 1;
        pub const REQUESTED: usize = 2;
        pub const REQUESTED_SOURCE: usize = 3;
        pub const KIND: usize = 4;
    }
}

const fn required_option(name: &'static str, conversion: Conversion) -> ActionDef {
    ActionDef {
        name,
        kind: Kind::Value,
        required: true,
        conversion,
        choices: &[],
    }
}

const HELP_DEFINITION: ActionDef = ActionDef {
    name: "-h/--help",
    kind: Kind::Help,
    required: false,
    conversion: Conversion::Text,
    choices: &[],
};

/// The top parser of `repeat_axis.py`: `-h`, `--self-test` and the subcommand word, which [`crate::repeat_cli`]
/// dispatches (this table covers the options before it).
pub const REPEAT_AXIS: Spec = Spec {
    prog: "repeat_axis.sh",
    actions: &[HELP_DEFINITION, flag("--self-test")],
    options: &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--self-test", 1),
    ],
    layouts: crate::help_layouts_repeat_axis::TOP,
};

/// The `resolve` subparser.
pub const REPEAT_AXIS_RESOLVE: Spec = Spec {
    prog: "repeat_axis.sh resolve",
    actions: &[
        HELP_DEFINITION,
        text_option("--repeats", false),
        text_option("--repeats-source", false),
        text_option("--campaign-id", false),
        text_option("--preset-default", false),
        text_option("--preset-source", false),
    ],
    options: &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--repeats", 1),
        ("--repeats-source", 2),
        ("--campaign-id", 3),
        ("--preset-default", 4),
        ("--preset-source", 5),
    ],
    layouts: crate::help_layouts_repeat_axis::RESOLVE,
};

/// The `record-run` subparser.
pub const REPEAT_AXIS_RECORD_RUN: Spec = Spec {
    prog: "repeat_axis.sh record-run",
    actions: &[
        HELP_DEFINITION,
        path_option("--run-dir", true),
        required_option("--level", Conversion::Int),
        required_option("--run", Conversion::Int),
        text_option("--started-utc", true),
        text_option("--ended-utc", true),
        required_option("--run-bench-rc", Conversion::Int),
        required_option("--parse-rc", Conversion::Int),
    ],
    options: &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--run-dir", 1),
        ("--level", 2),
        ("--run", 3),
        ("--started-utc", 4),
        ("--ended-utc", 5),
        ("--run-bench-rc", 6),
        ("--parse-rc", 7),
    ],
    layouts: crate::help_layouts_repeat_axis::RECORD_RUN,
};

/// The `aggregate-level` subparser (`--kind` defaults to `warm-rerun` in the program, not here).
pub const REPEAT_AXIS_AGGREGATE_LEVEL: Spec = Spec {
    prog: "repeat_axis.sh aggregate-level",
    actions: &[
        HELP_DEFINITION,
        path_option("--level-dir", true),
        required_option("--requested", Conversion::Int),
        text_option("--requested-source", true),
        text_option("--kind", false),
    ],
    options: &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--level-dir", 1),
        ("--requested", 2),
        ("--requested-source", 3),
        ("--kind", 4),
    ],
    layouts: crate::help_layouts_repeat_axis::AGGREGATE_LEVEL,
};

/// Indices of the actions of the four `bench_preset.py` parsers (the top parser and its three subparsers).
pub mod bench_preset_args {
    pub const SELF_TEST: usize = 1;

    pub mod validate {
        pub const PRESET: usize = 1;
    }

    pub mod default {
        pub const KNOB: usize = 1;
        pub const PRESET: usize = 2;
    }

    pub mod resolve {
        pub const TOOL: usize = 1;
        pub const PRESET: usize = 2;
        pub const SERVING_YAML: usize = 3;
        pub const DRY_RUN: usize = 4;
        pub const RECORD_OUT: usize = 5;
        pub const LEVELS: usize = 6;
        pub const INPUT_LEN: usize = 7;
        pub const OUTPUT_LEN: usize = 8;
        pub const NUM_PROMPTS: usize = 9;
        pub const WARMUPS: usize = 10;
        pub const REPEATS: usize = 11;
        pub const REPEATS_SOURCE: usize = 12;
        pub const BACKEND: usize = 13;
        pub const BENCH_BUDGET_MIB: usize = 14;
        pub const PIN: usize = 15;
        pub const PINNED_BY: usize = 16;
        pub const KNOB_REASON: usize = 17;
        pub const APPROVED_BY: usize = 18;
        pub const CAMPAIGN_ID: usize = 19;
    }
}

/// The top parser of `bench_preset.py`: `-h`, `--self-test` and the subcommand word, which
/// [`crate::bench_preset_cli`] dispatches.
pub const BENCH_PRESET: Spec = Spec {
    prog: "bench_preset.sh",
    actions: &[HELP_DEFINITION, flag("--self-test")],
    options: &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--self-test", 1),
    ],
    layouts: crate::help_layouts_bench_preset::TOP,
};

/// The `validate` subparser.
pub const BENCH_PRESET_VALIDATE: Spec = Spec {
    prog: "bench_preset.sh validate",
    actions: &[HELP_DEFINITION, path_option("--preset", false)],
    options: &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--preset", 1),
    ],
    layouts: crate::help_layouts_bench_preset::VALIDATE,
};

/// The `default` subparser.
pub const BENCH_PRESET_DEFAULT: Spec = Spec {
    prog: "bench_preset.sh default",
    actions: &[
        HELP_DEFINITION,
        required_option("--knob", Conversion::Text),
        path_option("--preset", false),
    ],
    options: &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--knob", 1),
        ("--preset", 2),
    ],
    layouts: crate::help_layouts_bench_preset::DEFAULT,
};

/// The `resolve` subparser.
pub const BENCH_PRESET_RESOLVE: Spec = Spec {
    prog: "bench_preset.sh resolve",
    actions: &[
        HELP_DEFINITION,
        required_option("--tool", Conversion::Text),
        path_option("--preset", false),
        path_option("--serving-yaml", false),
        flag("--dry-run"),
        required_option("--record-out", Conversion::Path),
        text_option("--levels", false),
        text_option("--input-len", false),
        text_option("--output-len", false),
        text_option("--num-prompts", false),
        text_option("--warmups", false),
        text_option("--repeats", false),
        text_option("--repeats-source", false),
        text_option("--backend", false),
        text_option("--bench-budget-mib", false),
        append_option("--pin"),
        text_option("--pinned-by", false),
        append_option("--knob-reason"),
        text_option("--approved-by", false),
        text_option("--campaign-id", false),
    ],
    options: &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--tool", 1),
        ("--preset", 2),
        ("--serving-yaml", 3),
        ("--dry-run", 4),
        ("--record-out", 5),
        ("--levels", 6),
        ("--input-len", 7),
        ("--output-len", 8),
        ("--num-prompts", 9),
        ("--warmups", 10),
        ("--repeats", 11),
        ("--repeats-source", 12),
        ("--backend", 13),
        ("--bench-budget-mib", 14),
        ("--pin", 15),
        ("--pinned-by", 16),
        ("--knob-reason", 17),
        ("--approved-by", 18),
        ("--campaign-id", 19),
    ],
    layouts: crate::help_layouts_bench_preset::RESOLVE,
};

/// `parser.format_usage()` of `sweep_stop.py` at the given terminal width.
pub fn usage(columns: u32) -> &'static str {
    SWEEP_STOP.usage(columns)
}

/// `parser.format_help()` of `sweep_stop.py` at the given terminal width.
pub fn help(columns: u32) -> &'static str {
    SWEEP_STOP.help(columns)
}

/// The values a successful parse produced, indexed by action: the last value given, and whether it was seen.
#[derive(Debug)]
pub struct Matches {
    values: Vec<Vec<Argument>>,
    seen: Vec<bool>,
    numbers: Vec<Option<ArgNumber>>,
}

#[derive(Clone, Debug)]
enum Argument {
    Text(String),
    Path(PathBuf),
}

/// The converted value of a `type=float` / `type=int` option.
#[derive(Clone, Debug, PartialEq)]
pub enum ArgNumber {
    Float(f64),
    Int(BigInt),
}

impl Matches {
    fn new(spec: &Spec) -> Self {
        Matches {
            values: vec![Vec::new(); spec.actions.len()],
            seen: vec![false; spec.actions.len()],
            numbers: vec![None; spec.actions.len()],
        }
    }

    /// The last text value given for this option.
    pub fn value(&self, action: usize) -> Option<&str> {
        match self.values[action].last()? {
            Argument::Text(text) => Some(text),
            Argument::Path(_) => None,
        }
    }

    /// The last path value given for this option.
    pub fn path(&self, action: usize) -> Option<&Path> {
        match self.values[action].last()? {
            Argument::Path(path) => Some(path),
            Argument::Text(_) => None,
        }
    }

    /// Paths from all occurrences of an append option, in command-line order.
    pub fn paths_of(&self, action: usize) -> impl Iterator<Item = &Path> {
        self.values[action]
            .iter()
            .filter_map(|argument| match argument {
                Argument::Path(path) => Some(path.as_path()),
                Argument::Text(_) => None,
            })
    }

    /// Text values from all occurrences of an append option, in command-line order.
    pub fn values_of(&self, action: usize) -> impl Iterator<Item = &str> {
        self.values[action]
            .iter()
            .filter_map(|argument| match argument {
                Argument::Text(text) => Some(text.as_str()),
                Argument::Path(_) => None,
            })
    }

    /// The converted value of a `type=float` option, if given.
    pub fn float(&self, action: usize) -> Option<f64> {
        match self.numbers[action] {
            Some(ArgNumber::Float(number)) => Some(number),
            _ => None,
        }
    }

    /// The converted value of a `type=int` option, if given.
    pub fn int(&self, action: usize) -> Option<&BigInt> {
        match &self.numbers[action] {
            Some(ArgNumber::Int(number)) => Some(number),
            _ => None,
        }
    }

    /// Whether a `Kind::Flag` action was given.
    pub fn flag(&self, action: usize) -> bool {
        self.seen[action]
    }
}

#[derive(Debug)]
pub enum Outcome {
    Run(Matches),
    /// `-h` was reached before any error: print help and exit 0.
    Help,
    /// `parser.error(message)`: usage and `prog: error: message` on stderr, exit 2.
    Error(String),
}

#[derive(Debug, Default)]
pub struct LegacyArgs {
    pub state: Option<PathBuf>,
    pub now_utc: Option<String>,
    pub self_test: bool,
}

#[derive(Debug)]
pub enum Parsed {
    Run(LegacyArgs),
    /// `-h` was reached before any error: print help and exit 0.
    Help,
    /// `parser.error(message)`: usage and `prog: error: message` on stderr, exit 2.
    Error(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Separator {
    Absent,
    Joined,
    Equals,
}

struct OptionTuple {
    action: Option<usize>,
    option_string: &'static str,
    separator: Separator,
    explicit: Option<OsString>,
}

fn attached_value(arg: &OsStr) -> Option<(&str, OsString)> {
    let bytes = arg.as_bytes();
    let at = bytes.iter().position(|&byte| byte == b'=')?;
    let option = std::str::from_utf8(&bytes[..at]).ok()?;
    let value = &bytes[at + 1..];
    Some((option, OsString::from_vec(value.to_vec())))
}

pub(crate) fn quote_argument(arg: &OsStr) -> String {
    arg.to_str()
        .map_or_else(|| "non-UTF-8 argument".to_owned(), repr_str)
}

/// A leading minus before Unicode decimal digits, optionally a fraction, is positional.
fn is_negative_number(arg: &str) -> bool {
    let arg = arg.strip_suffix('\n').unwrap_or(arg);
    let Some(rest) = arg.strip_prefix('-') else {
        return false;
    };
    match rest.split_once('.') {
        None => !rest.is_empty() && rest.chars().all(is_decimal),
        Some((whole, fraction)) => {
            whole.chars().all(is_decimal)
                && !fraction.is_empty()
                && fraction.chars().all(is_decimal)
        }
    }
}

fn option_tuples(spec: &Spec, arg: &OsStr) -> Vec<OptionTuple> {
    let second = arg.as_bytes().get(1).copied();
    let long = second == Some(b'-');
    let attached = long.then(|| attached_value(arg)).flatten();
    let prefix = attached
        .as_ref()
        .map(|(name, _)| *name)
        .or_else(|| arg.to_str());
    let mut matches = Vec::new();
    for &(option_string, action) in spec.options {
        let candidate =
            if !long && option_string.len() == 2 && second == Some(option_string.as_bytes()[1]) {
                (
                    Separator::Joined,
                    Some(OsString::from_vec(arg.as_bytes()[2..].to_vec())),
                )
            } else if prefix.is_some_and(|prefix| option_string.starts_with(prefix)) {
                attached
                    .as_ref()
                    .map_or((Separator::Absent, None), |(_, value)| {
                        (Separator::Equals, Some(value.clone()))
                    })
            } else {
                continue;
            };
        matches.push(OptionTuple {
            action: Some(action),
            option_string,
            separator: candidate.0,
            explicit: candidate.1,
        });
    }
    matches
}

fn parse_optional(spec: &Spec, arg: &OsStr) -> Result<Option<OptionTuple>, String> {
    if !arg.as_bytes().starts_with(b"-") || arg == "-" {
        return Ok(None);
    }
    let plain = arg.to_str();
    if let Some((name, action)) = spec.lookup(arg.as_bytes()) {
        return Ok(Some(OptionTuple {
            action: Some(action),
            option_string: name,
            separator: Separator::Absent,
            explicit: None,
        }));
    }
    if let Some((name, value)) = attached_value(arg) {
        if let Some((name, action)) = spec.lookup(name.as_bytes()) {
            return Ok(Some(OptionTuple {
                action: Some(action),
                option_string: name,
                separator: Separator::Equals,
                explicit: Some(value),
            }));
        }
    }
    let mut candidates = option_tuples(spec, arg);
    if candidates.len() > 1 {
        let names: Vec<&str> = candidates.iter().map(|tuple| tuple.option_string).collect();
        let option = plain.ok_or_else(|| "option is not valid UTF-8".to_owned())?;
        return Err(format!(
            "ambiguous option: {option} could match {}",
            names.join(", ")
        ));
    }
    if let Some(only) = candidates.pop() {
        return Ok(Some(only));
    }
    if plain.is_some_and(is_negative_number) || arg.as_bytes().contains(&b' ') {
        return Ok(None);
    }
    Ok(Some(OptionTuple {
        action: None,
        option_string: "",
        separator: Separator::Absent,
        explicit: None,
    }))
}

fn argument_error(spec: &Spec, action: usize, message: &str) -> String {
    format!("argument {}: {message}", spec.actions[action].name)
}

/// What `consume_optional` decided for one option argument.
enum Consumed {
    Next(usize),
    Help,
    Error(String),
}

/// Parses the arguments of the original `sweep_stop.py` (without the program name).
pub fn parse(args: &[OsString]) -> Parsed {
    match parse_with(&SWEEP_STOP, args) {
        Outcome::Help => Parsed::Help,
        Outcome::Error(message) => Parsed::Error(message),
        Outcome::Run(matches) => Parsed::Run(LegacyArgs {
            state: matches.path(STATE).map(Path::to_path_buf),
            now_utc: matches.value(NOW_UTC).map(str::to_owned),
            self_test: matches.flag(SELF_TEST),
        }),
    }
}

/// Whether `argparse` classifies the argument as an option string (`O`) rather than a value (`A`) for this parser, or
/// refuses it (an ambiguous abbreviation).
pub(crate) fn is_option_like(spec: &Spec, argument: &OsStr) -> Result<bool, String> {
    parse_optional(spec, argument).map(|found| found.is_some())
}

/// Parses `args` (without the program name) the way `ArgumentParser.parse_args` of the given parser does.
pub fn parse_with(spec: &Spec, args: &[OsString]) -> Outcome {
    match parse_known_with(spec, args) {
        Known::Help => Outcome::Help,
        Known::Error(message) => Outcome::Error(message),
        Known::Run(matches, extras) => {
            if extras.is_empty() {
                return Outcome::Run(matches);
            }
            Outcome::Error(unrecognized(&extras))
        }
    }
}

/// What `ArgumentParser.parse_known_args` of one parser leaves: the values, and the arguments it did not recognise.
#[derive(Debug)]
pub enum Known {
    Run(Matches, Vec<OsString>),
    /// `-h` was reached before any error.
    Help,
    /// `parser.error(message)`.
    Error(String),
}

/// `parser.error("unrecognized arguments: ...")` text for the leftover arguments.
pub fn unrecognized(extras: &[OsString]) -> String {
    match extras
        .iter()
        .map(|arg| arg.to_str())
        .collect::<Option<Vec<_>>>()
    {
        Some(extras) => format!("unrecognized arguments: {}", extras.join(" ")),
        None => "unrecognized argument is not valid UTF-8".to_owned(),
    }
}

/// `parse_known_args`: required actions are checked, leftover arguments are returned instead of refused.
pub fn parse_known_with(spec: &Spec, args: &[OsString]) -> Known {
    let mut pattern: Vec<char> = Vec::with_capacity(args.len());
    let mut tuples: Vec<Option<OptionTuple>> = Vec::with_capacity(args.len());
    let mut index = 0;
    while index < args.len() {
        if args[index] == "--" {
            pattern.push('-');
            tuples.push(None);
            for _ in index + 1..args.len() {
                pattern.push('A');
                tuples.push(None);
            }
            break;
        }
        match parse_optional(spec, &args[index]) {
            Err(message) => return Known::Error(message),
            Ok(None) => {
                pattern.push('A');
                tuples.push(None);
            }
            Ok(Some(tuple)) => {
                pattern.push('O');
                tuples.push(Some(tuple));
            }
        }
        index += 1;
    }

    let mut parsed = Matches::new(spec);
    let mut extras: Vec<OsString> = Vec::new();
    let last_option = tuples.iter().rposition(Option::is_some);
    let mut start = 0;
    while last_option.is_some_and(|last| start <= last) {
        let next = (start..tuples.len())
            .find(|&i| tuples[i].is_some())
            .expect("an option remains");
        extras.extend(args[start..next].iter().cloned());
        start = next;
        match consume_optional(
            spec,
            start,
            args,
            &pattern,
            &mut tuples,
            &mut extras,
            &mut parsed,
        ) {
            Consumed::Next(stop) => start = stop,
            Consumed::Help => return Known::Help,
            Consumed::Error(message) => return Known::Error(message),
        }
    }
    extras.extend(args[start..].iter().cloned());
    // argparse checks required actions before `parse_args` looks at the leftover arguments.
    let missing: Vec<&str> = spec
        .actions
        .iter()
        .enumerate()
        .filter(|(index, action)| action.required && !parsed.seen[*index])
        .map(|(_, action)| action.name)
        .collect();
    if !missing.is_empty() {
        return Known::Error(format!(
            "the following arguments are required: {}",
            missing.join(", ")
        ));
    }
    Known::Run(parsed, extras)
}

/// `_get_values` for a value option: the `type=` conversion, then the `choices` check.
fn convert_value(definition: &ActionDef, text: &str) -> Result<Option<ArgNumber>, String> {
    let invalid = |kind: &str| {
        format!(
            "argument {}: invalid {kind} value: {}",
            definition.name,
            repr_str(text)
        )
    };
    let points = || text.chars().map(u32::from);
    let number = match definition.conversion {
        Conversion::Text | Conversion::Path => None,
        Conversion::Float => Some(ArgNumber::Float(
            float_from_code_points(points()).map_err(|_| invalid("float"))?,
        )),
        Conversion::Int => Some(ArgNumber::Int(
            int_from_code_points(points()).map_err(|_| invalid("int"))?,
        )),
    };
    if !definition.choices.is_empty() && !definition.choices.contains(&text) {
        let allowed: Vec<_> = definition
            .choices
            .iter()
            .map(|choice| repr_str(choice))
            .collect();
        return Err(format!(
            "argument {}: invalid choice: {} (choose from {})",
            definition.name,
            repr_str(text),
            allowed.join(", ")
        ));
    }
    Ok(number)
}

fn consume_optional(
    spec: &Spec,
    start: usize,
    args: &[OsString],
    pattern: &[char],
    tuples: &mut [Option<OptionTuple>],
    extras: &mut Vec<OsString>,
    parsed: &mut Matches,
) -> Consumed {
    let tuple = tuples[start].take().expect("start indexes an option");
    let (mut action, mut option_string, mut separator, mut explicit) = (
        tuple.action,
        tuple.option_string,
        tuple.separator,
        tuple.explicit,
    );
    let mut queued: Vec<(usize, Option<OsString>)> = Vec::new();
    let stop;
    loop {
        let Some(current) = action else {
            extras.push(args[start].clone());
            return Consumed::Next(start + 1);
        };
        if let Some(value) = explicit.take() {
            let takes = usize::from(matches!(
                spec.actions[current].kind,
                Kind::Value | Kind::Append
            ));
            if takes == 0 && !option_string.starts_with("--") && !value.is_empty() {
                if separator == Separator::Equals || value.as_bytes().starts_with(b"-") {
                    return Consumed::Error(argument_error(
                        spec,
                        current,
                        &format!("ignored explicit argument {}", quote_argument(&value)),
                    ));
                }
                queued.push((current, None));
                let next = value.as_bytes().first().copied();
                if let Some((name, next_action)) =
                    next.and_then(|short| spec.lookup(&[b'-', short]))
                {
                    option_string = name;
                    action = Some(next_action);
                    let rest = &value.as_bytes()[1..];
                    if rest.is_empty() {
                        separator = Separator::Absent;
                    } else if rest.starts_with(b"=") {
                        separator = Separator::Equals;
                        explicit = Some(OsString::from_vec(rest[1..].to_vec()));
                    } else {
                        separator = Separator::Joined;
                        explicit = Some(OsString::from_vec(rest.to_vec()));
                    }
                } else {
                    let mut unknown = OsString::from("-");
                    unknown.push(value);
                    extras.push(unknown);
                    stop = start + 1;
                    break;
                }
            } else if takes == 1 {
                stop = start + 1;
                queued.push((current, Some(value)));
                break;
            } else {
                return Consumed::Error(argument_error(
                    spec,
                    current,
                    &format!("ignored explicit argument {}", quote_argument(&value)),
                ));
            }
        } else {
            let wanted = usize::from(matches!(
                spec.actions[current].kind,
                Kind::Value | Kind::Append
            ));
            if wanted == 1 && pattern.get(start + 1) != Some(&'A') {
                return Consumed::Error(argument_error(spec, current, "expected one argument"));
            }
            stop = start + 1 + wanted;
            let value = (wanted == 1).then(|| args[start + 1].clone());
            queued.push((current, value));
            break;
        }
    }
    for (action, value) in queued {
        let definition = &spec.actions[action];
        if definition.kind == Kind::Help {
            return Consumed::Help;
        }
        if let Some(raw) = value {
            let value = if definition.conversion == Conversion::Path {
                Argument::Path(PathBuf::from(raw))
            } else {
                let Ok(text) = raw.into_string() else {
                    return Consumed::Error(argument_error(
                        spec,
                        action,
                        "value is not valid UTF-8",
                    ));
                };
                match convert_value(definition, &text) {
                    Ok(number) => parsed.numbers[action] = number,
                    Err(message) => return Consumed::Error(message),
                }
                Argument::Text(text)
            };
            if definition.kind != Kind::Append {
                parsed.values[action].clear();
            }
            parsed.values[action].push(value);
        }
        parsed.seen[action] = true;
    }
    Consumed::Next(stop)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_strs(args: &[&str]) -> Parsed {
        parse(&args.iter().map(OsString::from).collect::<Vec<_>>())
    }

    fn error_of(args: &[&str]) -> String {
        match parse_strs(args) {
            Parsed::Error(message) => message,
            Parsed::Help => "HELP".to_string(),
            Parsed::Run(_) => "RUN".to_string(),
        }
    }

    #[test]
    fn terminator_keeps_the_dash_dash_and_everything_after_it_as_extras() {
        assert_eq!(
            error_of(&["--", "--help"]),
            "unrecognized arguments: -- --help"
        );
        assert_eq!(
            error_of(&["--state", "-", "--now-utc", "x", "--", "--self-test"]),
            "unrecognized arguments: -- --self-test"
        );
    }

    #[test]
    fn explicit_argument_rules_for_flags() {
        assert_eq!(
            error_of(&["--help=unexpected"]),
            "argument -h/--help: ignored explicit argument 'unexpected'"
        );
        assert_eq!(
            error_of(&["--self-test=true"]),
            "argument --self-test: ignored explicit argument 'true'"
        );
        assert_eq!(error_of(&["-hh"]), "HELP");
        assert_eq!(error_of(&["-hbad"]), "HELP");
        assert_eq!(
            error_of(&["--s"]),
            "ambiguous option: --s could match --state, --self-test"
        );
    }

    #[test]
    fn values_and_negative_numbers() {
        assert!(matches!(
            parse_strs(&["--state", "-5", "--now-utc", "x"]),
            Parsed::Run(_)
        ));
        assert!(
            matches!(
                parse_strs(&["--state", "-\u{661}", "--now-utc", "x"]),
                Parsed::Run(_)
            ),
            "Arabic-Indic digits are digits"
        );
        assert_eq!(
            error_of(&["--state"]),
            "argument --state: expected one argument"
        );
        assert_eq!(
            error_of(&["--state", "--", "x"]),
            "argument --state: expected one argument"
        );
    }
}

/// Indices of the `render_report.py` actions.
pub mod render_report_args {
    pub const SWEEP_INDEX: usize = 1;
    pub const VERDICT_JSON: usize = 2;
    pub const LITE_ONLY: usize = 3;
    pub const LITE_RAW_JSON: usize = 4;
    pub const ROOFLINE_JSON: usize = 5;
    pub const BENCH_MODE_JSON: usize = 6;
    pub const OUT_DIR: usize = 7;
    pub const STDOUT: usize = 8;
}

/// The original `render_report.py` parser.
pub const RENDER_REPORT: Spec = Spec {
    prog: "render_report.sh",
    actions: &[
        ActionDef {
            name: "-h/--help",
            kind: Kind::Help,
            ..PLAIN
        },
        path_option("--sweep-index", false),
        path_option("--verdict-json", false),
        flag("--lite-only"),
        path_option("--lite-raw-json", false),
        path_option("--roofline-json", false),
        path_option("--bench-mode-json", false),
        path_option("--out-dir", false),
        flag("--stdout"),
    ],
    options: &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--sweep-index", render_report_args::SWEEP_INDEX),
        ("--verdict-json", render_report_args::VERDICT_JSON),
        ("--lite-only", render_report_args::LITE_ONLY),
        ("--lite-raw-json", render_report_args::LITE_RAW_JSON),
        ("--roofline-json", render_report_args::ROOFLINE_JSON),
        ("--bench-mode-json", render_report_args::BENCH_MODE_JSON),
        ("--out-dir", render_report_args::OUT_DIR),
        ("--stdout", render_report_args::STDOUT),
    ],
    layouts: crate::help_layouts_render_report::LAYOUTS,
};

/// Indices of the `render_sweep_map.py` actions.
pub mod sweep_map_args {
    pub const STATE: usize = 1;
    pub const STOP_JSON: usize = 2;
    pub const OUT_MD: usize = 3;
    pub const OUT_JSON: usize = 4;
    pub const SELF_TEST: usize = 5;
}

/// The original `render_sweep_map.py` parser.
pub const RENDER_SWEEP_MAP: Spec = Spec {
    prog: "render_sweep_map.sh",
    actions: &[
        ActionDef {
            name: "-h/--help",
            kind: Kind::Help,
            ..PLAIN
        },
        path_option("--state", false),
        path_option("--stop-json", false),
        path_option("--out-md", false),
        path_option("--out-json", false),
        flag("--self-test"),
    ],
    options: &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--state", sweep_map_args::STATE),
        ("--stop-json", sweep_map_args::STOP_JSON),
        ("--out-md", sweep_map_args::OUT_MD),
        ("--out-json", sweep_map_args::OUT_JSON),
        ("--self-test", sweep_map_args::SELF_TEST),
    ],
    layouts: crate::help_layouts_render_sweep_map::LAYOUTS,
};

/// Indices of the `render_max_report.py` actions.
pub mod max_report_args {
    pub const MAX_INDEX: usize = 1;
    pub const OUT_DIR: usize = 2;
    pub const STDOUT: usize = 3;
}

/// The original `render_max_report.py` parser (`--max-index` is required).
pub const RENDER_MAX_REPORT: Spec = Spec {
    prog: "render_max_report.sh",
    actions: &[
        ActionDef {
            name: "-h/--help",
            kind: Kind::Help,
            ..PLAIN
        },
        path_option("--max-index", true),
        path_option("--out-dir", false),
        flag("--stdout"),
    ],
    options: &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--max-index", max_report_args::MAX_INDEX),
        ("--out-dir", max_report_args::OUT_DIR),
        ("--stdout", max_report_args::STDOUT),
    ],
    layouts: crate::help_layouts_render_max_report::LAYOUTS,
};

/// Indices of the `publish_benchmark_record.py` actions.
pub mod publish_args {
    pub const SWEEP_INDEX: usize = 1;
    pub const VERDICT_JSON: usize = 2;
    pub const LITE_RAW_JSON: usize = 3;
    pub const OUT_DIR: usize = 4;
    pub const STDOUT: usize = 5;
}

/// The original `publish_benchmark_record.py` parser.
pub const PUBLISH_BENCHMARK_RECORD: Spec = Spec {
    prog: "publish_benchmark_record.sh",
    actions: &[
        ActionDef {
            name: "-h/--help",
            kind: Kind::Help,
            ..PLAIN
        },
        path_option("--sweep-index", false),
        path_option("--verdict-json", false),
        path_option("--lite-raw-json", false),
        path_option("--out-dir", false),
        flag("--stdout"),
    ],
    options: &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--sweep-index", publish_args::SWEEP_INDEX),
        ("--verdict-json", publish_args::VERDICT_JSON),
        ("--lite-raw-json", publish_args::LITE_RAW_JSON),
        ("--out-dir", publish_args::OUT_DIR),
        ("--stdout", publish_args::STDOUT),
    ],
    layouts: crate::help_layouts_publish_benchmark_record::LAYOUTS,
};

// ── dataset_prep.py ─────────────────────────────────────────────────────────────

const HELP_DEF: ActionDef = ActionDef {
    name: "-h/--help",
    kind: Kind::Help,
    ..PLAIN
};

/// The top-level parser of `dataset_prep.py`: `-h` and the required subcommand (handled by the dispatcher in
/// [`crate::dataset_prep_cli`], because the subcommand word hands the rest of the line to its own parser).
pub const DATASET_TOP: Spec = Spec::with_layouts(
    "dataset_prep.sh",
    &[HELP_DEF],
    &[("-h", HELP_ACTION), ("--help", HELP_ACTION)],
    crate::help_layouts_dataset_prep::LAYOUTS_TOP,
);

/// Indices of the `prepare` subcommand's actions.
pub mod dataset_prepare_args {
    pub const SPEC: usize = 1;
    pub const TOKSTAGE: usize = 2;
    pub const CACHE: usize = 3;
    pub const IMAGE: usize = 4;
    pub const BUDGET_MIB: usize = 5;
    pub const INPUT_LEN: usize = 6;
    pub const OUTPUT_LEN: usize = 7;
    pub const TIMEOUT_S: usize = 8;
}

pub const DATASET_PREPARE: Spec = Spec::with_layouts(
    "dataset_prep.sh prepare",
    &[
        HELP_DEF,
        path_option("--spec", true),
        path_option("--tokstage", true),
        path_option("--cache", true),
        text_option("--image", true),
        text_option("--budget-mib", true),
        text_option("--input-len", true),
        text_option("--output-len", true),
        text_option("--timeout-s", false),
    ],
    &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--spec", dataset_prepare_args::SPEC),
        ("--tokstage", dataset_prepare_args::TOKSTAGE),
        ("--cache", dataset_prepare_args::CACHE),
        ("--image", dataset_prepare_args::IMAGE),
        ("--budget-mib", dataset_prepare_args::BUDGET_MIB),
        ("--input-len", dataset_prepare_args::INPUT_LEN),
        ("--output-len", dataset_prepare_args::OUTPUT_LEN),
        ("--timeout-s", dataset_prepare_args::TIMEOUT_S),
    ],
    crate::help_layouts_dataset_prep::LAYOUTS_PREPARE,
);

pub const DATASET_PREPARE_NATIVE: Spec = Spec::with_layouts(
    "dataset_prep.sh prepare-native",
    &[
        HELP_DEF,
        path_option("--spec", true),
        path_option("--tokstage", true),
        path_option("--cache", true),
        text_option("--version", true),
        text_option("--budget-mib", true),
        text_option("--input-len", true),
        text_option("--output-len", true),
        text_option("--timeout-s", false),
    ],
    &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--spec", dataset_prepare_args::SPEC),
        ("--tokstage", dataset_prepare_args::TOKSTAGE),
        ("--cache", dataset_prepare_args::CACHE),
        ("--version", dataset_prepare_args::IMAGE),
        ("--budget-mib", dataset_prepare_args::BUDGET_MIB),
        ("--input-len", dataset_prepare_args::INPUT_LEN),
        ("--output-len", dataset_prepare_args::OUTPUT_LEN),
        ("--timeout-s", dataset_prepare_args::TIMEOUT_S),
    ],
    &[crate::help_layouts::Layout {
        from_columns: 0,
        usage: "usage: dataset_prep.sh prepare-native --spec SPEC --tokstage DIR --cache DIR --version VERSION --budget-mib MIB --input-len N --output-len N [--timeout-s N]\n",
        help: "usage: dataset_prep.sh prepare-native --spec SPEC --tokstage DIR --cache DIR --version VERSION --budget-mib MIB --input-len N --output-len N [--timeout-s N]\n",
    }],
);

/// Indices of the `slice` subcommand's actions.
pub mod dataset_slice_args {
    pub const SPEC: usize = 1;
    pub const CACHE: usize = 2;
    pub const RUN_INDEX: usize = 3;
    pub const COUNT: usize = 4;
    pub const INPUT_LEN: usize = 5;
    pub const OUTPUT_LEN: usize = 6;
    pub const OUT: usize = 7;
    pub const SIDECAR: usize = 8;
    pub const TOKENIZER_LABEL: usize = 9;
    pub const SWEEP_SALT: usize = 10;
}

pub const DATASET_SLICE: Spec = Spec::with_layouts(
    "dataset_prep.sh slice",
    &[
        HELP_DEF,
        path_option("--spec", true),
        path_option("--cache", true),
        text_option("--run-index", true),
        text_option("--count", true),
        text_option("--input-len", true),
        text_option("--output-len", true),
        path_option("--out", true),
        path_option("--sidecar", true),
        text_option("--tokenizer-label", true),
        text_option("--sweep-salt", false),
    ],
    &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--spec", dataset_slice_args::SPEC),
        ("--cache", dataset_slice_args::CACHE),
        ("--run-index", dataset_slice_args::RUN_INDEX),
        ("--count", dataset_slice_args::COUNT),
        ("--input-len", dataset_slice_args::INPUT_LEN),
        ("--output-len", dataset_slice_args::OUTPUT_LEN),
        ("--out", dataset_slice_args::OUT),
        ("--sidecar", dataset_slice_args::SIDECAR),
        ("--tokenizer-label", dataset_slice_args::TOKENIZER_LABEL),
        ("--sweep-salt", dataset_slice_args::SWEEP_SALT),
    ],
    crate::help_layouts_dataset_prep::LAYOUTS_SLICE,
);

/// Indices of the `synthetic-sidecar` subcommand's actions.
pub mod dataset_synthetic_args {
    pub const INPUT_LEN: usize = 1;
    pub const OUTPUT_LEN: usize = 2;
    pub const SIDECAR: usize = 3;
}

pub const DATASET_SYNTHETIC_SIDECAR: Spec = Spec::with_layouts(
    "dataset_prep.sh synthetic-sidecar",
    &[
        HELP_DEF,
        text_option("--input-len", true),
        text_option("--output-len", true),
        path_option("--sidecar", true),
    ],
    &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--input-len", dataset_synthetic_args::INPUT_LEN),
        ("--output-len", dataset_synthetic_args::OUTPUT_LEN),
        ("--sidecar", dataset_synthetic_args::SIDECAR),
    ],
    crate::help_layouts_dataset_prep::LAYOUTS_SYNTHETIC_SIDECAR,
);
