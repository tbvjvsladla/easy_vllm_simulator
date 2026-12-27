//! Provider abstraction, declarative capability table, normalized native-event observation,
//! and static adapter registry for inner harnesses (`claude_code`, `codex_cli`, `agy`).

pub mod common;

use crate::agent_control::RunnerAlias;
use crate::provider_agy::AgyAdapter;
use crate::provider_claude_code::ClaudeCodeAdapter;
use crate::provider_codex_cli::CodexCliAdapter;
use agent_runtime_support::serde_json::Value;

/// Declarative per-provider capability table that replaces scattered provider-name string switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderCapabilities {
    pub schema_version: u8,
    pub wall_time_only: bool,
    pub native_turn_limit: bool,
    pub supports_write_deny_plane: bool,
    pub supports_c22_profiles: bool,
    pub supports_capture_native_events: bool,
    pub uses_effect_only_bundle_i: bool,
    pub strict_denial_requires_no_exec: bool,
    pub supports_local_settings_file: bool,
    pub prompt_byte_limit: Option<usize>,
}

/// Normalized native tool category used by permission-canary observation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    Command,
    Write,
    Other,
}

/// Provider-neutral record of one native tool invocation or denial observed in `raw_events`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedToolEvent {
    pub kind: ToolKind,
    /// Shell command text for [`ToolKind::Command`], or file path for [`ToolKind::Write`].
    pub target: String,
    pub executed: bool,
    pub denied: bool,
    /// Command exit code when explicitly reported by the provider's native stream.
    pub exit_code: Option<i32>,
    pub output: String,
    /// Optional deduplication key for repeated denial updates belonging to one tool step.
    pub denial_key: Option<String>,
    /// Diagnostic label emitted when a denial does not match any declared canary probe.
    pub raw_label: String,
}

/// Provider-neutral view of native tool executions and permission denials extracted from a result.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NormalizedObservation {
    /// Observed native tool steps (attempted calls and their execution/denial outcome).
    pub tool_events: Vec<NormalizedToolEvent>,
    /// Summary-level permission denials not attached to a `tool_use` step (e.g., Claude `result.permission_denials` without `tool_use`).
    pub orphan_denials: Vec<NormalizedToolEvent>,
    /// Count of summary-level denied actions that matched no native tool step (e.g., AGY `result.denied_actions`).
    pub unmatched_result_denials: usize,
    /// Whether `PERMISSION_DENIED` requires at least one matched denial step in `raw_events`.
    pub requires_observed_denial_step: bool,
}

/// Structured denial count extracted from a provider result for ledger accounting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DenialReport {
    pub count: Option<i64>,
    pub source: &'static str,
}

/// Uniform interface implemented by every inner-harness provider adapter.
pub trait ProviderAdapter: Send + Sync {
    /// Canonical provider name (`"claude_code"`, `"codex_cli"`, `"agy"`).
    fn name(&self) -> &'static str;

    /// Declarative capability metadata for this provider.
    fn capabilities(&self) -> ProviderCapabilities;

    /// JSON capability document surfaced by `agent_control runners`.
    fn supports(&self) -> Value;

    /// Closed runner alias table mapping alias -> `(backend, model)`.
    fn runner_aliases(&self) -> &'static [RunnerAlias];

    /// Closed backend -> default model table (first entry is the provider's default backend).
    fn backend_default_models(&self) -> &'static [(&'static str, &'static str)];

    /// Provider-specific request validation errors (`None` when the provider adds no extra rules).
    fn request_violations(&self, request: &Value) -> Option<Vec<String>>;

    /// Dispatches a validated request and returns a schema-conforming result envelope.
    fn invoke(&self, request: &Value) -> Value;

    /// Classifies a runner-plane failure (`None` for transport or task-plane outcomes).
    fn classify_runner_failure(
        &self,
        payload: Option<&Value>,
        returncode: i32,
        transport: &str,
        stderr: &str,
    ) -> Option<Value>;

    /// Extracts normalized tool execution and denial events from `result["raw_events"]`.
    fn extract_observation(&self, result: &Value) -> NormalizedObservation;

    /// Extracts the provider-reported denial count and provenance for ledger recording.
    fn denial_report(&self, result: &Value) -> DenialReport;
}

static CLAUDE_CODE: ClaudeCodeAdapter = ClaudeCodeAdapter;
static CODEX_CLI: CodexCliAdapter = CodexCliAdapter;
static AGY: AgyAdapter = AgyAdapter;

