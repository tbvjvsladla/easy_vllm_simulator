//! The requirement-ceiling ledger (`.claude/policies/requirements_ceiling_ledger.json`) and its per-entry judgment against the target's own
//! upstream declaration.
//!
//! A ceiling is a known incompatibility recorded with its evidence and the vLLM versions it was observed for. It is never applied blindly: at render
//! time each active entry whose `applies_vllm` range holds the target version is compared with every upstream requirement line that names its package:
//!
//! * `withdrawn` — the upstream range and the ceiling have no version in common (an upstream `==` pin included): applying it would make the set
//!   unsatisfiable, so it is not applied and the reason is recorded (no HITL: upstream moved past the incompatibility).
//! * `duplicate` — every version upstream allows is already within the ceiling: upstream carries the same or a stricter bound; recorded, not applied.
//! * `applied` — otherwise: the ceiling is appended to that line.
//! * `not_applicable` — the target version is outside `applies_vllm`, or upstream does not declare the package.
//!
//! A ledger that cannot be read, or an upstream line for a ledger package whose specifier cannot be read, ends the run (fail closed): a ceiling
//! is never judged against a guess.

use crate::pep440_spec::{parse_specifiers, parse_version, VersionSet};
use agent_runtime_support::serde_json::{self, json, Value};
use std::path::{Path, PathBuf};

/// The tracked location of the ledger, relative to the repository root.
pub const LEDGER_RELATIVE: &str =
    role_contract::repo_input::RepoInput::runtime(".claude/policies/requirements_ceiling_ledger.json").rel;
const SCHEMA_VERSION: u64 = 1;
const STATUSES: [&str; 2] = ["active", "retired"];

/// Packages the NGC PyTorch base image provides; a requirement naming one of them is dropped (the base's build is kept, `--no-deps`).
pub const BASE_PROVIDED: [&str; 8] = [
    "torch",
    "torchvision",
    "torchaudio",
    "torchao",
    "setuptools",
    "numpy",
    "pip",
    "wheel",
];

/// One ledger entry.
#[derive(Clone, Debug)]
pub struct Ceiling {
    pub package: String,
    pub ceiling: String,
    pub applies_vllm: String,
    pub evidence: String,
    ceiling_set: VersionSet,
    applies_set: VersionSet,
}

/// The active entries of the ledger.
#[derive(Clone, Debug)]
pub struct Ledger {
    pub path: PathBuf,
    pub entries: Vec<Ceiling>,
}

/// The verdict of one entry against one upstream line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Applied,
    Duplicate,
    Withdrawn,
    NotApplicable,
}

impl Verdict {
    pub fn word(self) -> &'static str {
        match self {
            Verdict::Applied => "applied",
            Verdict::Duplicate => "duplicate",
            Verdict::Withdrawn => "withdrawn",
            Verdict::NotApplicable => "not_applicable",
        }
    }
}

/// One judgment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Judgment {
    pub package: String,
    pub ceiling: String,
    /// The upstream requirement text (marker removed) the entry was judged against; `None` when upstream does not declare the package.
    pub upstream: Option<String>,
    pub verdict: Verdict,
    pub reason: String,
}

impl Judgment {
    pub fn to_json(&self) -> Value {
        json!({
            "package": self.package,
            "ceiling": self.ceiling,
            "upstream": self.upstream,
            "verdict": self.verdict.word(),
            "reason": self.reason,
        })
    }

    /// The one-line text of the header and the report.
    pub fn line(&self) -> String {
        format!(
            "{}{}: {} — {}",
            self.package,
            self.ceiling,
            self.verdict.word(),
            self.reason
        )
    }
}

/// The result of filtering upstream requirement lines through the base-provided drop and the ledger.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filtered {
    /// Sorted, de-duplicated requirement lines.
    pub lines: Vec<String>,
    pub judgments: Vec<Judgment>,
}

fn field<'a>(entry: &'a Value, key: &str, at: usize) -> Result<&'a str, String> {
    entry
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .ok_or_else(|| format!("ceilings[{at}].{key} must be a non-empty string"))
}

