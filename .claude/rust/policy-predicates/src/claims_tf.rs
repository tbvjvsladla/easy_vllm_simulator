//! Clauses ported against the terraforming_node owners (see claims.rs for the mapping): scan_node / manifest_contract
//! (`role_contract`), campaign_init / campaign_template_validator (`sweep_stop::campaign_write` / `campaign_validator`, the
//! Rust owner behind `campaign_init.sh`), recipe.py (`recipe_runtime::recipe_cmd`), crosscheck_model_card
//! (`recipe_runtime::model_card`), render_dockerfile (its command line `render_dockerfile.sh`).
//!
//! The originals executed these owners in-process with controlled inputs; here the Rust owners are called the same way (their
//! library functions, or the native command line when the original called `main(argv)`). Where the original read an owner's
//! `.py` SOURCE text as evidence, the clause now reads the Rust source that carries the same property (the `.py` is no longer
//! the implementation), with the same fail-closed, non-vacuous shape.
use crate::support::*;
use agent_runtime_support::json::wire::Record;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The body (from the opening `{` to its matching `}`) of the first `fn <name>(` in a Rust source: strings, raw strings, char
/// literals and comments are skipped, so braces inside `format!` texts never count. Absent = AssertionError (as
/// `_extract_python_function`).
pub fn rust_fn_body(src: &str, name: &str) -> R<String> {
    let head = re(&format!(
        r"(?m)^[ \t]*(?:pub(?:\([a-z]+\))?[ \t]+)?fn[ \t]+{}\b",
        regex_escape(name)
    ));
    let start = head
        .find(src)
        .ok()
        .flatten()
        .map(|m| m.start())
        .ok_or_else(|| {
            Fail::new(
                "AssertionError",
                format!("function {} not found", repr(name)),
            )
        })?;
    let b = src.as_bytes();
    let mut i = start;
    let mut paren = 0i32;
    let mut depth = 0i32;
    let mut open: Option<usize> = None;
    while i < b.len() {
        let c = b[i];
        // comments
        if c == b'/' && i + 1 < b.len() && b[i + 1] == b'/' {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if c == b'/' && i + 1 < b.len() && b[i + 1] == b'*' {
            i += 2;
            while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            i += 2;
            continue;
        }
        // raw strings r"..." / r#"..."#
        if c == b'r'
            && i + 1 < b.len()
            && (b[i + 1] == b'"' || b[i + 1] == b'#')
            && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_'))
        {
            let mut j = i + 1;
            let mut hashes = 0;
            while j < b.len() && b[j] == b'#' {
                hashes += 1;
                j += 1;
            }
            if j < b.len() && b[j] == b'"' {
                let close: Vec<u8> = std::iter::once(b'"')
                    .chain(std::iter::repeat_n(b'#', hashes))
                    .collect();
                j += 1;
                while j < b.len() && !b[j..].starts_with(&close) {
                    j += 1;
                }
                i = j + close.len();
                continue;
            }
        }
        if c == b'"' {
            i += 1;
            while i < b.len() && b[i] != b'"' {
                if b[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            i += 1;
            continue;
        }
        if c == b'\'' {
            // char literal: '{', '\'', '\\', '\u{..}' -- a lifetime ('a) has no closing quote right after.
            if i + 2 < b.len() && b[i + 1] != b'\\' && b[i + 2] == b'\'' {
                i += 3;
                continue;
            }
            if i + 1 < b.len() && b[i + 1] == b'\\' {
                let mut j = i + 2;
                while j < b.len() && b[j] != b'\'' {
                    j += 1;
                }
                i = j + 1;
                continue;
            }
        }
        match c {
            b'(' => paren += 1,
            b')' => paren -= 1,
            b'{' if open.is_none() && paren == 0 => {
                open = Some(i);
                depth = 1;
            }
            b'{' if open.is_some() => depth += 1,
            b'}' if open.is_some() => {
                depth -= 1;
                if depth == 0 {
                    return Ok(src[start..=i].to_string());
                }
            }
            _ => {}
        }
        i += 1;
    }
    Err(Fail::new(
        "AssertionError",
        format!("unterminated function {}", repr(name)),
    ))
}

/// `manifest_contract.main(argv)` = the Flag-gate command line (`manifest_contract.sh`, Rust `manifest_contract`).
fn manifest_contract_cli(args: &[&str]) -> R<Proc> {
    let l = repo_root()
        .join(".claude/skills/terraforming_node/scripts/manifest_contract.sh")
        .to_string_lossy()
        .into_owned();
    let mut argv = vec!["bash", l.as_str()];
    argv.extend_from_slice(args);
    run(&argv, None, &[], None, Some(120))
}

fn ps(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// run_bench.sh's Flag gate (R48, now direct): `MC` names the launcher, the availability check precedes the gate call, an
/// invalid Flag stops with exit 4 right at the gate, before the workload env is loaded.
const FLAG_GATE_MC: &str =
    "MC=\"$REPO/.claude/skills/terraforming_node/scripts/manifest_contract.sh\"";
const FLAG_GATE_LAUNCHER_COMMAND: &str =
    "bash \"$MC\" --topology \"$TOPO\" --repo \"$REPO\" --require-flag";
const FLAG_GATE_AVAILABILITY_COMMAND: &str = "MANIFEST_CONTRACT_VALIDATE_ONLY=1 bash \"$MC\"";

fn require_flag_gate_caller(src: &str, what: &str) -> R {
    req(
        src.contains(FLAG_GATE_MC),
        "run_bench.sh must bind MC to the manifest_contract launcher (the native Flag gate)",
    )?;
    req(
        src.contains(FLAG_GATE_LAUNCHER_COMMAND),
        format!("run_bench.sh must invoke the Flag gate through the launcher with exactly {what}"),
    )?;
    let gate = index(src, FLAG_GATE_LAUNCHER_COMMAND)?;
    req(
        index(src, FLAG_GATE_MC)? < gate,
        "MC must be bound before the Flag gate call",
    )?;
    req(
        src.contains(FLAG_GATE_AVAILABILITY_COMMAND)
            && index(src, FLAG_GATE_AVAILABILITY_COMMAND)? < gate,
        "the launcher availability check must precede the Flag gate call",
    )?;
    let end = (gate + 400).min(src.len());
    let window = src.get(gate..end).unwrap_or(&src[gate..]);
    req(
        window.contains("exit 4"),
        "an invalid Flag must stop the script with exit 4 right at the gate",
    )?;
    req(
        gate < index(src, "EF=\"$REPO/output/$TOPO/envs/.env.$CONFIG\"")?,
        "the Flag gate must run before the workload env is loaded",
    )
}

/// `recipe.main()` with `recipe.REPO_ROOT` pointed at a hermetic Flag-absent root: the Rust `recipe_main` derives the root
/// from the skill directory (git toplevel, else three levels up), so the skill directory is placed three levels below `tmp`.
fn recipe_dispatch(tmp: &Path, argv: &[String]) -> R<i32> {
    let skill = tmp.join(".claude/skills/vllm-recipe-explorer");
    mkdirs(&skill)?;
    let args: Vec<_> = argv.iter().map(std::ffi::OsString::from).collect();
    Ok(recipe_runtime::recipe_cmd::recipe_main(&args, None, &skill).status)
}

fn stop_text(s: sweep_stop::campaign_write::Stop) -> Fail {
    match s {
        sweep_stop::campaign_write::Stop::Refuse(t) => Fail::new("PurgeGateRefusal", t),
        sweep_stop::campaign_write::Stop::Fallback => {
            Fail::new("NotImplementedError", "campaign_init: shape not modelled")
        }
    }
}

/// A hermetic checkout for the campaign owner: `campaigns/` (skeleton copied from the real tree so the built-in validator has
/// its template) plus the two files the evidence pointers below name.
fn campaign_fixture_root(tmp: &Path) -> R<PathBuf> {
    let root = tmp.join("repo");
    let real = repo_root();
    for rel in rglob_files(&real.join("campaigns/_template")) {
        let src = real.join("campaigns/_template").join(&rel);
        let dst = root.join("campaigns/_template").join(&rel);
        if let Some(p) = dst.parent() {
            mkdirs(p)?;
        }
        std::fs::copy(&src, &dst).map_err(|e| Fail::new("OSError", e.to_string()))?;
    }
    write(
        &root.join("campaigns/README.md"),
        &read("campaigns/README.md")?,
    )?;
    write(&root.join("CLAUDE.md"), "fixture\n")?;
    write(&root.join("README.md"), "fixture\n")?;
    Ok(root)
}

/// `_grounding_fixture(ci, camp, status, reason)`.
fn grounding_fixture(camp: &Path, status: &str, reason: Option<&str>) -> R {
    let name = camp
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let reason_field = reason
        .map(|r| format!(", \"reason\": {}", json_str(r)))
        .unwrap_or_default();
    let gap = if status == "resolved" {
        "null".to_string()
    } else {
        format!("{{\"status\": {}, \"asked_utc\": \"t\"}}", json_str(status))
    };
    let doc = format!(
        "{{\"schema_version\": 1, \"campaign_id\": {}, \"asked_utc\": \"2026-09-08T00:00:00Z\", \"request\": {{\"query\": {{\"terms\": [\"m1\"]}}}}, \"export\": {{\"resolution\": {{\"status\": {}, \"librarian\": \"wiki-desk\"{}}}, \"references\": []}}, \"attestation\": {{\"status\": {}, \"grounding_gap\": {}}}}}",
        json_str(&name), json_str(status), reason_field, json_str(status), gap
    );
    write(&camp.join("grounding/20260908T000000Z.json"), &doc)
}

const SCAN_NODE_CLI_RS: &str = ".claude/skills/adversarial-benchmark/rust/src/scan_node_cli.rs";
const SCAN_NODE_PROBE_RS: &str = ".claude/rust/role-contract/src/scan_node_probe.rs";
const ENV_SECRET_RS: &str = ".claude/rust/role-contract/src/env_secret.rs";
const SCAN_NODE_P1_T_SOURCES: [&str; 3] = [
    ".claude/rust/role-contract/src/scan_node.rs",
    ".claude/rust/role-contract/src/scan_node_manifest.rs",
    ".claude/rust/role-contract/src/scan_node_files.rs",
];
const CAMPAIGN_WRITE_RS: &str = ".claude/skills/adversarial-benchmark/rust/src/campaign_write.rs";

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_MODEL_ACQUISITION_TERNARY_GATE_C4() -> R {
    // plan_26112012 #11 (h57 · h58 D3 (가-1)): HF_TOKEN is the key HF_TOKEN of the untracked workspace file envs/.env at a fixed path
    // (ENV_SECRET_KEY_LEDGER) -- no manifest pointer field; the value is never tracked, emitted or printed.
    // ① no pointer field: the template carries none and the P1 parts (the sub-manifest issuance included) never copy one.
    let pointer = role_contract::env_secret::RETIRED_TOKEN_POINTER_FIELD;
    let tmpl = read("manifest.template.yaml")?;
    req(!tmpl.contains(pointer), "manifest.template.yaml must not carry the retired hf_token_env_file pointer -- HF_TOKEN is the key of envs/.env")?;
    let mut p1: Vec<(String, String)> = Vec::new();
    for rel in SCAN_NODE_P1_T_SOURCES {
        p1.push((rel.to_string(), read(rel)?));
    }
    req(p1.iter().all(|(_, t)| !t.contains(pointer)), "the P1 Rust T sources (the sub-manifest issuance included) must not carry the retired hf_token_env_file pointer")?;
    req(
        p1.iter().all(|(_, t)| {
            ["std::fs", "File::open", "read_to_string"]
                .iter()
                .all(|n| !t.contains(n))
        }),
        "the P1 Rust T sources must read files only through the Files boundary",
    )?;

    // ② the secret file and its variants are gitignored.
    let gitignore = read(".gitignore")?;
    let lines = splitlines(&gitignore);
    req(
        lines.contains(&".env") && lines.contains(&"envs/.env") && lines.contains(&"envs/.env.*"),
        "env files (where a real hf token would live) must be gitignored",
    )?;

    // ③ the main's judgement answers a bool over the fixed path and nothing else: in process on fixtures, and by its source
    //    (mutation-sensitive): the function takes the workspace, returns bool, and no line of it prints, formats or logs.
    let tmp = TempDir::new("pp-mat-c4-")?;
    let env = tmp.path().join("envs/.env");
    let fixtures: [(Option<&str>, bool); 6] = [
        (Some("HF_TOKEN=hf_fixture_value\n"), true),
        (Some("  HF_TOKEN='hf_fixture_value'\n"), true),
        (Some("OTHER_KEY=1\n"), false),
        (Some("HF_TOKEN=\n"), false),
        (Some("HF_TOKEN=\"\"\n# HF_TOKEN=hf_fixture_value\n"), false),
        (None, false),
    ];
    for (i, (content, want)) in fixtures.iter().enumerate() {
        match content {
            Some(text) => write(&env, text)?,
            None => {
                let _ = std::fs::remove_file(&env);
            }
        }
        req(role_contract::env_secret::hf_token_present(tmp.path()) == *want, format!("the HF_TOKEN judgement must answer {want} for fixture {i} (value, quoted value, other key, empty, empty+comment, absent)"))?;
    }
    let secret = read(ENV_SECRET_RS)?;
    req(secret.contains("pub fn hf_token_present(workspace: &Path) -> bool {"), "the HF_TOKEN judgement (env_secret::hf_token_present) must take the workspace and answer a bool only")?;
    let judge = rust_fn_body(&secret, "hf_token_present")?;
    for banned in [
        "print", "write", "format!", "log", "stdout", "stderr", "Err(e",
    ] {
        req(!judge.contains(banned), "the HF_TOKEN judgement (env_secret::hf_token_present) must print or return nothing of the file")?;
    }
    // the scan takes that bool, from the launcher's workspace, and reads the retired pointer only to warn
    let cli = read(SCAN_NODE_CLI_RS)?;
    req(
        cli.contains("fn hf_token_present(&self) -> Option<bool> {")
            && cli.contains("workspace_of_owner(owner.as_deref()).map(|root| role_contract::env_secret::hf_token_present(&root))")
            && cli.contains("match local.hf_token_present() {\n                    Some(present) => Some(present),"),
        "the scan must take hf_token_present from the fixed-path judgement of the launcher's workspace, as a bool",
    )?;
    req(
        count(&cli, "env_secret::RETIRED_TOKEN_POINTER_FIELD") == 1 && count(&cli, "retired_pointer") == 2 && cli.contains("if retired_pointer {"),
        "a retired hf_token_env_file left in a manifest may only be read for its one warning line, never for a verdict",
    )?;

    // ④ the sub's answer is an exit code: the probe sends env_secret::remote_presence_test over <work dir>/envs/.env and reads TOK only.
    let peer = rust_fn_body(&read(SCAN_NODE_PROBE_RS)?, "collect_peer_model_env")?;
    req(peer.contains("env_secret::remote_presence_test("), "the remote probe must test HF_TOKEN with env_secret::remote_presence_test (an exit code only)")?;
    req(
        !peer.contains("open(")
            && !peer.contains("read_file")
            && !peer.contains("read_to_string")
            && !peer.contains("cat "),
        "the remote existence probe must never read the token file content",
    )?;
    let test = rust_fn_body(&secret, "remote_presence_test")?;
    req(
        test.contains("LC_ALL=C grep -aEq ") && test.contains("2>/dev/null && echo TOK=1 || echo TOK=0") && !test.contains("cat "),
        "the remote HF_TOKEN test must answer by grep's exit code only (LC_ALL=C grep -aEq, TOK=1/0), never print a line",
    )?;
    let line = role_contract::env_secret::remote_presence_test("/w");
    req(line.starts_with("LC_ALL=C grep -aEq ") && line.ends_with("&& echo TOK=1 || echo TOK=0"), "the remote HF_TOKEN test must answer by grep's exit code only (LC_ALL=C grep -aEq, TOK=1/0), never print a line")?;
    req(
        !p1.iter()
            .find(|(r, _)| r.ends_with("scan_node_files.rs"))
            .map(|(_, t)| t.contains("hf_token"))
            .unwrap_or(true),
        "the P1 file reader must not know the token at all",
    )
}

/// One `evaluate_gate` scenario of TERRAFORM_FLAG_GATE.C1.
struct GateCase<'a> {
    declared: &'a str,
    ic: bool,
    peer_given: bool,
    peer_reachable: Option<bool>,
    bandwidth: Option<f64>,
    branch: &'a str,
    branch_topo: &'a str,
    mani_topo: &'a str,
    peer_ip: Option<&'a str>,
}

fn gate(c: &GateCase) -> R<(String, String, i64)> {
    use role_contract::scan_node::{ObservedGate, ScanTopology};

    let args = ObservedGate {
        declared: ScanTopology::parse(c.declared)
            .ok_or_else(|| Fail::new("ValueError", "invalid scanner topology case"))?,
        ic_present: c.ic,
        peer_given: c.peer_given,
        peer_reachable: c.peer_reachable.unwrap_or_default(),
        bandwidth: c.bandwidth,
        bw_floor: 180.0,
        per_port_gbps: None,
        per_port_floor: None,
        branch: Some(c.branch),
        branch_topo: Some(c.branch_topo),
        mani_topo: Some(c.mani_topo),
        mani_path: Path::new("manifest.yaml"),
        peer_ip: c.peer_ip.map(std::ffi::OsStr::new),
        egress_self: None,
        egress_peer: None,
        model_env_blocker: None,
        manifest_read_error: None,
    };
    sweep_stop::scan_node_cli::observed_gate_status(&args)
        .map_err(|e| Fail::new("RuntimeError", format!("{e:?}")))
}

fn contract(man: &str) -> R<(bool, i32)> {
    let res = crate::claims_owner::evaluate(man, "single")?;
    Ok((res.flag(), res.exit_code()))
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_TERRAFORM_FLAG_GATE_C1() -> R {
    // The emit gate of main() now lives in the Rust command line (scan_node_cli.rs): the Flag-attestation block is emitted
    // only under `--emit-manifest` AND gate.status == "ok" AND a CONFIRMED (single|multi) topology, at exactly one call site.
    let cli = read(SCAN_NODE_CLI_RS)?;
    let cond = "if a.emit_manifest && gate_ok && (a.topology.equals(\"single\") || a.topology.equals(\"multi\")) {";
    let gate_ok = "let mut gate_ok = report_member(gate.value(), \"status\").text_is(\"ok\");";
    let emit =
        "stdout.push(manifest::emit_observed_manifest_text(&manifest_scan, &clock.local_hour()));";
    req(cli.contains(cond) && cli.contains(gate_ok) && cli.contains(emit) && count(&cli, "emit_observed_manifest_text(") == 1
        && index(&cli, gate_ok)? < index(&cli, cond)? && index(&cli, cond)? < index(&cli, emit)?,
        "the Flag-attestation emit call must be gated on gate.status=='ok' AND a CONFIRMED (non-auto) topology -- a regression loosening this condition would let emit_observed_manifest stamp complete:true/branch_verified:true on a blocked or speculative gate")?;

    // Layer A: single-topology matrix
    let single = |declared: &str, branch_topo: &str, mani_topo: &str| {
        gate(&GateCase {
            declared,
            ic: false,
            peer_given: false,
            peer_reachable: None,
            bandwidth: None,
            branch: "single-node",
            branch_topo,
            mani_topo,
            peer_ip: None,
        })
    };
    let (b, s, e) = single("single", "single", "single")?;
    req(
        b == "alpha" && s == "ok" && e == 0,
        "the genuinely-consistent single baseline must pass -- control for the flips below",
    )?;
    let (b, s, _) = single("auto", "single", "single")?;
    req(
        b == "auto" && s == "report-only",
        "an unconfirmed topology declaration must never produce an 'ok' gate",
    )?;
    use role_contract::scan_node::emit_gate;
    req(
        emit_gate(true, Some("auto")) != 0,
        "emit_gate must fail-closed on --emit-manifest while topology is still speculative",
    )?;
    req(
        emit_gate(true, Some("single")) == 0 && emit_gate(true, Some("multi")) == 0,
        "control: emit_gate must NOT block once topology is genuinely confirmed",
    )?;
    let (b, s, e) = single("single", "multi", "multi")?;
    req(
        b == "alpha" && s == "blocked" && e == 2,
        "declared topology disagreeing with the git branch must block, alone",
    )?;
    let (b, s, e) = single("single", "single", "multi")?;
    req(
        b == "alpha" && s == "blocked" && e == 2,
        "an on-disk manifest topology disagreeing with branch/declared must block, alone",
    )?;

    // Layer A: a SUB manifest is readiness only when the sub issued it and the main confirmed it (evs-rust-261122:h1). The real
    // --require-flag command line decides, over manifests written by this predicate (exit 0 = readiness, 4 = no Flag / info-only).
    let tmp = TempDir::new("pp-flag-c1-sub-")?;
    let sub_manifest = |terra: &str| {
        format!("self_role: sub\ntopology: single\ngpus_per_node: 1\nmodel_source: managed\nnas_model_path: /srv/models\nterraforming:\n  complete: true\n  branch_verified: true\n{terra}")
    };
    let rc_of = |terra: &str| -> R<i32> {
        let repo = tmp.path();
        let dir = repo.join("output/single");
        std::fs::create_dir_all(&dir).map_err(|e| Fail::predicate(e.to_string()))?;
        std::fs::write(dir.join("manifest.yaml"), sub_manifest(terra))
            .map_err(|e| Fail::predicate(e.to_string()))?;
        Ok(manifest_contract_cli(&[
            "--topology",
            "single",
            "--repo",
            &ps(repo),
            "--require-flag",
        ])?
        .code)
    };
    let confirmed =
        "  issued_by: sub\n  confirmed_by: main\n  confirmed_at: '2026-11-22T00:00:00Z'\n";
    req(rc_of(confirmed)? == 0, "control: a sub manifest the sub issued and the main confirmed (with its time) must be readiness")?;
    req(
        rc_of("  issued_by: sub\n")? == 4,
        "a sub manifest the main has not confirmed must stay info-only (exit 4)",
    )?;
    req(
        rc_of("  issued_by: main\n  confirmed_by: main\n  confirmed_at: x\n")? == 4,
        "a sub manifest issued by the main must never be readiness (exit 4)",
    )?;
    req(
        rc_of("  issued_by: sub\n  confirmed_by: sub\n  confirmed_at: x\n")? == 4,
        "only the main may confirm a sub manifest (exit 4)",
    )?;
    req(
        rc_of("  issued_by: sub\n  confirmed_by: main\n")? == 4,
        "a confirmation without its time must not be readiness (exit 4)",
    )?;

    // Layer A: multi-topology matrix
    let multi = |ic: bool, reach: bool, bandwidth: Option<f64>, peer_ip: Option<&str>| {
        gate(&GateCase {
            declared: "multi",
            ic,
            peer_given: true,
            peer_reachable: Some(reach),
            bandwidth,
            branch: "multi-node",
            branch_topo: "multi",
            mani_topo: "multi",
            peer_ip,
        })
    };
    let (b, s, e) = multi(true, true, Some(208.2), None)?;
    req(
        b == "multi-ready" && s == "ok" && e == 0,
        "the genuinely-consistent multi baseline must pass -- control for the flips below",
    )?;
    let (b, s, e) = multi(false, true, Some(208.2), None)?;
    req(
        b == "gamma" && s == "blocked" && e == 2,
        "missing interconnect alone must block multi",
    )?;
    let (b, s, e) = multi(true, false, Some(208.2), Some("x"))?;
    req(
        b == "gamma" && s == "blocked" && e == 2,
        "an unreachable declared peer alone must block multi",
    )?;
    let (b, s, e) = multi(true, true, Some(50.0), None)?;
    req(
        b == "gamma" && s == "blocked" && e == 2,
        "below-floor measured bandwidth alone must block multi",
    )?;
    let (b, s, e) = multi(true, true, None, None)?;
    req(b == "multi-ready-candidate" && s == "pending-perf" && s != "ok" && e == 2,
        "an untaken bandwidth measurement must stay pending-perf AND exit non-zero -- exit 0 is read as success by `scan_node.sh || abort` runners")?;

    // Layer B: manifest_contract's read-gate
    use role_contract::manifest_gate::{EXIT_MISSING_FIELD, EXIT_NO_FLAG, EXIT_OK};
    let base = "{\"topology\": \"single\", \"gpus_per_node\": 1, \"model_source\": \"managed\", \"terraforming\": {\"complete\": true, \"branch_verified\": true}}";
    let (f, c) = contract(base)?;
    req(
        f && c == EXIT_OK,
        "the genuinely-complete baseline must pass -- control for the flips below",
    )?;
    let (f, c) = contract("{\"topology\": \"single\", \"gpus_per_node\": 1, \"model_source\": \"managed\", \"terraforming\": {\"complete\": false, \"branch_verified\": true}}")?;
    req(
        !f && c == EXIT_NO_FLAG,
        "predicate requirement failed at original line 1979",
    )?;
    let (f, c) = contract("{\"topology\": \"single\", \"gpus_per_node\": 1, \"model_source\": \"managed\", \"terraforming\": {\"complete\": true, \"branch_verified\": false}}")?;
    req(
        !f && c == EXIT_NO_FLAG,
        "predicate requirement failed at original line 1983",
    )?;
    let (f, c) = contract(
        "{\"topology\": \"single\", \"gpus_per_node\": 1, \"model_source\": \"managed\"}",
    )?;
    req(!f && c == EXIT_NO_FLAG, "a wholly absent terraforming block must fail exactly like an explicit false -- never a silent pass by omission")?;
    let (f, c) = contract("{\"topology\": \"single\", \"gpus_per_node\": null, \"model_source\": \"managed\", \"terraforming\": {\"complete\": true, \"branch_verified\": true}}")?;
    req(
        !f && c == EXIT_MISSING_FIELD,
        "predicate requirement failed at original line 1994",
    )?;
    let (f, c) = contract("{\"topology\": \"single\", \"gpus_per_node\": 1, \"model_source\": \"nas-bogus\", \"terraforming\": {\"complete\": true, \"branch_verified\": true}}")?;
    req(
        !f && c == EXIT_MISSING_FIELD,
        "predicate requirement failed at original line 1998",
    )
}

/// The recipe deliverable dispatch: estimate/generate and simulate each pass the Flag gate after the command line parses.
fn require_recipe_dispatch_source() -> R {
    let src = read(".claude/skills/vllm-recipe-explorer/rust/runtime/src/recipe_cmd.rs")?;
    let main = rust_fn_body(&src, "recipe_main")?;
    // estimate/generate fall through recipe_main into estimate_or_generate, which carries their single gate call;
    // simulate gates inside recipe_main (pass-3 refactor split the bodies — the gated set is unchanged).
    let eg = rust_fn_body(&src, "estimate_or_generate")?;
    req(main.contains("Some(\"estimate\") | Some(\"generate\") => {}") && main.contains("Some(\"simulate\") => {")
        && count(&main, "require_terraform_flag(&root)") == 1 && count(&eg, "require_terraform_flag(&root)") == 1
        && src.contains("fn require_terraform_flag("),
        "the live dispatch source must gate exactly {estimate, generate, simulate} -- not a wider or narrower set -- through the real _require_terraform_flag call")
}

const FAKE_DOCKER: &str = r#"#!/bin/bash
# hermetic fake docker: `ps`/`logs` answer, `exec <ctr> bash -lc <payload>` runs the REAL inner payload with a route nonce,
# `exec <ctr> cat <path>` reads the fake container's /tmp (an owned directory of the hermetic root).
ctmp() { printf '%s/%s' "$FAKE_CONTAINER_TMP" "${1#/tmp/}"; }
case "${1-}" in
  ps) echo fixture-container-id ;;
  logs) : ;;
  exec)
    if [ "${3-}" = bash ] && [ "${4-}" = -lc ]; then
      nonce="$(od -An -N32 -tx1 /dev/urandom | tr -d ' \n')"
      printf 'ROUTE\t%s\t%s\t%s %s\n' "$nonce" "$2" "$3" "$4" >> "$VLLM_DOCKER_ROUTE_CAPTURE"
      case "$5" in
        "tail -5 /tmp/"*)
          name="$(printf '%s' "$5" | awk '{print $3}')"; t="$(ctmp "$name")"
          if [ -f "$t" ]; then tail -5 "$t"; fi ;;
        *) VLLM_FAKE_DOCKER_ROUTE="$nonce" /bin/bash -c "$5" || exit 1 ;;
      esac
    elif [ "${3-}" = cat ]; then
      cat "$(ctmp "$4")"
    else
      echo "unexpected docker argv: $*" >&2; exit 1
    fi ;;
  *) echo "unexpected docker argv: $*" >&2; exit 1 ;;
