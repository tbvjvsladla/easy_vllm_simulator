//! Local launch state and the read boundary for persisted records.

use super::{dumps_pretty, remote, Ctx, Env, Field, Identity, ShellJson, Value};
use agent_runtime_support::serde_json::json;
use std::collections::BTreeMap;
use std::path::Path;

pub(super) fn read(bytes: &[u8]) -> Result<ShellJson, agent_runtime_support::pyjson::LoadError> {
    // Existing run state and proof readers replace invalid UTF-8 and keep the
    // historical JSON parser's number and surrogate behavior when needed.
    ShellJson::text(&String::from_utf8_lossy(bytes))
}

pub(super) fn path<'a>(root: Field<'a>, keys: &[&str]) -> Option<Field<'a>> {
    keys.iter()
        .try_fold(root, |doc, key| remote::member(doc, key))
}

pub(super) fn pretty(mut doc: Value) -> String {
    doc.sort_all_objects();
    agent_runtime_support::json::pretty(&doc) + "\n"
}

pub(super) fn preserved_text(doc: Field<'_>) -> String {
    match doc {
        Field::Native(doc) => pretty(doc.clone()),
        Field::Historical(doc) => dumps_pretty(doc),
    }
}

pub(super) fn client_recipe(state: Field<'_>) -> Env {
    match path(state, &["runtime_env_recipe", "main"]) {
        Some(Field::Native(Value::Object(fields))) => fields
            .iter()
            .map(|(key, value)| (key.clone(), Field::Native(value).display()))
            .collect(),
        Some(Field::Historical(super::PyValue::Dict(fields))) => fields
            .iter()
            .map(|(key, value)| {
                (
                    key.to_utf8().unwrap_or_default(),
                    super::py_str(Some(value)),
                )
            })
            .collect(),
        _ => Env::new(),
    }
}

pub(super) fn atomic_write(path: &Path, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
    let tmp = path.with_file_name(format!(
        "{}.tmp",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("x")
    ));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum IdentityKind {
    Serve,
    Watchdog,
    Renew,
}

impl IdentityKind {
    fn label(self) -> &'static str {
        match self {
            Self::Serve => "serve",
            Self::Watchdog => "watchdog",
            Self::Renew => "renew",
        }
    }
}

pub(super) struct RecordedIdentity {
    pub(super) identity: Identity,
    pub(super) kind: IdentityKind,
    pub(super) target_role: Option<String>,
}

impl RecordedIdentity {
    fn frame(&self) -> Value {
        let mut row = self.identity.frame();
        row["kind"] = json!(self.kind.label());
        if let Some(role) = &self.target_role {
            row["target_role"] = json!(role);
        }
        row
    }
}

#[derive(Default)]
pub(super) struct InstallState {
    pub(super) wheel_tool_sha256: Option<String>,
    pub(super) wheel_accept_sha256: Option<String>,
    pub(super) pip_freeze_rel: BTreeMap<String, String>,
    pub(super) script_rel: Option<String>,
    pub(super) runtime_env_recipe: Option<BTreeMap<String, Env>>,
    pub(super) client_vllm: Option<String>,
}

pub(super) enum LaunchRecord {
    Written(String),
    Failed(String),
}

pub(super) struct LaunchState {
    pub(super) created_utc: String,
    pub(super) preserve_rel: String,
    pub(super) attestation_rel: String,
    pub(super) budget_declared: [bool; 2],
    pub(super) budget_ttl_s: Option<i64>,
    pub(super) roots_created: BTreeMap<String, Vec<&'static str>>,
    pub(super) identities: Vec<RecordedIdentity>,
    pub(super) root_bytes: BTreeMap<String, BTreeMap<String, i64>>,
    pub(super) install: InstallState,
    pub(super) launch_record: Option<LaunchRecord>,
    pub(super) up_completed_utc: Option<String>,
}

impl LaunchState {
    pub(super) fn new(created_utc: &str, preserve_rel: String, budget_declared: [bool; 2]) -> Self {
        Self {
            created_utc: created_utc.to_owned(),
            attestation_rel: format!("{preserve_rel}/cleanup_attestation.json"),
            preserve_rel,
            budget_declared,
            budget_ttl_s: None,
            roots_created: BTreeMap::new(),
            identities: Vec::new(),
            root_bytes: BTreeMap::new(),
            install: InstallState::default(),
            launch_record: None,
            up_completed_utc: None,
        }
    }

    pub(super) fn frame(&self, ctx: &Ctx) -> Value {
        let ids: Vec<_> = self
            .identities
            .iter()
            .map(RecordedIdentity::frame)
            .collect();
        let mut doc = json!({
            "schema_version": 1,
            "kind": "native_multinode_state",
            "run_id": ctx.run_id,
            "cell": ctx.cell,
            "campaign_id": ctx.campaign_id,
            "created_utc": self.created_utc,
            "sub_host": ctx.sub_host,
            "nodes": {"main": ctx.main.frame(), "sub": ctx.sub.frame()},
            "ports": {"serve": ctx.serve_port, "ray": ctx.ray_port},
            "preserve_rel": self.preserve_rel,
            "proof_rel": ctx.proof_rel,
            "attestation_rel": self.attestation_rel,
            "budget_declared": {"main": self.budget_declared[0], "sub": self.budget_declared[1]},
            "roots_created": self.roots_created,
            "identities": ids,
        });
        if let Some(ttl) = self.budget_ttl_s {
            doc["budget_ttl_s"] = json!(ttl);
        }
        if !self.root_bytes.is_empty() {
            doc["root_bytes"] = json!(self.root_bytes);
        }
        let install = &self.install;
        if let Some(sha) = &install.wheel_tool_sha256 {
            doc["wheel_tool_sha256"] = json!(sha);
        }
        if let Some(sha) = &install.wheel_accept_sha256 {
            doc["wheel_accept_sha256"] = json!(sha);
        }
        if !install.pip_freeze_rel.is_empty() {
            doc["pip_freeze_rel"] = json!(install.pip_freeze_rel);
        }
        if let Some(rel) = &install.script_rel {
            doc["native_install_rel"] = json!(rel);
        }
        if let Some(recipe) = &install.runtime_env_recipe {
            doc["runtime_env_recipe"] = json!(recipe);
        }
        if let Some(client) = &install.client_vllm {
            doc["client_vllm"] = json!(client);
        }
        match &self.launch_record {
            Some(LaunchRecord::Written(rel)) => doc["native_launch_rel"] = json!(rel),
            Some(LaunchRecord::Failed(error)) => doc["native_launch_error"] = json!(error),
            None => {}
        }
        if let Some(utc) = &self.up_completed_utc {
            doc["up_completed_utc"] = json!(utc);
        }
        doc
    }
}

pub(super) fn items(field: Option<Field<'_>>) -> impl Iterator<Item = Field<'_>> {
    remote::items(field).map(|item| match item {
        Field::Historical(item) => Field::Historical(item.peel()),
        item => item,
    })
}

pub(super) fn freeze_paths(state: Field<'_>) -> Vec<String> {
    match remote::member(state, "pip_freeze_rel") {
        Some(Field::Native(Value::Object(fields))) => fields
            .values()
            .filter_map(|value| value.as_str().map(String::from))
            .collect(),
        Some(Field::Historical(super::PyValue::Dict(fields))) => fields
            .iter()
            .filter_map(|(_, value)| super::as_str(Some(value)))
            .collect(),
        _ => Vec::new(),
    }
}
