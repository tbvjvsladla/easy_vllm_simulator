//! The repository inputs of the bench owner, declared at one place (plan_26120905 X1). A `RepoInput::runtime` is delivered
//! with the crate by the sub render; a `RepoInput::main_only` is the main's alone (the readers say what a sub does instead).

pub use role_contract::repo_input::RepoInput;

/// The 4-way parity predicate's launcher (`topology_parity` of this crate).
pub const TOPOLOGY_PARITY_LAUNCHER: RepoInput = RepoInput::runtime(".claude/policies/runtime/topology_parity.sh");
/// The node scan's launcher (`scan_node` of this crate).
pub const SCAN_NODE_LAUNCHER: RepoInput = RepoInput::runtime(".claude/skills/terraforming_node/scripts/scan_node.sh");
/// The multi-topology serve owner: a sub is a single-topology a2a agent (`node_role_contract`), so a multi teardown never
/// runs there.
pub const MULTINODE_SERVE_SMOKE: RepoInput =
    RepoInput::main_only(".claude/skills/upstream-version-watch/scripts/multinode_serve_smoke.sh");
/// The main's root registry (`policy:ROOT_SURFACE_REGISTRY`): a sub derives its root surface instead (campaign_write
/// `root_surface`, plan_26120905 X4).
pub const ROOT_REGISTRY: RepoInput = RepoInput::main_only(".claude/policies/root_registry.json");
/// The write roots a sub is given; half of a sub's derived root surface.
pub const SUB_WRITE_ROOTS: RepoInput = RepoInput::runtime(".claude/skills/terraforming_node/sub_node/write_roots.tsv");