impl Ledger {
    /// Reads and validates the ledger; every problem is an error (fail closed).
    pub fn load(path: &Path) -> Result<Ledger, String> {
        let bytes = std::fs::read(path)
            .map_err(|error| format!("ceiling ledger unreadable: {}: {error}", path.display()))?;
        let document: Value = serde_json::from_slice(&bytes)
            .map_err(|error| format!("ceiling ledger is not JSON: {}: {error}", path.display()))?;
        Ledger::from_value(path, &document)
    }

    pub fn from_value(path: &Path, document: &Value) -> Result<Ledger, String> {
        let fail = |why: String| format!("ceiling ledger invalid ({}): {why}", path.display());
        let Some(object) = document.as_object() else {
            return Err(fail("not an object".into()));
        };
        if object.get("schema_version").and_then(Value::as_u64) != Some(SCHEMA_VERSION) {
            return Err(fail(format!("schema_version must be {SCHEMA_VERSION}")));
        }
        for key in object.keys() {
            if !key.starts_with('_') && key != "schema_version" && key != "ceilings" {
                return Err(fail(format!("unknown member {key:?}")));
            }
        }
        let Some(items) = object.get("ceilings").and_then(Value::as_array) else {
            return Err(fail("ceilings must be an array".into()));
        };
        let mut entries = Vec::new();
        for (at, entry) in items.iter().enumerate() {
            let Some(members) = entry.as_object() else {
                return Err(fail(format!("ceilings[{at}] is not an object")));
            };
            for key in members.keys() {
                if !key.starts_with('_')
                    && !["package", "ceiling", "applies_vllm", "evidence", "status"]
                        .contains(&key.as_str())
                {
                    return Err(fail(format!("ceilings[{at}] has unknown member {key:?}")));
                }
            }
            let package = field(entry, "package", at).map_err(&fail)?;
            let ceiling = field(entry, "ceiling", at).map_err(&fail)?;
            let applies = field(entry, "applies_vllm", at).map_err(&fail)?;
            let evidence = field(entry, "evidence", at).map_err(&fail)?;
            let status = field(entry, "status", at).map_err(&fail)?;
            if !STATUSES.contains(&status) {
                return Err(fail(format!(
                    "ceilings[{at}].status {status:?} is not one of {STATUSES:?}"
                )));
            }
            if normalize_name(package) != package {
                return Err(fail(format!(
                    "ceilings[{at}].package {package:?} must be the normalized name {:?}",
                    normalize_name(package)
                )));
            }
            let ceiling_set = parse_specifiers(ceiling)
                .map_err(|error| fail(format!("ceilings[{at}].ceiling: {error}")))?;
            let applies_set = parse_specifiers(applies)
                .map_err(|error| fail(format!("ceilings[{at}].applies_vllm: {error}")))?;
            if status == "retired" {
                continue;
            }
            if entries.iter().any(|held: &Ceiling| held.package == package) {
                return Err(fail(format!(
                    "two active entries for {package:?} — merge them into one bound"
                )));
            }
            entries.push(Ceiling {
                package: package.to_owned(),
                ceiling: ceiling.trim().to_owned(),
                applies_vllm: applies.trim().to_owned(),
                evidence: evidence.to_owned(),
                ceiling_set,
                applies_set,
            });
        }
        Ok(Ledger {
            path: path.to_path_buf(),
            entries,
        })
    }

    /// The ledger next to the repository that holds this executable (its ancestors are searched for the tracked path).
    pub fn locate_from(start: &Path) -> Option<PathBuf> {
        start
            .ancestors()
            .map(|dir| dir.join(LEDGER_RELATIVE))
            .find(|candidate| candidate.is_file())
    }

