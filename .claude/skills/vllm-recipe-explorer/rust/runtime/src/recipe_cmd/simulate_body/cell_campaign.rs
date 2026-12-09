//! The explorer inside a campaign cell (plan_26120919 §2 입력 영수증·지문 · §5): the cell binding of a real `simulate`.
//!
//! The candidate `campaigns/<id>/cells/<cell>/lockset.json` binds the run to a cell. Bound, a real run
//! - reads the cell trial ledger (`cells/<cell>/trial_ledger.jsonl`, every provenance) for the decisions earlier runs took, and
//!   the identity ledger (`campaign_init --identity-op show`) for the refuted axes still in force, so a recurrence across runs
//!   is judged like one inside a run ([`crate::explorer_search::Search`]);
//! - takes the KV block size frozen for (model, image_digest) on the campaign block-size ledger, so a re-measured clamp maps
//!   to blocks deterministically across runs;
//! - asks the receipt gate (`campaign_init --identity-op receipt`) before every load and stops before the load when the same
//!   input already FAILed; records each trial's result on that receipt and each in-run axis refutation on the identity ledger;
//! - appends every trial (with its decision fingerprint) to the cell trial ledger.
//!
//! The receipt key and the identity numbers are derived only by `campaign_init` (its one writer): this module hands it the
//! knob map and reads its answer. An unbound run (no campaign cell, a dry run, a mock profile) does none of this.