static ADAPTERS: &[&'static dyn ProviderAdapter] = &[&CLAUDE_CODE, &CODEX_CLI, &AGY];

/// Static lookup registry over all compiled inner-harness provider adapters.
pub struct ProviderRegistry;

impl ProviderRegistry {
    /// Canonical provider names in registration order.
    pub const NAMES: &'static [&'static str] = &["claude_code", "codex_cli", "agy"];

    /// Looks up an adapter by canonical provider name.
    #[must_use]
    pub fn get(name: &str) -> Option<&'static dyn ProviderAdapter> {
        ADAPTERS.iter().copied().find(|adapter| adapter.name() == name)
    }

    /// Returns all registered provider adapters.
    #[must_use]
    pub fn all() -> &'static [&'static dyn ProviderAdapter] {
        ADAPTERS
    }

    /// Returns canonical names of all registered providers.
    #[must_use]
    pub fn names() -> &'static [&'static str] {
        Self::NAMES
    }

    /// Returns `true` if `name` is a registered provider.
    #[must_use]
    pub fn is_known(name: &str) -> bool {
        Self::get(name).is_some()
    }

    /// Returns the declarative capability table for `name`, if registered.
    #[must_use]
    pub fn capabilities(name: &str) -> Option<ProviderCapabilities> {
        Self::get(name).map(ProviderAdapter::capabilities)
    }

    /// Returns `true` if `name` is a wall-time-only provider without native turn limits.
    #[must_use]
    pub fn is_wall_time_only(name: &str) -> bool {
        Self::capabilities(name).is_some_and(|c| c.wall_time_only)
    }

    /// Returns the request/result schema version for `name` (defaults to `1` for unknown names).
    #[must_use]
    pub fn schema_version_for(name: &str) -> i64 {
        Self::capabilities(name).map_or(1, |c| i64::from(c.schema_version))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_exposes_all_three_providers_and_capabilities() {
        assert_eq!(ProviderRegistry::names(), &["claude_code", "codex_cli", "agy"]);
        assert_eq!(ProviderRegistry::all().len(), 3);
        assert!(ProviderRegistry::is_known("claude_code"));
        assert!(ProviderRegistry::is_known("codex_cli"));
        assert!(ProviderRegistry::is_known("agy"));
        assert!(!ProviderRegistry::is_known("unknown"));

        let claude = ProviderRegistry::capabilities("claude_code").unwrap();
        assert_eq!(claude.schema_version, 1);
        assert!(!claude.wall_time_only);
        assert!(claude.native_turn_limit);
        assert!(claude.supports_write_deny_plane);
        assert!(!claude.supports_c22_profiles);
        assert!(claude.supports_capture_native_events);
        assert!(!claude.uses_effect_only_bundle_i);
        assert!(!claude.strict_denial_requires_no_exec);
        assert!(!claude.supports_local_settings_file);
        assert_eq!(claude.prompt_byte_limit, None);

        let codex = ProviderRegistry::capabilities("codex_cli").unwrap();
        assert_eq!(codex.schema_version, 2);
        assert!(codex.wall_time_only);
        assert!(!codex.native_turn_limit);
        assert!(!codex.supports_write_deny_plane);
        assert!(codex.supports_c22_profiles);
        assert!(!codex.supports_capture_native_events);
        assert!(codex.uses_effect_only_bundle_i);
        assert!(!codex.strict_denial_requires_no_exec);
        assert!(!codex.supports_local_settings_file);
        assert_eq!(codex.prompt_byte_limit, None);

        let agy = ProviderRegistry::capabilities("agy").unwrap();
        assert_eq!(agy.schema_version, 2);
        assert!(agy.wall_time_only);
        assert!(!agy.native_turn_limit);
        assert!(agy.supports_write_deny_plane);
        assert!(!agy.supports_c22_profiles);
        assert!(!agy.supports_capture_native_events);
        assert!(!agy.uses_effect_only_bundle_i);
        assert!(agy.strict_denial_requires_no_exec);
        assert!(agy.supports_local_settings_file);
        assert_eq!(agy.prompt_byte_limit, Some(100_000));

        assert!(!ProviderRegistry::is_wall_time_only("claude_code"));
        assert!(ProviderRegistry::is_wall_time_only("codex_cli"));
        assert!(ProviderRegistry::is_wall_time_only("agy"));
        assert_eq!(ProviderRegistry::schema_version_for("claude_code"), 1);
        assert_eq!(ProviderRegistry::schema_version_for("codex_cli"), 2);
        assert_eq!(ProviderRegistry::schema_version_for("agy"), 2);
        assert_eq!(ProviderRegistry::schema_version_for("unknown"), 1);
    }

    #[test]
    fn provider_adapters_are_send_and_sync_with_tables() {
        fn assert_send_sync<T: Send + Sync + ?Sized>() {}
        assert_send_sync::<dyn ProviderAdapter>();
        for adapter in ProviderRegistry::all() {
            assert!(adapter.supports().is_object());
            assert!(!adapter.runner_aliases().is_empty());
            assert!(!adapter.backend_default_models().is_empty());
        }
    }
}
