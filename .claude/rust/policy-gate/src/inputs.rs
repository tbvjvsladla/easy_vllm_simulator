//! The repository inputs of the policy gate, declared at one place (plan_26120905 X1): the sub render delivers each
//! `RepoInput::runtime` with the crate, so the readers below and the delivered set cannot drift apart.

pub use role_contract::repo_input::RepoInput;

/// The completion gate's launcher (`completion_gate` of this crate).
pub const COMPLETION_GATE_LAUNCHER: RepoInput = RepoInput::runtime(".claude/policies/runtime/completion_gate.sh");
/// The document-naming launcher (`doc_naming` of this crate).
pub const DOC_NAMING_LAUNCHER: RepoInput = RepoInput::runtime(".claude/policies/runtime/doc_naming.sh");
/// The schemas the completion gate validates against.
pub const WORK_MANIFEST_SCHEMA: RepoInput = RepoInput::runtime(".claude/schemas/work-manifest.schema.json");
pub const COMPLETION_MANIFEST_SCHEMA: RepoInput = RepoInput::runtime(".claude/schemas/completion-manifest.schema.json");
pub const SIDE_EFFECT_AUTHORIZATION_SCHEMA: RepoInput =
    RepoInput::runtime(".claude/schemas/side-effect-authorization.schema.json");
