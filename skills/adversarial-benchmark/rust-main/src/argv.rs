//! The `turn_budget.sh` command-line table (moved out of the delivered `sweep_stop::argv`, plan_26120905 X3).

use sweep_stop::argv::{flag, number, text_option, ActionDef, Conversion, Kind, Spec, HELP_ACTION, PLAIN};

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
pub const TURN_BUDGET: Spec = Spec::with_layouts(
    "turn_budget.sh",
    &[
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
    &[
        ("-h", HELP_ACTION),
        ("--help", HELP_ACTION),
        ("--max-turns", turn_budget_args::MAX_TURNS),
        ("--timeout-seconds", turn_budget_args::TIMEOUT_SECONDS),
        ("--source", turn_budget_args::SOURCE),
        ("--caps", turn_budget_args::CAPS),
        ("--self-test", turn_budget_args::SELF_TEST),
    ],
    crate::help_layouts_turn_budget::LAYOUTS,
);