esac
"#;

const FAKE_VLLM: &str = r#"#!/bin/bash
# hermetic fake vllm: records the argv exactly as received (one ARG line per argument) and the docker route it ran under,
# then writes the result file into the fake container's /tmp.
{ printf 'CALL\t%s\n' "${VLLM_FAKE_DOCKER_ROUTE-}"; for a in "$@"; do printf 'ARG\t%s\n' "$a"; done; printf 'END\n'; } >> "$VLLM_ARGV_CAPTURE"
dir=""; file=""; prev=""; seen_dir=0; seen_file=0
for a in "$@"; do
  case "$prev" in --result-dir) dir="$a"; seen_dir=1 ;; --result-filename) file="$a"; seen_file=1 ;; esac
  prev="$a"
done
[ "$seen_dir" = 1 ] && [ "$seen_file" = 1 ] || { echo "fake vllm: --result-dir/--result-filename missing" >&2; exit 1; }
case "$dir" in /tmp|/tmp/*) ;; *) echo "fake vllm: result dir outside /tmp: $dir" >&2; exit 1 ;; esac
rel="${dir#/tmp}"; rel="${rel#/}"
out="$FAKE_CONTAINER_TMP${rel:+/$rel}/$file"
mkdir -p "$(dirname "$out")"
printf '{}' > "$out"
"#;

/// The fake vllm capture: `(docker_route, argv)` per invocation.
fn parse_vllm_capture(text: &str) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    let mut cur: Option<(String, Vec<String>)> = None;
    for line in text.split('\n') {
        if let Some(r) = line.strip_prefix("CALL\t") {
            cur = Some((r.to_string(), Vec::new()));
        } else if let Some(a) = line.strip_prefix("ARG\t") {
            if let Some(c) = cur.as_mut() {
                c.1.push(a.to_string());
            }
        } else if line == "END" {
            if let Some(c) = cur.take() {
                out.push(c);
            }
        }
    }
    out
}

fn run_bench_scenario() -> R {
    let real = repo_root();
    let tmp = TempDir::new("pp-flag-c2-bench-")?;
    let root = tmp.path();
    let script_dir = root.join(".claude/skills/adversarial-benchmark/scripts");
    mkdirs(&script_dir)?;
    for name in ["run_bench.sh", "bench_shell.sh"] {
        std::fs::copy(
            real.join(".claude/skills/adversarial-benchmark/scripts")
                .join(name),
            script_dir.join(name),
        )
        .map_err(|e| Fail::new("OSError", e.to_string()))?;
    }
    let bench_shell_bin =
        real.join(".claude/skills/adversarial-benchmark/rust/target/release/bench_shell");
    use std::os::unix::fs::PermissionsExt;
    let exec_ok = std::fs::metadata(&bench_shell_bin)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false);
    req(
        exec_ok,
        format!(
            "the real run_bench.sh needs the node-local native bench_shell product: {}",
            bench_shell_bin.display()
        ),
    )?;
    write(&root.join("output/single/envs/.env.fixture"), "SERVING_PORT=18000\nSERVING_MODEL_NAME=fixture-model\nCONTAINER_NAME=fixture-container\nCONFIG_FILE=fixture\n")?;
    write(
        &root.join("output/single/configs/fixture.yaml"),
        "model: /fixture/model\n",
    )?;
    write(
        &root.join("output/single/manifest.yaml"),
        // Initialized: both build fields (a missing one is refused before the gate, plan_26120817 D10).
        "topology: single\nbuild_method: docker\ndocker_capable: true\n",
    )?;
    // The Flag gate ANSWER is faked (as the original's fake python3 did): the launcher stand-in answers success. The real
    // launcher and the native gate are proven by layer B above / C3 and the owner's shell checks.
    let mc = root.join(".claude/skills/terraforming_node/scripts/manifest_contract.sh");
    write(&mc, "#!/bin/bash\n# hermetic gate fixture launcher: availability check and gate both succeed\nexit 0\n")?;
    let fake_bin = root.join("fake-bin");
    write(
        &fake_bin.join("python3"),
        "#!/bin/sh\ncase \"${1-}\" in\n  -c|-) cat >/dev/null ;;\nesac\nexit 0\n",
    )?;
    write(&fake_bin.join("curl"), "#!/bin/sh\nprintf 200\n")?;
    write(&fake_bin.join("vllm"), FAKE_VLLM)?;
    write(&fake_bin.join("docker"), FAKE_DOCKER)?;
    for f in [
        mc.clone(),
        fake_bin.join("python3"),
        fake_bin.join("curl"),
        fake_bin.join("vllm"),
        fake_bin.join("docker"),
    ] {
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| Fail::new("OSError", e.to_string()))?;
    }
    let capture = root.join("vllm-argv.txt");
    let route_capture = root.join("docker-route.txt");
    let container_tmp = root.join("container-tmp");
    mkdirs(&container_tmp)?;
    let path = format!(
        "{}:{}",
        ps(&fake_bin),
        std::env::var("PATH").unwrap_or_default()
    );
    let (cap, rcap, bsb, ctmp) = (
        ps(&capture),
        ps(&route_capture),
        ps(&bench_shell_bin),
        ps(&container_tmp),
    );
    let script = ps(&script_dir.join("run_bench.sh"));
    let done = run(
        &[
            "bash",
            &script,
            "fixture",
            "--topology",
            "single",
            "--backend",
            "openai-chat",
            "--concurrency",
            "1",
            "--input-len",
            "16",
            "--output-len",
            "8",
            "--num-prompts",
            "1",
            "--warmups",
            "0",
        ],
        Some(root),
        &[
            ("PATH", &path),
            ("VLLM_ARGV_CAPTURE", &cap),
            ("VLLM_DOCKER_ROUTE_CAPTURE", &rcap),
            ("BENCH_SHELL_BIN", &bsb),
            ("FAKE_CONTAINER_TMP", &ctmp),
        ],
        None,
        Some(600),
    )?;
    req(done.code == 0, format!("{}{}", done.stdout, done.stderr))?;
    let captures = parse_vllm_capture(&std::fs::read_to_string(&capture).unwrap_or_default());
    let routes: Vec<Vec<String>> = std::fs::read_to_string(&route_capture)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix("ROUTE\t"))
        .map(|l| l.split('\t').map(str::to_string).collect())
        .collect();
    req(
        routes.len() == 1
            && routes[0].get(1).map(String::as_str) == Some("fixture-container")
            && routes[0].get(2).map(String::as_str) == Some("bash -lc"),
        format!("{routes:?}"),
    )?;
    req(captures.len() == 1 && !routes[0][0].is_empty() && captures[0].0 == routes[0][0], format!("exactly one vllm invocation must execute through docker exec bash -lc; routes={routes:?} captures={captures:?}"))?;
    let argv = &captures[0].1;
    req(
        argv.len() >= 2 && argv[0] == "bench" && argv[1] == "serve",
        format!("{argv:?}"),
    )?;
    let temps: Vec<usize> = argv
        .iter()
        .enumerate()
        .filter(|(_, a)| *a == "--temperature")
        .map(|(i, _)| i)
        .collect();
    req(temps.len() == 1 && argv.get(temps[0] + 1).map(String::as_str) == Some("0"), format!("the actually executed vllm bench serve argv must contain exactly one greedy temperature pin; argv={argv:?}"))?;
    let after = |flag: &str| {
        argv.iter()
            .position(|a| a == flag)
            .and_then(|i| argv.get(i + 1))
            .map(String::as_str)
    };
    req(
        after("--result-dir") == Some("/tmp")
            && after("--result-filename") == Some("ab_bench_fixture.json"),
        format!("run_bench.sh must still name the container /tmp result path; argv={argv:?}"),
    )?;
    req(
        std::fs::read_to_string(container_tmp.join("ab_bench_fixture.json"))
            .ok()
            .as_deref()
            == Some("{}"),
        "the fake container result must be written into the owned container-tmp, not the host /tmp",
    )
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_TERRAFORM_FLAG_GATE_C2() -> R {
    use role_contract::manifest_gate::EXIT_NO_MANIFEST;
    let tmp = TempDir::new("pp-flag-c2-")?;
    let t = tmp.path();
    for (cmd, extra) in [
        ("estimate", vec!["--auto".to_string()]),
        ("generate", vec!["--recipe-id".into(), "r1".into()]),
        (
            "simulate",
            vec!["--candidate".into(), ps(&t.join("nope.json"))],
        ),
    ] {
        let mut argv = vec![
            cmd.to_string(),
            "--config".into(),
            ps(&t.join("config.yaml")),
        ];
        argv.extend(extra);
        let code = recipe_dispatch(t, &argv)?;
        req(
            code == 4,
            format!("recipe.sh {cmd} must die() with exit 4, got {code}"),
        )?;
    }
    require_recipe_dispatch_source()?;

    // adversarial's second layer: the SAME production entrypoint run_bench.sh shells out to, executed here for real.
    let rc =
        manifest_contract_cli(&["--topology", "single", "--repo", &ps(t), "--require-flag"])?.code;
    req(
        rc == EXIT_NO_MANIFEST,
        "manifest_contract.sh --require-flag must be non-zero against a Flag-absent repo",
    )?;
    let run_bench_src = read(".claude/skills/adversarial-benchmark/scripts/run_bench.sh")?;
    require_flag_gate_caller(
        &run_bench_src,
        "the argv executed in-process above (reference), not a lookalike",
    )?;
    req(
        run_bench_src.contains("테라포밍-완수 Flag 미발급 — info-only"),
        "run_bench.sh must fall back to an info-only refusal, never a fabricated deliverable",
    )?;
    run_bench_scenario()?;

    // upstream: same documented backstop entrypoint, executed for real in a fresh hermetic Flag-absent repo.
    let tmp2 = TempDir::new("pp-flag-c2b-")?;
    let rc2 = manifest_contract_cli(&[
        "--topology",
        "single",
        "--repo",
        &ps(tmp2.path()),
        "--require-flag",
    ])?
    .code;
    req(
        rc2 == EXIT_NO_MANIFEST,
        "predicate requirement failed at original line 2157",
    )?;
    let upstream_skill = read(".claude/skills/upstream-version-watch/SKILL.md")?;
    req(upstream_skill.contains("manifest_contract.sh --topology") && upstream_skill.contains("--require-flag") && upstream_skill.contains("결정론 백스톱"), "upstream's SKILL.md must document this exact executed command as its deterministic backstop")?;
    req(upstream_skill.contains("렌더·빌드·bump ✗") && upstream_skill.contains("vLLM GitHub 릴리즈 조회·버전해소 *설명* OK"), "upstream must be documented as blocking render/build/bump specifically, while release lookups and version-resolution explanation stay allowed")?;

    // upstream render deliverable: bake-in Flag gate (the Rust command line behind render_dockerfile.sh).
    let render =
        ps(&repo_root().join(".claude/skills/upstream-version-watch/scripts/render_dockerfile.sh"));
    let tmp3 = TempDir::new("pp-flag-c2c-")?;
    let man = tmp3.path().join("m.yaml");
    let m = ps(&man);
    let absent = run(
        &[
            "bash",
            &render,
            "--canonical-kind",
            "compose",
            "--topology",
            "single",
            "--manifest",
            &m,
        ],
        None,
        &[],
        None,
        Some(120),
    )?;
    req(
        absent.code == 4,
        format!(
            "upstream render Flag-absent must exit 4, got {}",
            absent.code
        ),
    )?;
    write(&man, "topology: single\ncpu_arch: aarch64\ngpus_per_node: 1\nmodel_source: managed\nnas_model_path: /models\nterraforming:\n  complete: true\n  branch_verified: true\n")?;
    // the canonical render takes this bump's resolved.json explicitly (plan_26120817 D5: no default resolution)
    let canonical_resolved = tmp3.path().join("canonical_resolved.json");
    write(&canonical_resolved, "{\"vllm_version\": \"0.26.0\", \"torch\": {\"pin\": \"2.11.0\"}, \"ngc_base\": {\"tag\": \"26.05-py3\", \"cuda_version\": \"13.2.1.009\"}, \"build_track\": {\"decision\": \"source-build\"}, \"source_build\": {\"torch_cuda_arch\": \"12.1a\"}}")?;
    let cr = ps(&canonical_resolved);
    let valid = run(
        &[
            "bash",
            &render,
            "--canonical-kind",
            "compose",
            "--topology",
            "single",
            "--manifest",
            &m,
            "--resolved",
            &cr,
        ],
        None,
        &[],
        None,
        Some(120),
    )?;
    req(
        valid.code == 0,
        format!(
            "upstream render with a Flag-valid manifest must not be refused: rc={} {}",
            valid.code,
            tail_chars(&valid.stderr, 400)
        ),
    )?;
    let render_src =
        read(".claude/skills/upstream-version-watch/rust/runtime/src/render_template.rs")?;
    req(
        render_src.contains("fn require_terraform_flag("),
        "upstream render must define the Flag gate function",
    )?;
    let rr = rust_fn_body(&render_src, "run_render")?;
    let gate_call = "if let Some(status) = require_terraform_flag(manifest_path)? {";
    req(rr.contains("if kind.is_none() && template.is_none() {") && rr.contains(gate_call)
        && index(&rr, "if kind.is_none() && template.is_none() {")? < index(&rr, gate_call)?
        && index(&rr, gate_call)? < index(&rr, "render_shared(")? && index(&rr, gate_call)? < index(&rr, "render(&template")?,
        "the render deliverable paths (canonical-kind/template) must invoke the Flag gate before rendering")?;

    // "no fabricated HW": the deliverable assembly (`build_context`) raises KeyError on a missing manifest HW fact.
    let resolved = tmp3.path().join("resolved.json");
    write(&resolved, "{\"vllm_version\": \"0.25.1\", \"torch\": {\"pin\": \"2.9.0\"}, \"ngc_base\": {\"tag\": \"26.05-py3\", \"cuda_version\": \"13.2\"}, \"build_track\": {\"decision\": \"wheel\"}, \"wheel\": {\"cuda\": \"132\", \"manylinux\": \"2_31\", \"asset_name\": \"vllm-0.25.1+cu132-cp38-abi3-2_31_aarch64.whl\"}}")?;
    let template = tmp3.path().join("probe.template");
    write(&template, "ARCH={{CPU_ARCH}}\n")?;
    let (r, tp) = (ps(&resolved), ps(&template));
    let man2 = tmp3.path().join("nohw.yaml");
    write(&man2, "topology: single\ngpus_per_node: 1\nmodel_source: managed\nterraforming:\n  complete: true\n  branch_verified: true\n")?;
    let nohw = run(
        &[
            "bash",
            &render,
            "--template",
            &tp,
            "--resolved",
            &r,
            "--manifest",
            &ps(&man2),
        ],
        None,
        &[],
        None,
        Some(120),
    )?;
    req(
        nohw.code != 0 && nohw.stderr.contains("KeyError") && nohw.stderr.contains("cpu_arch"),
        format!(
            "build_context must raise, never fabricate a default cpu_arch: rc={} {}",
            nohw.code,
            tail_chars(&nohw.stderr, 400)
        ),
    )?;
    let ok = run(
        &[
            "bash",
            &render,
            "--template",
            &tp,
            "--resolved",
            &r,
            "--manifest",
            &m,
        ],
        None,
        &[],
        None,
        Some(120),
    )?;
    req(
        ok.code == 0 && ok.stdout.contains("ARCH=aarch64"),
        format!(
            "with a real manifest fact present, the real value is used: rc={} {}{}",
            ok.code,
            ok.stdout,
            tail_chars(&ok.stderr, 400)
        ),
    )?;

    // info-only/advisory/HF-lookup capability survives Flag absence entirely.
    let cfg = fixture_json("{\"quantization_config\": {\"quant_method\": \"fp8\"}}")?;
    let cprec = recipe_runtime::model_card::config_precision_value(&cfg)
        .map_err(|e| Fail::new("RuntimeError", format!("{e:?}")))?;
    req(
        cprec.starts_with("fp8"),
        "informational config-precision cross-check needs zero HW/Flag context",
    )?;
    let card = "| DeepSeek-V4-Flash | FP4 + FP8 Mixed (experts FP4) |\n";
    req(
        recipe_runtime::model_card::card_has_precision_evidence(card, "DeepSeek-V4-Flash"),
        "predicate requirement failed at original line 2184",
    )
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_TERRAFORM_FLAG_GATE_C3() -> R {
    use role_contract::manifest_gate::{EXIT_NO_MANIFEST, REDIRECT_TEMPLATE};
    let tmp = TempDir::new("pp-flag-c3-")?;
    let t = tmp.path();
    let code = recipe_dispatch(
        t,
        &[
            "estimate".into(),
            "--config".into(),
            ps(&t.join("config.yaml")),
            "--auto".into(),
        ],
    )?;
    req(
        code == 4,
        "predicate requirement failed at original line 2209",
    )?;
    require_recipe_dispatch_source()?;
    let rc =
        manifest_contract_cli(&["--topology", "single", "--repo", &ps(t), "--require-flag"])?.code;
    req(
        rc == EXIT_NO_MANIFEST,
        "predicate requirement failed at original line 2220",
    )?;
    let out = manifest_contract_cli(&["--topology", "single", "--repo", &ps(t), "--json"])?;
    let emitted = evidence_record(&out.stdout)?;
    let redirect = emitted
        .get("redirect")
        .and_then(wire_text)
        .unwrap_or_default();
    req(matches!(wire_field(&emitted, "flag")?, Record::Bool(false)) && redirect == REDIRECT_TEMPLATE, "the real --json CLI path must emit the exact production REDIRECT_TEMPLATE constant, not a re-typed lookalike string")?;
    let run_bench_src = read(".claude/skills/adversarial-benchmark/scripts/run_bench.sh")?;
    require_flag_gate_caller(&run_bench_src, "the --require-flag argv executed as layer 1b above (reference), not a lookalike/rewritten invocation")?;
    let workflow_md = read(".claude/rules/workflow.md")?;
    let shared = "① HW스캔 + ② 모델 다운로드 전략(관리 NAS 경로? 컨테이너 임시 다운로드(컨테이너 down 시 삭제)? 특정 경로 저장·마운트?)을 먼저 정합시다.";
    req(
        workflow_md.contains(shared),
        "predicate requirement failed at original line 2246",
    )?;
    req(
        REDIRECT_TEMPLATE.contains(shared),
        "predicate requirement failed at original line 2247",
    )?;
    req(redirect.contains(shared), "the fragment proven live in workflow.md must be the SAME text the live CLI run actually emitted above, not merely present in the static constant somewhere else")
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_ROOT_SURFACE_REGISTRY_C2() -> R {
    use sweep_stop::campaign_write::{do_purge, purge_gate_reasons, Ctx, BOOTSTRAP, JOURNEY_NAME};
    req(
        BOOTSTRAP == "_bootstrap",
        format!("예약 인스턴스 id 가 바뀌었다: {BOOTSTRAP}"),
    )?;
    // The lifetime split itself: the skeleton is re-included (tracked), every other campaigns/ entry is ignored (volatile).
    let gi = read(".gitignore")?;
    let gl = splitlines(&gi);
    req(
        gl.contains(&"/campaigns/*")
            && gl.contains(&"!/campaigns/_template/")
            && gl.contains(&"!/campaigns/README.md"),
        "뼈대(_template/ · README.md)만 추적하고 인스턴스는 휘발이어야 한다(.gitignore)",
    )?;
    let tmp = TempDir::new("pp-rsr-c2-")?;
    let root = campaign_fixture_root(tmp.path())?;
    let ctx = Ctx { root: root.clone() };
    let prev = root.join("campaigns/old");
    mkdirs(&prev)?;
    let ptr = prev.join("evidence_pointers.json");
    let reasons = || purge_gate_reasons(&ctx, "old").map_err(stop_text);
    req(
        reasons()?.iter().any(|r| r.contains("--abandon")),
        "이름 없는 잔재(orphan)는 abandoned 축소 게이트로만 정리돼야 한다",
    )?;
    write(
        &prev.join(JOURNEY_NAME),
        "{\"utc\": \"2026-01-01T00:00:00Z\", \"kind\": \"campaign_closed\"}\n",
    )?;
    req(
        !reasons()?.is_empty(),
        "포인터 파일이 없으면 게이트는 닫혀 있어야 한다",
    )?;
    write(&ptr, "{\"pointers\": []}")?;
    req(
        reasons()?.iter().any(|r| r.contains("0건")),
        "빈 목록으로 게이트를 통과시키면 안 된다(공허통과 금지)",
    )?;
    write(
        &ptr,
        "{\"pointers\": [{\"kind\": \"certificate\", \"path\": \"nope/x.yaml\"}]}",
    )?;
    req(
        reasons()?.iter().any(|r| r.contains("실재하지 않는다")),
        "포인터가 가리키는 증거가 없으면 RED",
    )?;
    write(
        &ptr,
        "{\"pointers\": [{\"kind\": \"certificate\", \"path\": \"CLAUDE.md\"}]}",
    )?;
    req(
        !reasons()?.iter().any(|r| r.contains("relay_summary")),
        "원장이 없으면 요약을 요구하지 않는다(잃을 것이 없다 — 교착 금지)",
    )?;
    write(&prev.join("relay/ctx.json"), "{}")?;
    req(
        reasons()?.iter().any(|r| r.contains("relay_summary")),
        "원장이 실재하면 그 서사(요약 testlog)를 요구해야 한다 — 원문은 휘발이다",
    )?;
    write(&ptr, "{\"pointers\": [{\"kind\": \"certificate\", \"path\": \"CLAUDE.md\"}, {\"kind\": \"relay_summary\", \"path\": \"README.md\"}]}")?;
    let open = reasons()?;
    req(
        open.is_empty(),
        format!(
            "전수 실재 + 요약이면 게이트가 열려야 한다: {}",
            repr_list(&open)
        ),
    )?;
    do_purge(&ctx, "old", false).map_err(stop_text)?;
    req(prev.is_dir(), "dry-run 이 지우면 안 된다")?;
    do_purge(&ctx, "old", true).map_err(stop_text)?;
    req(!prev.is_dir(), "apply 는 실제로 지워야 한다")?;
    // PURGE_KEEPS (the original's constant) as behaviour: the purge never removes the tracked skeleton.
    req(
        root.join("campaigns/_template/campaign.yaml").is_file()
            && root.join("campaigns/README.md").is_file(),
        "purge 가 뼈대를 지우면 안 된다: ('_template', 'README.md')",
    )
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_ROOT_SURFACE_REGISTRY_C3() -> R {
    use agent_runtime_support::serde_json::json;
    use role_contract::campaign::{derive_path, Derived, ModuleSite, BOOTSTRAP};
    use sweep_stop::campaign_validator::{
        fill_rows, render_declaration, validate_instance, validate_template,
    };
    use sweep_stop::campaign_write::Ctx;
    let real = repo_root();
    let root_b = ps(&real).into_bytes();
    let file_b =
        ps(&real.join(".claude/skills/terraforming_node/scripts/campaign_init.sh")).into_bytes();
    let site = ModuleSite {
        root: &root_b,
        file: &file_b,
    };
    for (kind, cell, sweep) in [
        ("config", Some("c1"), None),
        ("lockset", Some("c1"), None),
        ("sweep", None, Some("s1")),
        ("relay-root", None, None),
        ("evidence", None, None),
    ] {
        let got = derive_path(
            kind,
            cell,
            sweep,
            None,
            Some(BOOTSTRAP),
            Some(&root_b),
            site,
        )
        .map_err(|e| Fail::new("RuntimeError", format!("{e:?}")))?;
        let derived = match got {
            Derived::Path(p) => String::from_utf8_lossy(&p).into_owned(),
            Derived::Refusal(r) => return Err(Fail::new("PurgeGateRefusal", r.0)),
        };
        req(
            derived.contains("/campaigns/"),
            format!("파생 경로가 campaigns 밖이다({kind}): {derived}"),
        )?;
        req(
            !derived.trim_end_matches('/').ends_with("/tasks"),
            format!("폐지된 루트 원장 자리가 살아 있다({kind}): {derived}"),
        )?;
    }
    let refused = derive_path("config", None, None, None, Some("x"), Some(&root_b), site)
        .map_err(|e| Fail::new("RuntimeError", format!("{e:?}")))?;
    req(
        matches!(refused, Derived::Refusal(_)),
        "셀 없는 셀 입력 파생은 fail-closed 여야 한다",
    )?;

    let ctx = Ctx { root: real.clone() };
    let tv = validate_template(&ctx);
    req(
        tv.is_empty(),
        format!("뼈대가 무너졌다: {}", repr_list(&tv)),
    )?;
    req(
        fill_rows("a: <<FILL>>\nb: 1\n") == vec![1],
        "빈칸 검출기가 발화해야 한다",
    )?;

    let tmp = TempDir::new("pp-rsr-c3-")?;
    let camp = tmp.path().join("camp-x");
    mkdirs(&camp.join("phases/main"))?;
    write(&camp.join("cells/cell-a/config.yaml"), "cell_id: cell-a\n")?;
    let fields = [
        ("id", json!("camp-x")),
        ("plan_ref", json!("docs/plan/p.md")),
        ("declared_utc", json!("2026-09-06T00:00:00Z")),
        (
            "nodes",
            json!([{"node_id": "main", "role": "main", "topology": "single", "hw": "gb10"}]),
        ),
        ("matrix", json!({"versions": ["0.18.0"], "models": ["m"]})),
        ("assignments", json!({"main": [{"cell": "cell-a"}]})),
        (
            "budgets",
            json!({"smoke_budget_overhead_mib": 1, "ready_max_seconds": 1}),
        ),
        (
            "control_variables",
            json!({"model": "m", "vllm_version": "0.18.0", "topology": "single", "target_gpu": "H100"}),
        ),
        (
            "hint_targets",
            json!([{"node_id": "main", "cells": ["cell-a"], "approval": {"approved_by": "fixture transcription", "approved_utc": "2026-09-06T00:00:00Z", "source": "declaration-popup"}}]),
        ),
    ];
    let fields = fields
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect();
    let text = render_declaration(&read("campaigns/_template/campaign.yaml")?, fields)
        .map_err(|error| Fail::new(error.class(), error.message()))?;
    write(&camp.join("campaign.yaml"), &text)?;
    let st = camp.join("phases/main/serve.status.json");
    let body = |source: &str| {
        format!("{{\"schema_version\": 1, \"node_id\": \"main\", \"phase\": \"serve\", \"cell_id\": \"cell-a\", \"state\": \"done\", \"proof\": {{\"predicate\": \"health200\", \"ok\": true, \"source\": {}}}}}", json_str(source))
    };
    let vi = |c: &Path| {
        validate_instance(&ctx, c).map_err(|e| match e {
            sweep_stop::campaign_validator::Failure::Contract(t) => {
                Fail::new("CampaignContractFailure", t)
            }
            sweep_stop::campaign_validator::Failure::Owner => Fail::new(
                "CampaignContractFailure",
                "owner-rendered failure (schema unreadable)",
            ),
        })
    };
    write(&st, &body(""))?;
    req(
        vi(&camp)?.iter().any(|p| p.contains("source 가 비었다")),
        "출처 없는 proof.ok 는 차단해야 한다 — 단언이 검증을 대체하는 자리",
    )?;
    write(&st, &body("docs/testlog/t.md"))?;
    let left = vi(&camp)?;
    req(
        left.is_empty(),
        format!("출처가 붙으면 통과해야 한다: {}", repr_list(&left)),
    )
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_LIBRARY_GROUNDING_FAIL_CLOSED_C1() -> R {
    use sweep_stop::campaign_write::{grounding_terms, FILL};
    let long = "x".repeat(200);
    let decl = fixture_json(&format!("{{\"control_variables\": {{\"model\": \"Qwen3-4B\", \"vllm_version\": \"0.26.0\", \"_note\": \"사람 주석\", \"big\": {}}}}}", json_str(&long)))?;
    let terms = grounding_terms(&decl);
    req(
        terms.iter().any(|t| t == "Qwen3-4B") && terms.iter().any(|t| t == "0.26.0"),
        format!("통제변인이 질의어로 파생되지 않았다: {}", repr_list(&terms)),
    )?;
    req(
        !terms.iter().any(|t| t.starts_with("사람")),
        "사람 주석(`_` 키)이 질의어로 샜다",
    )?;
    req(
        !terms.iter().any(|t| t.chars().count() > 80),
        "긴 산문이 질의어로 샜다(질의가 아니라 문서다)",
    )?;
    req(
        grounding_terms(&fixture_json(&format!(
            "{{\"control_variables\": {{\"model\": {}}}}}",
            json_str(FILL)
        ))?)
        .is_empty(),
        "빈칸이 질의어가 됐다 — 모르는 값으로 도서관에 묻지 않는다",
    )?;
    // `ground_campaign` of the original = the Rust `op_ground`: the record carries the three messages.
    let body = rust_fn_body(&read(CAMPAIGN_WRITE_RS)?, "op_ground")?;
    for token in ["request", "export", "attestation"] {
        req(
            body.contains(&format!("doc.set(\"{token}\"")),
            format!("그라운딩 기록에 {token} 메시지가 없다 — 3메시지 모양이 정본이다"),
        )?;
    }
    Ok(())
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_LIBRARY_GROUNDING_FAIL_CLOSED_C2() -> R {
    use sweep_stop::campaign_write::{grounding_reasons, Ctx};
    let tmp = TempDir::new("pp-lg-c2-")?;
    let camp = tmp.path().join("camp-g");
    mkdirs(&camp)?;
    let ctx = Ctx {
        root: tmp.path().to_path_buf(),
    };
    req(
        grounding_reasons(&ctx, &camp)
            .iter()
            .any(|r| r.contains("그라운딩 기록이 없다")),
        "기록 부재가 통과했다 — 백스톱이 fail-closed 가 아니다",
    )?;
    grounding_fixture(&camp, "resolved", None)?;
    req(
        grounding_reasons(&ctx, &camp).is_empty(),
        "기록이 있는데 막았다(과잉차단)",
    )?;
    grounding_fixture(&camp, "unresolved", Some("정직한 공백"))?;
    req(
        grounding_reasons(&ctx, &camp).is_empty(),
        "사서가 못 찾은 것을 차단했다 — 공백으로 막으면 새 주제를 영영 못 돈다",
    )?;
    grounding_fixture(&camp, "refused", None)?;
    req(
        grounding_reasons(&ctx, &camp)
            .iter()
            .any(|r| r.contains("거절")),
        "거절을 통과시켰다 — 공백과 거절은 다른 사실이다",
    )?;
    // The executors are real. single_serve_up.sh calls the backstop; run_trial (the Rust session) runs the campaign writer's
    // `--grounding-check` before any docker session and stops when it refuses (plan_26111615: the writer is campaign_init.sh).
    let rel = ".claude/skills/upstream-version-watch/scripts/single_serve_up.sh";
    req(
        read(rel)?.contains("--grounding-check"),
        format!("{rel} 에 진입 백스톱 호출이 없다 — 실행자 없는 게이트는 교착도 아니다"),
    )?;
    use recipe_runtime::run_trial_session::{
        pre_session_gates, SessionError, SessionOpts, CAMPAIGN_WRITER_REL,
    };
    let opts = SessionOpts {
        no_budget: true,
        ..Default::default()
    };
    let with_writer = |rc: i32, tag: &str| -> R<Result<(), SessionError>> {
        let rt = TempDir::new(tag)?;
        let w = rt.path().join(CAMPAIGN_WRITER_REL);
        mkdirs(w.parent().unwrap())?;
        // stand-in writer: records the argv it got, answers the grounding check with `rc`
        write(
            &w,
            &format!(
                "#!/bin/bash\nprintf '%s\\n' \"$*\" > \"$(dirname \"$0\")/argv\"\nexit {rc}\n"
            ),
        )?;
        let got = pre_session_gates(rt.path(), &opts);
        let argv = std::fs::read_to_string(w.parent().unwrap().join("argv")).unwrap_or_default();
        req(
            argv.trim() == "--grounding-check",
            format!("run_trial 이 writer 를 --grounding-check 로 부르지 않았다: {argv:?}"),
        )?;
        Ok(got)
    };
    req(matches!(with_writer(1, "pp-lg-c2-refuse-")?, Err(SessionError::Stop { .. })),
        ".claude/skills/vllm-recipe-explorer/scripts/run_trial.sh 에 진입 백스톱 호출이 없다 — 그라운딩 거부에도 트라이얼에 진입했다")?;
    req(
        with_writer(0, "pp-lg-c2-pass-")?.is_ok(),
        "그라운딩 백스톱이 통과를 막았다(과잉차단)",
    )
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_LIBRARY_GROUNDING_FAIL_CLOSED_C3() -> R {
    use sweep_stop::campaign_write::{write_cell, Args, Ctx};
    // Source witness of the writer (the behaviour is executed below): the absence of a record is written as `absent`.
    let wc = rust_fn_body(&read(CAMPAIGN_WRITE_RS)?, "write_cell")?;
    req(
        wc.contains("doc.set(\"grounding\"")
            && wc.contains("grounding.set(\"status\", py(\"absent\"))"),
        "셀 상태 writer 가 그라운딩 자기표시(부재 = absent)를 쓰지 않는다",
    )?;
    let tmp = TempDir::new("pp-lg-c3-")?;
    let camp = tmp.path().join("camp-g");
    mkdirs(&camp.join("cells"))?;
    write(&camp.join("campaign.yaml"), "{\"schema_version\": 1, \"id\": \"camp-g\", \"assignments\": {\"main\": [{\"cell\": \"c1\"}]}}")?;
    let ctx = Ctx {
        root: tmp.path().to_path_buf(),
    };
    let mut values: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    values.insert("--node", vec!["main".into()]);
    values.insert("--utc", vec!["t".into()]);
    let args = Args::from_values(values);
    let status = camp.join("cells/c1/cell.status.json");
    let grounding = || evidence_record(&read_path(&status)?);
    write_cell(&ctx, &camp, &args, "c1", "pending").map_err(stop_text)?;
    let doc = grounding()?;
    let g = doc.get("grounding").unwrap_or(&Record::Null);
    req(
        g.get("status").and_then(wire_text) == Some("absent"),
        "기록이 없는데 산출물이 침묵했다 — 부재와 '참조했다'가 데이터에서 갈리지 않는다",
    )?;
    grounding_fixture(&camp, "unresolved", Some("정직한 공백"))?;
    write_cell(&ctx, &camp, &args, "c1", "pending").map_err(stop_text)?;
    let doc = grounding()?;
    let g = doc.get("grounding").unwrap_or(&Record::Null);
    let truthy = |k: &str| {
        g.get(k)
            .is_some_and(recipe_runtime::operation_record::truthy)
    };
    req(
        g.get("status").and_then(wire_text) == Some("unresolved")
            && truthy("source")
            && truthy("gap"),
        format!("그라운딩 자기표시가 불완전하다: {}", g.repr()),
    )
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_LIBRARY_GROUNDING_FAIL_CLOSED_C4() -> R {
    let src = read(CAMPAIGN_WRITE_RS)?;
    req(src.contains("fn warm_start_library("), "입고 실행자가 없다")?;
    let pubsrc = read(".claude/rust/policy-publisher/src/publisher.rs")?;
    let fin = rust_fn_body(&pubsrc, "cmd_finalize")?;
    req(
        fin.contains(".claude/skills/wiki-desk/rust/launch.sh")
            && fin.contains("\"wiki-desk\", \"sync\", \"--apply\""),
        "발행기 종료부가 입고를 부르지 않는다 — 발행과 입고가 갈라지면 서가는 늘 한 캠페인 늦다",
    )?;
    req(
        src.contains("서가 입고(C4)"),
        "publish 위상 종료부의 입고 호출이 사라졌다",
    )?;
    let body = rust_fn_body(&src, "warm_start_library")?;
    req(
        body.contains("\"sync\".to_string(), \"--apply\".to_string()") && body.contains("WIKI_CLI"),
        "publish 위상의 입고가 사서의 입고(sync --apply) 계약을 부르지 않는다",
    )?;
    // incremental intake, proven by execution (wiki-desk's real CLI).
    let cli = ps(&repo_root().join(".claude/skills/wiki-desk/rust/launch.sh"));
    let contract = wiki_probe_contract(
        &repo_root().join(".claude/skills/wiki-desk/assets/project-contract.example.json"),
    )?;
    let tmp = TempDir::new("pp-lg-c4-")?;
    let repo = tmp.path();
    write(&repo.join("docs/plan_26100101_a.md"), "# a\n")?;
    write(&repo.join("contract.json"), &contract)?;
    let r = ps(repo);
    let wiki = |a: &[&str]| -> R<Proc> {
        let mut argv = vec!["bash", cli.as_str(), "wiki-desk"];
        argv.extend_from_slice(a);
        argv.extend(["--root", r.as_str(), "--local"]);
        run(&argv, None, &[], None, Some(300))
    };
    let c = ps(&repo.join("contract.json"));
    req(
        wiki(&["init", "--contract", &c, "--apply"])?.code == 0,
        "init 실패",
    )?;
    let (first, second) = (wiki(&["sync", "--apply"])?, wiki(&["sync", "--apply"])?);
    req(
        first.code == 0 && second.code == 0,
        format!("입고 실패: {}{}", first.stderr, second.stderr),
    )?;
    let reported = |output: &str, field: &str| -> R<bool> {
        Ok(wiki_probe_report(output)?
            .root()
            .member(field)
            .flatten()
            .is_some_and(upstream_runtime::shell_json::Field::truthy))
    };
    let created = reported(&first.stdout, "created")?;
    let writes = reported(&second.stdout, "writes")?;
    req(
        created && !writes,
        "입고가 증분이 아니다(같은 원문 재입고가 다시 쓴다)",
    )
}

// plan_26112012 #4 (K1, h56; wording h85). C1 and C3 live in claims_hint.rs (the sync and hint-crate edges of that module, tripwire ⑨).

/// The closed ledger of the workspace secret file envs/.env (ENV_SECRET_KEY_LEDGER C2): a new key needs a revised plan and HITL.
/// `env_ledger_keys_constant_equals_the_clause_closed_list` pins this list to the clause's three keys.
pub const ENV_SECRET_LEDGER_KEYS: [&str; 3] = ["GITHUB_TOKEN", "HF_TOKEN", "HINT_CLONE_DIR"];

/// Test planes of the harness sources: check and self-test code and this crate (its fixtures write keys on purpose).
fn is_test_plane(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    ["/checks/", "/selftests/", "/tests/"]
        .iter()
        .any(|d| rel.contains(d))
        || name.contains("selftest")
        || name.contains("self_test")
        || rel.starts_with(".claude/rust/policy-predicates/")
}

/// The harness sources (`.rs`, `.sh`) under `.claude/` of the tracked tree, test planes left out: `git ls-files` of the work tree,
/// or every such file of a fixture copy of the tracked tree (it has no `.git`; build outputs `target/` are skipped).
fn harness_sources() -> R<Vec<String>> {
    let root = repo_root();
    let listed: Vec<String> = if root.join(".git").exists() {
        let p = run(
            &[
                "git",
                "-C",
                &root.display().to_string(),
                "ls-files",
                "-z",
                "--",
                ".claude",
            ],
            None,
            &[],
            None,
            Some(60),
        )?;
        req(
            p.code == 0,
            format!("git ls-files failed: {}", strip(&p.stderr)),
        )?;
        p.stdout
            .split('\0')
            .filter(|r| !r.is_empty())
            .map(str::to_string)
            .collect()
    } else {
        fn walk(dir: &Path, rel: &str, out: &mut Vec<String>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let child = format!("{rel}/{name}");
                match entry.file_type() {
                    Ok(t) if t.is_dir() && name != "target" => walk(&entry.path(), &child, out),
                    Ok(t) if t.is_file() => out.push(child),
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(&root.join(".claude"), ".claude", &mut out);
        out
    };
    let mut sources: Vec<String> = listed
        .into_iter()
        .filter(|r| (r.ends_with(".rs") || r.ends_with(".sh")) && !is_test_plane(r))
        .collect();
    sources.sort();
    Ok(sources)
}

/// The keys a harness source reads from the content of envs/.env, `None` when it never reads that content. Rust: a source that joins
/// the fixed path (`ENV_FILE_REL`, `TOKEN_ENV_FILE_REL` or the literal) and reads a file names its keys as `const …KEY: &str` or a
/// `starts_with("KEY=")` prefix. Shell: a code line that names the fixed path and reads it names the keys as `KEY=`.
fn env_file_keys_read(rel: &str, text: &str) -> Option<std::collections::BTreeSet<String>> {
    let comment = if rel.ends_with(".sh") { "#" } else { "//" };
    let code: Vec<&str> = text
        .lines()
        .filter(|l| !l.trim_start().starts_with(comment))
        .collect();
    if rel.ends_with(".rs") {
        let code = code.join("\n");
        let joins = [
            ".join(ENV_FILE_REL)",
            ".join(TOKEN_ENV_FILE_REL)",
            ".join(\"envs/.env\")",
        ]
        .iter()
        .any(|j| code.contains(j));
        let reads = ["std::fs::read(", "read_to_string(", "File::open("]
            .iter()
            .any(|r| code.contains(r));
        if !(joins && reads) {
            return None;
        }
        let mut keys: std::collections::BTreeSet<String> =
            findall(r#"const [A-Z_]*KEY: &str = "([A-Z][A-Z0-9_]*)";"#, &code)
                .into_iter()
                .collect();
        keys.extend(findall(r#"starts_with\("([A-Z][A-Z0-9_]*)="\)"#, &code));
        return Some(keys);
    }
    let names_file = re(r"envs/\.env(?![.\w])");
    let reads = re(r"\b(?:grep|sed|awk|cat|source|read|cut|head|tail)\b|^\s*\.\s");
    let lines: Vec<&str> = code
        .into_iter()
        .filter(|l| names_file.is_match(l).unwrap_or(true) && reads.is_match(l).unwrap_or(true))
        .collect();
    if lines.is_empty() {
        return None;
    }
    Some(
        lines
            .iter()
            .flat_map(|l| findall(r"([A-Z][A-Z0-9_]*)=", l))
            .collect(),
    )
}

/// ENV_SECRET_KEY_LEDGER C2: the ledger is the closed list GITHUB_TOKEN, HF_TOKEN, HINT_CLONE_DIR; the main's template and every
/// tracked harness source that reads envs/.env name ledger keys only.
#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_ENV_SECRET_KEY_LEDGER_C2() -> R {
    let ledger: std::collections::BTreeSet<String> = ENV_SECRET_LEDGER_KEYS
        .iter()
        .map(|k| k.to_string())
        .collect();
    // ① the main's template envs/.env.example names ledger keys only.
    let example = read("envs/.env.example")?;
    let template_keys: Vec<String> = splitlines(&example)
        .into_iter()
        .map(strip)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| strip(l.split('=').next().unwrap_or("")).to_string())
        .collect();
    req(
        !template_keys.is_empty() && template_keys.iter().all(|k| ledger.contains(k)),
        "envs/.env.example must name ledger keys only",
    )?;

    // ② every tracked harness source that reads the file's content reads ledger keys only, and every ledger key has a reader.
    let mut readers: BTreeMap<String, std::collections::BTreeSet<String>> = BTreeMap::new();
    for rel in harness_sources()? {
        let Ok(text) = std::fs::read_to_string(repo_root().join(&rel)) else {
            continue;
        };
        if let Some(keys) = env_file_keys_read(&rel, &text) {
            readers.insert(rel, keys);
        }
    }
    for (rel, keys) in &readers {
        req(
            !keys.is_empty(),
            format!("{rel} reads envs/.env but names no key the ledger can check"),
        )?;
        let outside: Vec<&String> = keys.iter().filter(|k| !ledger.contains(*k)).collect();
        req(
            outside.is_empty(),
            format!(
                "{rel} reads a key outside the envs/.env ledger: {}",
                repr_list(&outside.iter().map(|k| k.as_str()).collect::<Vec<_>>())
            ),
        )?;
    }
    let read_keys: std::collections::BTreeSet<String> =
        readers.values().flatten().cloned().collect();
    req(
        read_keys == ledger,
        format!(
            "every ledger key must have a reader among the harness sources (read: {})",
            repr_list(&read_keys.iter().map(String::as_str).collect::<Vec<_>>())
        ),
    )?;

    // ③ the owners in process: the PAT key of hint-publisher and the HF key of the role contract share the one fixed path, and the
    //    HF_TOKEN judgement answers for that key only.
    req(
        hintlib::tag::TOKEN_KEY == "GITHUB_TOKEN"
            && hintlib::tag::TOKEN_ENV_FILE_REL == role_contract::env_file_mode::ENV_FILE_REL
            && role_contract::env_secret::HF_TOKEN_KEY == "HF_TOKEN",
        "the PAT and HF_TOKEN readers must name their ledger keys over the one fixed path envs/.env",
    )?;
    let tmp = TempDir::new("k1-c2-")?;
    let env = tmp.path().join(role_contract::env_file_mode::ENV_FILE_REL);
    write(
        &env,
        "GITHUB_TOKEN=fixture-pat\nHINT_CLONE_DIR=/fixture/hint\n",
    )?;
    let other_keys_only = role_contract::env_secret::hf_token_present(tmp.path());
    write(
        &env,
        "GITHUB_TOKEN=fixture-pat\nHF_TOKEN=hf_fixture_value\n",
    )?;
    req(
        !other_keys_only && role_contract::env_secret::hf_token_present(tmp.path()),
        "the HF_TOKEN judgement must answer for the key HF_TOKEN only",
    )
}