    /// `--ceiling-ledger` when given, else the tracked ledger found above the running executable.
    pub fn resolve_path(explicit: Option<&Path>) -> Result<PathBuf, String> {
        if let Some(path) = explicit {
            return Ok(path.to_path_buf());
        }
        let exe = std::env::current_exe().map_err(|error| {
            format!("ceiling ledger location: current executable unknown: {error}")
        })?;
        Ledger::locate_from(&exe).ok_or_else(|| {
            format!(
                "ceiling ledger {LEDGER_RELATIVE} not found above {} — pass --ceiling-ledger",
                exe.display()
            )
        })
    }
}

/// PEP 503 normalization: lower case, runs of `-`, `_`, `.` become one `-`.
pub fn normalize_name(name: &str) -> String {
    let mut out = String::new();
    let mut separator = false;
    for ch in name.trim().chars() {
        if matches!(ch, '-' | '_' | '.') {
            separator = true;
            continue;
        }
        if separator && !out.is_empty() {
            out.push('-');
        }
        separator = false;
        out.extend(ch.to_lowercase());
    }
    out
}

/// A requirement line split into its PEP 508 parts (the subset requirement files and METADATA use).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequirementLine {
    /// The name as written.
    pub name: String,
    /// `[extra,...]` as written, or empty.
    pub extras: String,
    /// The specifier text (parentheses removed), or empty.
    pub specifier: String,
    /// The marker after `;`, if any.
    pub marker: Option<String>,
    /// `name @ url`: the direct reference.
    pub url: Option<String>,
}

