//! Main-only adversarial-benchmark programs (plan_26120905 X3: the crate boundary is the delivery boundary). `turn_budget`
//! checks the turn budget a caller declares for an A2A control request (the relay side); a sub never issues one.

pub mod argv;
mod help_layouts_turn_budget;
pub mod turn_budget_cli;