use crate::explorer_search as es;
use agent_runtime_support::serde_json::{self, json, Map, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const TRIAL_LEDGER: &str = "trial_ledger.jsonl";
const LAUNCHER: &str = ".claude/skills/terraforming_node/scripts/campaign_init.sh";
/// The harness paths whose committed git object ids enter the explorer's receipt key (the launcher and the runtime source).
pub const HARNESS_PATHS: [&str; 2] = [
    ".claude/skills/vllm-recipe-explorer/scripts/recipe.sh",
    ".claude/skills/vllm-recipe-explorer/rust/runtime/src",
];

pub struct Cell {
    pub root: PathBuf,
    pub campaign: String,
    pub cell: String,
    pub dir: PathBuf,
    /// The model name of the cell (its serving config name): the receipt and block-size key.
    pub model: String,
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().into_owned()
}

impl Cell {
    /// The binding of a candidate path `campaigns/<id>/cells/<cell>/lockset.json` (not `_template`).
    pub fn of(root: &Path, candidate: &Path, model: &str) -> Option<Cell> {
        let real = |p: &Path| std::fs::canonicalize(p).ok();
        let (rp, rr) = (real(candidate)?, real(root)?);
        let parts: Vec<String> = rp
            .strip_prefix(&rr)
            .ok()?
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        (parts.len() == 5 && parts[0] == "campaigns" && parts[1] != "_template" && parts[2] == "cells" && parts[4] == "lockset.json")
            .then(|| Cell {
                root: rr.clone(),
                campaign: parts[1].clone(),
                cell: parts[3].clone(),
                dir: rp.parent().map(Path::to_path_buf).unwrap_or_default(),
                model: if model.is_empty() { parts[3].clone() } else { model.to_string() },
            })
    }

    pub fn ledger(&self) -> PathBuf {
        self.dir.join(TRIAL_LEDGER)
    }

    /// The cell trial ledger lines; an unreadable line is an error said aloud (never folded into "no prior").
    pub fn read_ledger(&self) -> Result<Vec<Value>, String> {
        let path = self.ledger();
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        text.lines()
            .enumerate()
            .filter(|(_, l)| !l.trim().is_empty())
            .map(|(i, l)| serde_json::from_str(l).map_err(|e| format!("{}:{} {e}", rel(&self.root, &path), i + 1)))
            .collect()
    }

    pub fn append_ledger(&self, line: &Value) -> Result<(), String> {
        use std::io::Write as _;
        let path = self.ledger();
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut f| writeln!(f, "{}", serde_json::to_string(line).unwrap_or_default()))
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    /// One `campaign_init --campaign-id <id> --identity <cell> …` call: (success, stdout, stderr).
    pub fn identity(&self, op: &[&str]) -> (bool, String, String) {
        let out = Command::new("bash")
            .arg(self.root.join(LAUNCHER))
            .args(["--campaign-id", &self.campaign, "--identity", &self.cell])
            .args(op)
            .current_dir(&self.root)
            .output();
        match out {
            Ok(o) => (
                o.status.success(),
                String::from_utf8_lossy(&o.stdout).trim().to_string(),
                String::from_utf8_lossy(&o.stderr).trim().to_string(),
            ),
            Err(e) => (false, String::new(), format!("{LAUNCHER}: {e}")),
        }
    }

    /// The refuted axes still in force for this model on the identity ledger (`show`).
    pub fn rejected_axes(&self) -> Result<Vec<Value>, String> {
        let (ok, out, err) = self.identity(&["--identity-op", "show"]);
        if !ok {
            return Err(format!("identity show 실패 — {err}"));
        }
        let shown: Value = serde_json::from_str(&out).map_err(|e| format!("identity show 가 JSON 이 아니다: {e}"))?;
        Ok(shown["rejected_axes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["model"].as_str() == Some(&self.model))
            .cloned()
            .collect())
    }

    /// The block size frozen for (model, image_digest) on the campaign block-size ledger (its first line wins).
    pub fn frozen_basis(&self, image_digest: &str) -> Option<es::BlockBasis> {
        let path = self.root.join("campaigns").join(&self.campaign).join("block_sizes.jsonl");
        let text = std::fs::read_to_string(path).ok()?;
        text.lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .find(|b| b["model"].as_str() == Some(&self.model) && b["image_digest"].as_str() == Some(image_digest))
            .and_then(|b| {
                Some(es::BlockBasis {
                    bytes_per_block: b["bytes_per_block"].as_u64().filter(|n| *n > 0)?,
                    provenance: format!("frozen:campaign block_sizes ({})", b["provenance"].as_str()?),
                })
            })
    }

    /// The receipt gate before a load: the lockset knob map (clamp in bytes) with the block size the run uses. `Ok(key)` =
    /// recorded; `Err(reason)` = refused (the same input already FAILed) or the gate could not be asked — both stop before
    /// the load.
    pub fn receipt(
        &self,
        knobs: &Map<String, Value>,
        basis: Option<&es::BlockBasis>,
        image_digest: Option<&str>,
        run_dir: &Path,
        trial: i64,
        utc: &str,
    ) -> Result<String, String> {
        let mut inputs = json!({
            "model": self.model,
            "knobs": knobs,
            "served_files": {"env": rel(&self.root, &self.dir.join("config.yaml")), "yaml": rel(&self.root, &self.dir.join("lockset.json")),
                "runtime_patch": null},
            "image_digest": image_digest,
            "harness_paths": HARNESS_PATHS,
            "declared_inputs": {},
            "inputs_source": format!("vllm-recipe-explorer simulate trial{trial:02}"),
        });
        if let Some(b) = basis {
            inputs["bytes_per_block"] = json!(b.bytes_per_block);
            inputs["bytes_per_block_source"] = json!(b.provenance);
        }
        let path = run_dir.join(format!("trial{trial:02}_receipt_inputs.json"));
        std::fs::write(&path, serde_json::to_string_pretty(&inputs).unwrap_or_default())
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let inputs_rel = rel(&self.root, &path);
        let (ok, out, err) = self.identity(&["--identity-op", "receipt", "--receipt-inputs", &inputs_rel, "--utc", utc]);
        if !ok {
            return Err(if err.is_empty() { out } else { err });
        }
        let answer: Value = serde_json::from_str(out.lines().last().unwrap_or_default())
            .map_err(|e| format!("receipt 답이 JSON 이 아니다({e}): {out}"))?;
        answer["receipt_key"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| format!("receipt 답에 receipt_key 가 없다: {out}"))
    }

    /// The trial's result on its receipt (class `none` = PASS, any other class = FAIL with that class).
    pub fn result(&self, key: &str, class: &str, source: &str, utc: &str) -> (bool, String) {
        let mut op = vec!["--identity-op", "result", "--receipt-key", key, "--source", source, "--utc", utc];
        if class == "none" {
            op.extend(["--result", "PASS"]);
        } else {
            op.extend(["--result", "FAIL", "--failure-class", class]);
        }
        let (ok, out, err) = self.identity(&op);
        (ok, if ok { out } else { err })
    }

    /// An in-run refutation of a progress axis/direction, kept on the identity ledger (a resume releases it there).
    pub fn reject_axis(&self, r: &es::Rejected, utc: &str) -> (bool, String) {
        let (ok, out, err) = self.identity(&[
            "--identity-op",
            "reject-axis",
            "--model",
            &self.model,
            "--axis",
            &r.axis,
            "--direction",
            r.direction,
            "--reason",
            &r.failure_class,
            "--utc",
            utc,
        ]);
        (ok, if ok { out } else { err })
    }
}

/// The local image id of a tag (`docker image inspect`); `None` when absent (the receipt then names a null axis).
pub fn image_digest(tag: &str) -> Option<String> {
    let out = Command::new("docker")
        .args(["image", "inspect", "--format", "{{.Id}}", tag])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
    id.starts_with("sha256:").then_some(id)
}

/// The knob map of a decision: the clamp in the run's blocks; without a block size yet the clamp is left out as `null` blocks
/// (only a first, unclamped trial reaches this, or a hand clamp before any measurement — said by the caller).
pub fn decision_knobs(knobs: &Map<String, Value>, basis: Option<&es::BlockBasis>) -> Map<String, Value> {
    match basis {
        Some(b) => es::with_blocks(knobs, b),
        None => {
            let mut k = knobs.clone();
            k.remove("kv_cache_memory_bytes");
            k.insert("kv_blocks".into(), Value::Null);
            k
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cell_lockset_binds_and_anything_else_does_not() {
        let root = std::env::temp_dir().join(format!("cell-bind-{}", std::process::id()));
        let cell = root.join("campaigns/camp-x/cells/c1");
        std::fs::create_dir_all(&cell).unwrap();
        std::fs::create_dir_all(root.join("campaigns/_template/cells/c1")).unwrap();
        std::fs::write(cell.join("lockset.json"), "{}").unwrap();
        std::fs::write(root.join("campaigns/_template/cells/c1/lockset.json"), "{}").unwrap();
        std::fs::write(root.join("free.json"), "{}").unwrap();
        let c = Cell::of(&root, &cell.join("lockset.json"), "m-cfg").unwrap();
        assert_eq!((c.campaign.as_str(), c.cell.as_str(), c.model.as_str()), ("camp-x", "c1", "m-cfg"));
        assert!(Cell::of(&root, &root.join("campaigns/_template/cells/c1/lockset.json"), "m").is_none());
        assert!(Cell::of(&root, &root.join("free.json"), "m").is_none());
        // The ledger round-trips and the frozen block size is read for its (model, image) only.
        c.append_ledger(&json!({"trial": 1, "decision_fingerprint": "fp1:a"})).unwrap();
        assert_eq!(c.read_ledger().unwrap().len(), 1);
        std::fs::write(
            root.join("campaigns/camp-x/block_sizes.jsonl"),
            "{\"model\":\"other\",\"image_digest\":\"sha256:i\",\"bytes_per_block\":7,\"provenance\":\"measured:o\"}\n{\"model\":\"m-cfg\",\"image_digest\":\"sha256:i\",\"bytes_per_block\":167438,\"provenance\":\"measured:t1\"}\n{\"model\":\"m-cfg\",\"image_digest\":\"sha256:i\",\"bytes_per_block\":9,\"provenance\":\"measured:later\"}\n",
        )
        .unwrap();
        assert_eq!(c.frozen_basis("sha256:i").unwrap().bytes_per_block, 167438, "the first measurement stays frozen");
        assert!(c.frozen_basis("sha256:other").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_decision_without_a_block_size_leaves_the_clamp_out() {
        let mut k = Map::new();
        k.insert("quantization".into(), json!("none"));
        k.insert("kv_cache_memory_bytes".into(), Value::Null);
        let d = decision_knobs(&k, None);
        assert!(d["kv_blocks"].is_null() && d.get("kv_cache_memory_bytes").is_none());
        let b = es::BlockBasis { bytes_per_block: 1000, provenance: "measured:t".into() };
        k.insert("kv_cache_memory_bytes".into(), json!(10_400));
        assert_eq!(decision_knobs(&k, Some(&b))["kv_blocks"], 10);
    }
}