/// Splits one requirement line; `Err` when it is not a requirement this reader understands.
pub fn split_requirement(line: &str) -> Result<RequirementLine, String> {
    let (base, marker) = match line.split_once(';') {
        Some((base, marker)) => (base, Some(marker.trim().to_owned())),
        None => (line, None),
    };
    let base = base.trim();
    let name_end = base
        .char_indices()
        .find(|(_, ch)| !(ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-')))
        .map_or(base.len(), |(at, _)| at);
    let name = &base[..name_end];
    if name.is_empty() || !name.starts_with(|ch: char| ch.is_ascii_alphanumeric()) {
        return Err(format!("requirement {line:?}: no distribution name"));
    }
    let mut rest = base[name_end..].trim_start();
    let mut extras = String::new();
    if rest.starts_with('[') {
        let Some(close) = rest.find(']') else {
            return Err(format!("requirement {line:?}: unclosed extras"));
        };
        extras = rest[..=close].to_owned();
        rest = rest[close + 1..].trim_start();
    }
    if let Some(url) = rest.strip_prefix('@') {
        return Ok(RequirementLine {
            name: name.to_owned(),
            extras,
            specifier: String::new(),
            marker,
            url: Some(url.trim().to_owned()),
        });
    }
    let specifier = match rest.strip_prefix('(') {
        Some(inner) => inner
            .strip_suffix(')')
            .ok_or_else(|| format!("requirement {line:?}: unclosed parenthesis"))?
            .trim()
            .to_owned(),
        None => rest.trim().to_owned(),
    };
    Ok(RequirementLine {
        name: name.to_owned(),
        extras,
        specifier,
        marker,
        url: None,
    })
}

/// Filters upstream requirement lines for the image: an `extra` marker drops the line, any other marker is removed (the base image fixes the
/// platform), base-provided packages are dropped, and each active ledger entry is judged. `vllm_version` is the target (METADATA `Version` or tag).
pub fn filter(
    requirements: &[String],
    vllm_version: &str,
    ledger: &Ledger,
) -> Result<Filtered, String> {
    let target = parse_version(vllm_version)
        .ok_or_else(|| format!("vLLM version {vllm_version:?} is not a PEP 440 version"))?;
    let mut kept: Vec<(String, RequirementLine)> = Vec::new();
    for line in requirements {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parsed = split_requirement(trimmed)?;
        if parsed
            .marker
            .as_deref()
            .is_some_and(|marker| marker.contains("extra"))
        {
            continue;
        }
        let normalized = normalize_name(&parsed.name);
        if BASE_PROVIDED.contains(&normalized.as_str()) {
            continue;
        }
        let base = trimmed
            .split_once(';')
            .map_or(trimmed, |(base, _)| base)
            .trim()
            .to_owned();
        kept.push((base, parsed));
    }
    let mut judgments = Vec::new();
    let mut applied: Vec<(usize, String)> = Vec::new();
    for entry in &ledger.entries {
        if !entry.applies_set.contains(&target) {
            judgments.push(Judgment {
                package: entry.package.clone(),
                ceiling: entry.ceiling.clone(),
                upstream: None,
                verdict: Verdict::NotApplicable,
                reason: format!(
                    "target vLLM {vllm_version} is outside applies_vllm {}",
                    entry.applies_vllm
                ),
            });
            continue;
        }
        let mut declared = false;
        for (at, (base, parsed)) in kept.iter().enumerate() {
            if normalize_name(&parsed.name) != entry.package {
                continue;
            }
            declared = true;
            if parsed.url.is_some() {
                return Err(format!(
                    "upstream declares {} as a direct reference ({base:?}); the ceiling {} cannot be judged — HITL",
                    entry.package, entry.ceiling
                ));
            }
            let upstream = parse_specifiers(&parsed.specifier).map_err(|error| {
                format!(
                    "upstream requirement {base:?} is unreadable for the ceiling {}{}: {error} — HITL",
                    entry.package, entry.ceiling
                )
            })?;
            let shown = if parsed.specifier.is_empty() {
                "(no bound)".to_owned()
            } else {
                parsed.specifier.clone()
            };
            let (verdict, reason) = if upstream.intersect(&entry.ceiling_set).is_empty() {
                (
                    Verdict::Withdrawn,
                    format!(
                        "upstream {shown} ∩ {} = ∅ — upstream moved past the recorded incompatibility; not applied",
                        entry.ceiling
                    ),
                )
            } else if upstream.is_subset_of(&entry.ceiling_set) {
                (
                    Verdict::Duplicate,
                    format!(
                        "upstream {shown} already lies within {}; not applied",
                        entry.ceiling
                    ),
                )
            } else {
                applied.push((at, entry.ceiling.clone()));
                (
                    Verdict::Applied,
                    format!(
                        "upstream {shown} admits versions outside {}; appended",
                        entry.ceiling
                    ),
                )
            };
            judgments.push(Judgment {
                package: entry.package.clone(),
                ceiling: entry.ceiling.clone(),
                upstream: Some(base.clone()),
                verdict,
                reason,
            });
        }
        if !declared {
            judgments.push(Judgment {
                package: entry.package.clone(),
                ceiling: entry.ceiling.clone(),
                upstream: None,
                verdict: Verdict::NotApplicable,
                reason: "upstream does not declare the package".to_owned(),
            });
        }
    }
    let mut lines: Vec<String> = kept
        .iter()
        .enumerate()
        .map(|(at, (base, parsed))| {
            let ceilings: Vec<&str> = applied
                .iter()
                .filter(|(index, _)| *index == at)
                .map(|(_, ceiling)| ceiling.as_str())
                .collect();
            if ceilings.is_empty() {
                return base.clone();
            }
            let mut specifiers: Vec<&str> = Vec::new();
            if !parsed.specifier.is_empty() {
                specifiers.push(&parsed.specifier);
            }
            specifiers.extend(ceilings);
            format!("{}{}{}", parsed.name, parsed.extras, specifiers.join(","))
        })
        .collect();
    lines.sort_unstable();
    lines.dedup();
    Ok(Filtered { lines, judgments })
}

/// The `requirements` record merged into `resolved.json`.
pub fn resolved_record(
    source: &str,
    track: &str,
    vllm_version: &str,
    filtered: &Filtered,
    declared: &[String],
) -> Value {
    let ray = declared.iter().find_map(|line| {
        let parsed = split_requirement(line.trim()).ok()?;
        (normalize_name(&parsed.name) == "ray"
            && !parsed
                .marker
                .as_deref()
                .is_some_and(|m| m.contains("extra")))
        .then(|| {
            line.split_once(';')
                .map_or(line.as_str(), |(b, _)| b)
                .trim()
                .to_owned()
        })
    });
    json!({
        "source": source,
        "track": track,
        "vllm_version": vllm_version,
        "ceiling_ledger": LEDGER_RELATIVE,
        "ceilings": filtered.judgments.iter().map(Judgment::to_json).collect::<Vec<_>>(),
        "declared_ray": ray,
        "package_count": filtered.lines.len(),
    })
}

/// Merges `record` under `requirements` into the JSON object at `path` (created when absent), atomically.
pub fn write_resolved(path: &Path, record: Value) -> Result<(), String> {
    let mut document = match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes)
            .map_err(|error| format!("resolved {} is not JSON: {error}", path.display()))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(error) => return Err(format!("resolved {} unreadable: {error}", path.display())),
    };
    let Some(object) = document.as_object_mut() else {
        return Err(format!("resolved {} is not a JSON object", path.display()));
    };
    object.insert("requirements".to_owned(), record);
    let text = serde_json::to_string_pretty(&document)
        .map_err(|error| format!("resolved encode: {error}"))?;
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, format!("{text}\n"))
        .and_then(|()| std::fs::rename(&temporary, path))
        .map_err(|error| format!("resolved {} write: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ledger(entries: Value) -> Ledger {
        Ledger::from_value(
            Path::new("fixture.json"),
            &json!({"schema_version": 1, "ceilings": entries}),
        )
        .unwrap()
    }

    fn seeded() -> Ledger {
        ledger(json!([
            {"package": "fastapi", "ceiling": "<0.137.0", "applies_vllm": ">=0", "evidence": "e", "status": "active"},
            {"package": "transformers", "ceiling": "<5.15.0", "applies_vllm": ">=0.27.0", "evidence": "e", "status": "active"},
        ]))
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    fn verdicts(filtered: &Filtered) -> Vec<(String, &'static str)> {
        filtered
            .judgments
            .iter()
            .map(|j| (j.package.clone(), j.verdict.word()))
            .collect()
    }

    #[test]
    fn vllm_0_34_0_declarations_give_fastapi_duplicate_and_transformers_withdrawn() {
        let upstream = strings(&[
            "transformers >= 5.16.1, < 5.23.0",
            "fastapi[standard] >= 0.133.0, < 0.137.0",
            "torch==2.14.0",
            "requests >= 2.33.0",
        ]);
        let filtered = filter(&upstream, "0.34.0", &seeded()).unwrap();
        assert_eq!(
            verdicts(&filtered),
            [
                ("fastapi".to_owned(), "duplicate"),
                ("transformers".to_owned(), "withdrawn")
            ]
        );
        assert_eq!(
            filtered.lines,
            [
                "fastapi[standard] >= 0.133.0, < 0.137.0",
                "requests >= 2.33.0",
                "transformers >= 5.16.1, < 5.23.0"
            ],
            "neither ceiling is written into the lines"
        );
    }

    #[test]
    fn a_ceiling_tighter_than_upstream_is_applied_to_that_line() {
        let upstream = strings(&[
            "transformers>=5.10.4",
            "fastapi",
            "fastapi[standard]>=0.133.0",
        ]);
        let filtered = filter(&upstream, "0.27.0", &seeded()).unwrap();
        assert_eq!(
            filtered.lines,
            [
                "fastapi<0.137.0",
                "fastapi[standard]>=0.133.0,<0.137.0",
                "transformers>=5.10.4,<5.15.0"
            ]
        );
        assert!(filtered
            .judgments
            .iter()
            .all(|j| j.verdict == Verdict::Applied));
    }

    #[test]
    fn an_equality_pin_outside_the_ceiling_withdraws_it() {
        let filtered = filter(&strings(&["transformers==5.16.1"]), "0.34.0", &seeded()).unwrap();
        let transformers = filtered
            .judgments
            .iter()
            .find(|j| j.package == "transformers")
            .unwrap();
        assert_eq!(transformers.verdict, Verdict::Withdrawn);
        assert_eq!(filtered.lines, ["transformers==5.16.1"]);
        let fastapi = filtered
            .judgments
            .iter()
            .find(|j| j.package == "fastapi")
            .unwrap();
        assert_eq!(fastapi.verdict, Verdict::NotApplicable);
    }

    #[test]
    fn out_of_range_targets_and_retired_entries_are_not_applied() {
        let filtered = filter(&strings(&["transformers>=5.0"]), "0.26.0", &seeded()).unwrap();
        let transformers = filtered
            .judgments
            .iter()
            .find(|j| j.package == "transformers")
            .unwrap();
        assert_eq!(transformers.verdict, Verdict::NotApplicable);
        assert_eq!(filtered.lines, ["transformers>=5.0"]);
        let retired = ledger(json!([
            {"package": "fastapi", "ceiling": "<1", "applies_vllm": ">=0", "evidence": "e", "status": "retired"}
        ]));
        let filtered = filter(&strings(&["fastapi>=0.1"]), "0.34.0", &retired).unwrap();
        assert!(filtered.judgments.is_empty());
    }

    #[test]
    fn markers_names_and_base_packages_follow_the_image_rules() {
        let filtered = filter(
            &strings(&[
                "numpy>=1.2; python_version<'3.9'",
                "uvloop>=0.1 ; sys_platform=='linux'",
                "Pillow; extra == 'x'",
                "Torch_Audio==2",
                "torchaudio==2",
                "  requests[socks] >= 2 ; python_version >= '3'",
            ]),
            "0.34.0",
            &seeded(),
        )
        .unwrap();
        assert_eq!(
            filtered.lines,
            ["Torch_Audio==2", "requests[socks] >= 2", "uvloop>=0.1"]
        );
    }

    #[test]
    fn unreadable_upstream_or_ledger_fails_closed() {
        let error = filter(&strings(&["transformers===5.16.1"]), "0.34.0", &seeded()).unwrap_err();
        assert!(
            error.contains("unreadable") && error.contains("HITL"),
            "{error}"
        );
        assert!(filter(
            &strings(&["fastapi @ https://x/y.whl"]),
            "0.34.0",
            &seeded()
        )
        .is_err());
        assert!(filter(&strings(&["a"]), "not a version", &seeded()).is_err());
        let unknown_status = "maybe";
        for bad in [
            json!({"schema_version": 2, "ceilings": []}),
            json!({"schema_version": 1}),
            json!({"schema_version": 1, "ceilings": [{"package": "Fast_API", "ceiling": "<1", "applies_vllm": ">=0", "evidence": "e", "status": "active"}]}),
            json!({"schema_version": 1, "ceilings": [{"package": "x", "ceiling": "1", "applies_vllm": ">=0", "evidence": "e", "status": "active"}]}),
            json!({"schema_version": 1, "ceilings": [{"package": "x", "ceiling": "<1", "applies_vllm": ">=0", "evidence": "", "status": "active"}]}),
            json!({"schema_version": 1, "ceilings": [{"package": "x", "ceiling": "<1", "applies_vllm": ">=0", "evidence": "e", "status": unknown_status}]}),
            json!({"schema_version": 1, "ceilings": [], "extra": 1}),
        ] {
            assert!(Ledger::from_value(Path::new("x"), &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_tracked_ledger_reads_and_holds_the_two_seeded_ceilings() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let path = Ledger::locate_from(root).expect("the tracked ledger above the crate");
        let ledger = Ledger::load(&path).unwrap();
        let packages: Vec<&str> = ledger.entries.iter().map(|e| e.package.as_str()).collect();
        assert_eq!(packages, ["fastapi", "transformers"]);
    }

    #[test]
    fn names_normalize_as_pep_503() {
        assert_eq!(normalize_name("Fast_API"), "fast-api");
        assert_eq!(normalize_name("a.-_b"), "a-b");
        let parsed = split_requirement("fastapi[standard] (>=0.1) ; python_version > '3'").unwrap();
        assert_eq!(
            (
                parsed.name.as_str(),
                parsed.extras.as_str(),
                parsed.specifier.as_str()
            ),
            ("fastapi", "[standard]", ">=0.1")
        );
    }
}
