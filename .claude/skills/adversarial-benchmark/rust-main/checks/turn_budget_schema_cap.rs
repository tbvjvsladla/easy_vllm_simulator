//! `role_contract::turn_budget::schema_cap_at` against the request schema it reads (`.claude/schemas/agent-control-request.schema.json`,
//! main-only: the A2A caller plane). Moved here from role-contract's unit tests (plan_26120905 X3): role-contract is delivered to a sub,
//! where the schema is absent; this crate owns the `turn_budget` program and is built only on the main.

use role_contract::turn_budget::{schema_cap_at, Failure, RaisedKind};
use std::path::Path;

#[test]
fn schema_cap_distinguishes_budget_refusal_from_read_failure() {
    let schema = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../.claude/schemas/agent-control-request.schema.json");
    assert!(schema.is_file(), "the request schema: {}", schema.display());
    let Err(Failure::Raised(refused)) = schema_cap_at("missing_cap", &schema) else {
        panic!("an absent schema cap must be refused");
    };
    assert_eq!(refused.kind(), RaisedKind::Exit(1));
    assert!(refused.is_system_exit());
    assert_eq!(refused.class, "SystemExit");
    assert_eq!(
        refused.message_text(),
        format!("[turn-budget] FAIL: 요청 스키마에서 missing_cap 상한을 읽지 못했다 — {}", schema.display())
    );

    let Err(Failure::Raised(unreadable)) = schema_cap_at("max_turns", Path::new("\0")) else {
        panic!("a path with a NUL byte must be rejected");
    };
    assert_eq!(unreadable.kind(), RaisedKind::Value);
    assert!(!unreadable.is_system_exit());
    assert_eq!(unreadable.class, "ValueError");
    assert_eq!(unreadable.message_text(), "embedded null byte");
}
