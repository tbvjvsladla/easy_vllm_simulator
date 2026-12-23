//! HINT_TAG_ACTIVATION_GATE.C1-C6, LAST_GOOD_ROLLBACK_ANCHOR.C3 and ENV_SECRET_KEY_LEDGER.C1/C3, judged on the
//! hint-publisher sources and, where the owner can be called without a remote, on the owner itself. The push, approval and
//! check behaviour of the publisher is tested in its own crate.
use crate::support::*;
use agent_runtime_support::serde_json::{json, Value};
use std::path::Path;

const HINT_CRATE_SRC: &str = "skills/hint-publisher/rust/src";
const HINT_LAUNCHER: &str = "skills/hint-publisher/scripts/hint.sh";
const HINT_TAG_RS: &str = "skills/hint-publisher/rust/src/tag.rs";
const HINT_GIT_RS: &str = "skills/hint-publisher/rust/src/git.rs";
const HINT_SKILL_REL: &str = "skills/hint-publisher/SKILL.md";
const HINT_GUIDE_REL: &str = "skills/hint-publisher/templates/hint-branch-README.md";
const SYNC_TO_SUB: &str = "skills/upstream-version-watch/scripts/sync_to_sub.sh";
const FIXTURE_UTC: &str = "2026-09-21T10:21:01Z";

fn s(v: &str) -> String {
    v.to_string()
}

fn git_ok(repo: &Path, args: &[&str]) -> R<()> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .map_err(|e| Fail::new("OSError", format!("git: {e}")))?;
    req(out.status.success(), format!("fixture git {args:?} failed"))
}

/// Every Rust source of the hint crate with its text.
fn engine_sources() -> R<Vec<(String, String)>> {
    let root = repo_root();
    let mut rels: Vec<String> = rglob_files(&root.join(HINT_CRATE_SRC))
        .into_iter()
        .filter(|r| r.ends_with(".rs"))
        .collect();
    rels.sort();
    req(
        !rels.is_empty(),
        format!("{HINT_CRATE_SRC}/*.rs is absent -- the engine to inspect is incomplete"),
    )?;
    rels.into_iter()
        .map(|r| {
            let rel = format!("{HINT_CRATE_SRC}/{r}");
            Ok((rel.clone(), read(&rel)?))
        })
        .collect()
}

fn emit_slice(root: &Path, camp: &str, node: &str) -> R<String> {
    use sweep_stop::campaign_write::{run_argv, Ctx, Next, Sinks};
    let ctx = Ctx {
        root: root.to_path_buf(),
    };
    let argv: Vec<String> = vec![
        s("--emit-slice"),
        s(node),
        s("--campaign-id"),
        s(camp),
        s("--utc"),
        s(FIXTURE_UTC),
    ];
    let (mut o, mut e): (Vec<u8>, Vec<u8>) = (Vec::new(), Vec::new());
    let next = {
        let mut io = Sinks {
            out: &mut o,
            err: &mut e,
        };
        run_argv(&ctx, &argv, &mut io)
    };
    let rc = match next {
        Next::Done(c) => c,
        _ => -1,
    };
    req(
        rc == 0,
        format!(
            "campaign_init --emit-slice {node} failed (rc={rc}): {}",
            tail_chars(&String::from_utf8_lossy(&e), 400)
        ),
    )?;
    Ok(String::from_utf8_lossy(&o).into_owned())
}

const RENDER_FIXTURE_MANIFEST: &str = "topology: multi
cpu_arch: \"aarch64\"
cuda_version: \"132\"
gpus_per_node: 1
gpu_model: \"TEST-GPU\"
nas_model_path: /srv/test-models
model_source: nas
interconnect:
  type: RoCE v2
  hca_devices: [testhca0, testhca1]
  gid_index: 3
  socket_iface: testif0
  mtu: 9000
  bandwidth_gbps: 200
  platform_preset: test-preset
nodes:
  - role: main
    host: 203.0.113.10
    ssh_user: tester
    work_dir: /srv/tester/ws
  - role: sub
    host: 203.0.113.11
    ssh_user: tester
    work_dir: /srv/tester/ws
";

fn rf<T>(r: terraforming_main::render_sub_env::Res<T>) -> R<T> {
    r.map_err(|f| Fail::new("Exception", f.text()))
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_HINT_TAG_ACTIVATION_GATE_C1() -> R {
    let tag = read(HINT_TAG_RS)?;
    req(
        ["\"commit-tree\"", "\"-p\"", "&guide"].iter().all(|t| tag.contains(t)),
        "the tagged commit must have the hint-branch guide commit as its parent",
    )?;
    req(
        ["\"-a\"", "\"--cleanup=verbatim\""].iter().all(|t| tag.contains(t)),
        "a hint tag must be annotated and keep its message verbatim",
    )?;
    req(
        repo_root().join(HINT_GUIDE_REL).is_file(),
        "the hint-branch guide template is absent",
    )
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_HINT_TAG_ACTIVATION_GATE_C2() -> R {
    use hintlib::pii;
    let found = |text: &str| {
        pii::GENERIC_PII
            .iter()
            .any(|(_, p)| !pii::matches(p, text).is_empty())
            || pii::SECRETS.iter().any(|(_, p)| !pii::matches(p, text).is_empty())
    };
    let samples = [
        ["192.168", ".10.20"].concat(),
        ["someone", "corp.example"].join("@"),
        ["100.101", ".2.3"].concat(),
        ["hf_", "abcdefghijklmnopqrstuvwx"].concat(),
        ["ghp_", "abcdefghijklmnopqrstuvwx"].concat(),
        ["-----BEGIN ", "OPENSSH PRIVATE KEY-----"].concat(),
    ];
    for sample in &samples {
        req(found(sample), "the leak patterns must cover addresses, mails, Tailscale addresses, tokens and keys")?;
    }
    let tag = read(HINT_TAG_RS)?;
    let push = &tag[index(&tag, "pub fn push(")?..];
    req(
        index(push, "check::run(")? < index(push, "create_tag(")? && push.contains("!report.blocked.is_empty()"),
        "a blocked draft must stop before the tag is created",
    )?;
    req(
        hintlib::tag::SYNTHETIC_NAME == "easy-vllm-simulator"
            && ["GIT_AUTHOR_NAME", "GIT_COMMITTER_NAME"].iter().all(|k| tag.contains(&format!("(\"{k}\", SYNTHETIC_NAME)"))),
        "commit and tag must carry the synthetic project identity",
    )
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_HINT_TAG_ACTIVATION_GATE_C3() -> R {
    req(
        read(&format!("{HINT_CRATE_SRC}/payload.rs"))?.contains("정답이 아니므로 자기 장비에 맞게 확인하고 고쳐 쓴다"),
        "every payload README must say it is not the answer and must be checked on the reader's own machine",
    )
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_HINT_TAG_ACTIVATION_GATE_C4() -> R {
    // (1) the hint engine never runs a remote shell and never names the sub delivery/relay tooling.
    for (rel, src) in engine_sources()? {
        for banned in [
            "\"ssh\"", "\"scp\"", "\"sftp\"", "\"rsync\"", "\"sshpass\"", "sync_to_sub", "relay.sh", "relay.py",
            "render_sub_env", "fetch_sub_docs", "library_access", "node_role_contract", "a2a_delegation",
        ] {
            req(
                !src.contains(banned),
                format!("{rel} must never run a remote shell or call sub delivery tooling ({banned})"),
            )?;
        }
    }

    // (2) tool plane -- derived from the identity contract, both directions.
    let tp = |topo: &str, mode: &str| -> R<Vec<String>> {
        use agent_runtime_support::serde_json::Value;
        role_contract::tool_plane(&Value::from(topo), &Value::from(mode))
            .map(|v| {
                v.value
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .map_err(|_| Fail::new("ValueError", format!("tool_plane({topo}, {mode}) refused")))
    };
    req(
        tp("single", "a2a-agent")?
            .iter()
            .any(|x| x == "hint-publisher"),
        "the single-node (a2a-agent) sub must receive hint-publisher",
    )?;
    req(
        !tp("multi", "ray-worker")?
            .iter()
            .any(|x| x == "hint-publisher"),
        "a multi-node (ray-worker) sub must never receive hint-publisher",
    )?;
    let ssp = |topo: &str| {
        use agent_runtime_support::serde_json::Value;
        role_contract::sub_self_publishes(&Value::from(topo), &Value::Null)
            .ok()
            .map(|v| v.value.as_bool() == Some(true))
    };
    req(
        ssp("single") == Some(true) && ssp("multi") == Some(false),
        "sub_self_publishes must be the tool-plane derivation (single yes, multi no)",
    )?;

    // (3) the real renderer: engine + contract/vocab for single only; catalog and role markers never.
    use terraforming_main::render_sub_env as rse;
    let never: Vec<&str> = rse::HINT_NEVER_DELIVER.to_vec();
    for must in [
        "hints/index.json",
        "HINTS.md",
        "hints/.central_authority",
    ] {
        req(
            never.contains(&must),
            format!("render_sub_env.HINT_NEVER_DELIVER must list {}", repr(must)),
        )?;
    }
    let root = repo_root();
    let ctx = rse::Ctx {
        here: root
            .join("skills/terraforming_node/scripts")
            .display()
            .to_string(),
        repo: root.display().to_string(),
    };
    let td = TempDir::new("hint-c4-render-")?;
    let mpath = td.path().join("manifest.yaml");
    write(&mpath, RENDER_FIXTURE_MANIFEST)?;
    for (topology, want) in [("single", true), ("multi", false)] {
        let mut data = rf(rse::parse_manifest(&mpath.display().to_string()))?;
        data.set("topology", rse::MVal::Str(topology.into()));
        let (ph, missing) = rf(rse::build_placeholders(&ctx, &data, None))?;
        req(
            missing.is_empty(),
            format!(
                "fixture placeholders incomplete for {topology}: {}",
                repr_list(&missing)
            ),
        )?;
        let out = td.path().join(format!("out_{topology}"));
        rf(rse::render_tree(
            &ctx,
            &ph,
            &out.display().to_string(),
            true,
            None,
            None,
        ))?;
        let got_engine = out.join(HINT_LAUNCHER).is_file();
        // The engine's contract and vocabulary reach the sub through the render's derived closure (plan_26120905 X2),
        // not a hand list: the rendered tree is the evidence.
        let got_vocab = out.join("hints/vocab.json").is_file()
            && out.join("hints/HINT_ISSUANCE_CONTRACT.md").is_file();
        req(
            got_engine == want && got_vocab == want,
            format!(
                "{topology}: engine staged={got_engine} contract+vocab staged={got_vocab}, expected {want}"
            ),
        )?;
        let leaked: Vec<&str> = never
            .iter()
            .copied()
            .filter(|r| out.join(r).exists())
            .collect();
        req(
            leaked.is_empty(),
            format!(
                "{topology}: catalog/role-marker paths must never be staged: {}",
                repr_list(&leaked)
            ),
        )?;
    }
    let sync_src = read(SYNC_TO_SUB)?;
    req(
        !["HINTS.md", "hints/index.json", ".central_authority"].iter().any(|t| sync_src.contains(t)),
        "sync_to_sub.sh must never carry the catalog or a role marker of its own -- delivery is the render staging",
    )?;

    // (4) the derived slice carries exactly that node's approval for a self-publishing sub, and nothing else.
    let approval = json!({"approved_by": "fixture transcription", "approved_utc": FIXTURE_UTC, "source": "declaration-popup"});
    let main_target = json!({"node_id": "main", "cells": ["cell-a"], "approval": approval});
    let own = json!({"node_id": "sub", "cells": ["cell-s"], "approval": approval});
    let decl_for = |topology: &str| {
        json!({"schema_version": 1, "id": "camp-fx", "plan_ref": "docs/plan/p.md", "declared_utc": FIXTURE_UTC,
            "nodes": [{"node_id": "main", "role": "main", "topology": topology, "hw": "gb10"},
                      {"node_id": "sub", "role": "sub", "topology": topology, "hw": "gb10"}],
            "assignments": {"main": [{"cell": "cell-a"}], "sub": [{"cell": "cell-s"}]},
            "hint_targets": [main_target, own]})
    };
    let sliced = |topology: &str| -> R<Value> {
        let fixture = TempDir::new("hint-c4-")?;
        let froot = fixture.path();
        // the owner refuses to carry an approval without the role-contract launcher beside it (presence only)
        let contract = "skills/terraforming_node/scripts/node_role_contract.sh";
        write(&froot.join(contract), &read(contract)?)?;
        write(&froot.join("campaigns/camp-fx/campaign.yaml"), &decl_for(topology).to_string())?;
        agent_runtime_support::serde_json::from_str(&emit_slice(froot, "camp-fx", "sub")?)
            .map_err(|e| Fail::new("ValueError", e.to_string()))
    };
    let (single, multi) = (sliced("single")?, sliced("multi")?);
    req(
        single["self_role"] == "sub" && single["hint_targets"] == json!([own]),
        format!("the single sub slice must carry exactly its own approved entry: {}", single["hint_targets"]),
    )?;
    req(
        multi["hint_targets"] == json!([]),
        format!("a ray-worker sub slice must carry no hint_targets: {}", multi["hint_targets"]),
    )?;
    let reasons = sweep_stop::campaign_validator::hint_target_json_reasons;
    let mut smuggled = single.clone();
    smuggled["hint_targets"] = json!([own, main_target]);
    let mut smuggled_multi = multi.clone();
    smuggled_multi["hint_targets"] = single["hint_targets"].clone();
    req(
        reasons(&single.to_string()).is_empty()
            && !reasons(&smuggled.to_string()).is_empty()
            && !reasons(&smuggled_multi.to_string()).is_empty(),
        "a sub instance must hold only its own entry, and a ray-worker none",
    )?;

    // (5) M1-② (plan_26112012 #3 S4, h90-h92): on every sync the main judges the sub's hint-clone push transport AFTER the
    //     delivery, strictly (only exit 0 passes), never calls it on a ray-worker, and ends the sync non-zero only after the
    //     delivery transaction is closed -- an exit inside the transaction would roll the delivery back.
    let judge = extract_bash_function(&sync_src, "check_sub_push_transport")?;
    req(
        judge.lines().any(|l| l.contains("sub_run \"bash ") && l.contains("/check_sub_hint_equip.sh --push-transport\"")),
        "check_sub_push_transport must ask the sub's equip tool (check_sub_hint_equip.sh --push-transport) over sub_run",
    )?;
    let (ray, call) = (judge.find("\"ray-worker\""), judge.find("--push-transport"));
    req(
        matches!((ray, call), (Some(r), Some(c)) if r < c) && judge.contains("push-transport($t): not_applicable"),
        "a ray-worker sub has no equip tool: check_sub_push_transport must record not_applicable before (instead of) calling it",
    )?;
    req(
        judge.contains("if [ \"$rc\" = \"0\" ]; then") && judge.contains("PUSH_TRANSPORT_BLOCKED+=(\"$t\")"),
        "only exit 0 of --push-transport passes; every other result (an old sub executable included) is a block",
    )?;
    req(search("\\bexit\\b", &judge).is_none(), "check_sub_push_transport must not end the sync itself -- the block is recorded and the exit comes after the transaction closes")?;
    let b1 = index(&sync_src, "# ── B1 per-branch 증분 싱크 ──")?;
    let checked = index_from(&sync_src, "verify_checksums \"$t\"", b1)?;
    let judged = index_from(&sync_src, "check_sub_push_transport \"$t\"", b1);
    let loop_end = index_from(&sync_src, "LAST_DELIVERED=\"$t\"", b1)?;
    req(
        judged.is_ok_and(|j| checked < j && j < loop_end),
        "the M1-② push-transport judgement must run in each B1 target after verify_checksums (after the delivery)",
    )?;
    let closed = rindex(&sync_src, "\nfinalize_remote_transactions\n")?;
    req(
        count(&sync_src, "exit \"$PUSH_TRANSPORT_EXIT\"") == 1 && index(&sync_src, "exit \"$PUSH_TRANSPORT_EXIT\"")? > closed,
        "the M1-② block must end the sync only after finalize_remote_transactions, so the delivered content stays",
    )?;

    // (6) S1 (plan_26112012 #3 S4): the sub's hint clone fetches and pushes over https only -- ① the equip tool pins
    //     remote.origin.pushurl (new clone and reinstall) and refuses a non-https --remote-url; ② its verdict reads the push URL
    //     (ssh = violation, unpinned = pushurl_unpinned) and --push-transport passes only https + pinned.
    hint_clone_push_address_is_pinned_https()
}

/// Scopes `url.<local bare>.insteadOf <https URL>` in the process environment (the equip tool's clone child reads it; its own
/// verdict reads strip `GIT_CONFIG_*`), so the https clone reaches a fixture origin without a network. Restored on drop.
struct InsteadOfScope(Vec<(&'static str, Option<std::ffi::OsString>)>);

impl InsteadOfScope {
    fn set(bare: &Path, url: &str) -> InsteadOfScope {
        let keys = ["GIT_CONFIG_COUNT", "GIT_CONFIG_KEY_0", "GIT_CONFIG_VALUE_0"];
        let saved = keys.iter().map(|k| (*k, std::env::var_os(k))).collect();
        std::env::set_var("GIT_CONFIG_COUNT", "1");
        std::env::set_var(
            "GIT_CONFIG_KEY_0",
            format!("url.{}.insteadOf", bare.display()),
        );
        std::env::set_var("GIT_CONFIG_VALUE_0", url);
        InsteadOfScope(saved)
    }
}

impl Drop for InsteadOfScope {
    fn drop(&mut self) {
        for (k, v) in &self.0 {
            match v {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
    }
}

/// HINT C4 (6): the equip library itself, in process (no skill path is read), over a fixture origin.
fn hint_clone_push_address_is_pinned_https() -> R {
    use terraforming_runtime::check_sub_hint_equip as equip;
    let td = TempDir::new("hint-c4-s1-")?;
    let base = td.path();
    let git = |cwd: &Path, args: &[&str]| -> R<String> {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(cwd)
            .env("GIT_AUTHOR_NAME", "f")
            .env("GIT_AUTHOR_EMAIL", "f@f.invalid")
            .env("GIT_COMMITTER_NAME", "f")
            .env("GIT_COMMITTER_EMAIL", "f@f.invalid")
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .map_err(|e| Fail::new("OSError", format!("git: {e}")))?;
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let (seed, bare, ws, clone) = (
        base.join("seed"),
        base.join("origin.git"),
        base.join("ws"),
        base.join("hint-clone"),
    );
    write(&seed.join("README.md"), "<!-- hint-branch-format: v7 -->\n")?;
    git(&seed, &["init", "-q", "-b", "hint"])?;
    git(&seed, &["add", "README.md"])?;
    git(&seed, &["commit", "-q", "-m", "fixture"])?;
    git(
        base,
        &[
            "clone",
            "-q",
            "--bare",
            &seed.display().to_string(),
            &bare.display().to_string(),
        ],
    )?;
    write(
        &ws.join("envs/.env"),
        &format!("HINT_CLONE_DIR={}\n", clone.display()),
    )?;
    git(&ws, &["init", "-q"])?;
    let (https, scp) = (
        "https://example.invalid/hint-c4.git",
        "git@example.invalid:x/hint-c4.git",
    );
    let _scope = InsteadOfScope::set(&bare, https);
    let pinned =
        || git(&clone, &["config", "--get-all", "remote.origin.pushurl"]).unwrap_or_default();
    let status = || {
        equip::check_clone_record(&ws).ok().and_then(|record| {
            let fields = record.as_object()?;
            let text = |key| {
                fields
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            Some((text("status"), text("push_scheme")))
        })
    };
    req(
        equip::equip_clone_value(&ws, scp).is_err() && equip::equip_clone_value(&ws, "ssh://git@example.invalid/x/hint-c4.git").is_err()
            && !clone.exists(),
        "① the equip tool must refuse an ssh or scp-like --remote-url (the sub's hint clone is https only)",
    )?;
    req(
        equip::equip_clone_value(&ws, https) == Ok("cloned") && pinned() == https,
        "① a new hint clone must have its push address remote.origin.pushurl pinned to the https --remote-url",
    )?;
    git(&clone, &["config", "--unset-all", "remote.origin.pushurl"])?;
    req(
        status().map(|s| s.0).as_deref() == Some("pushurl_unpinned")
            && equip::push_transport(&ws).1 != 0,
        "② an unpinned push address must be pushurl_unpinned and blocked by --push-transport",
    )?;
    req(
        equip::equip_clone_value(&ws, https) == Ok("already")
            && pinned() == https
            && status().map(|s| s.0).as_deref() == Some("ok"),
        "① reinstalling an equipped hint clone must pin its push address again",
    )?;
    let (answer, code) = equip::push_transport(&ws);
    let keys: Vec<&str> = answer
        .as_object()
        .into_iter()
        .flat_map(|object| object.keys().map(String::as_str))
        .collect();
    req(
        code == 0
            && keys
                == [
                    "hint_clone_declared",
                    "fetch_scheme",
                    "push_scheme",
                    "pushurl_pinned",
                ]
            && !answer.to_string().contains("example.invalid"),
        "② --push-transport must pass an https + pinned clone with its four keys and no URL",
    )?;
    git(
        &clone,
        &["config", "--replace-all", "remote.origin.pushurl", scp],
    )?;
    req(
        status() == Some(("violation".to_string(), "ssh".to_string()))
            && equip::push_transport(&ws).1 != 0,
        "② the verdict must read the push URL and refuse an ssh push as a violation",
    )
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_HINT_TAG_ACTIVATION_GATE_C5() -> R {
    let tag = read(HINT_TAG_RS)?;
    req(
        tag.contains("format!(\"{reference}:{reference}\")")
            && ["\"--no-follow-tags\"", "\"--no-recurse-submodules\""].iter().all(|t| tag.contains(t)),
        "the publisher must push exactly one tag refspec that git config cannot widen",
    )?;
    for (rel, src) in engine_sources()? {
        for wide in ["\"--tags\"", "\"--follow-tags\"", "\"--all\"", "\"--mirror\"", "\"--force\""] {
            req(!src.contains(wide), format!("{rel} must never widen or force a push ({wide})"))?;
        }
    }
    Ok(())
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_HINT_TAG_ACTIVATION_GATE_C6() -> R {
    let tag = read(HINT_TAG_RS)?;
    let push = &tag[index(&tag, "pub fn push(")?..];
    let created = index(push, "create_tag(")?;
    req(
        push.contains("Approval::Said(words) if words.trim().is_empty()")
            && index(push, "check_campaign(site, draft, id, cell)?")? < created,
        "the approval (the user's words or a campaign list) must be judged before a tag is created",
    )?;
    req(
        read(HINT_SKILL_REL)?.contains("스스로 올리지 않는다"),
        "the skill must say that nothing is published without the user",
    )
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_LAST_GOOD_ROLLBACK_ANCHOR_C3() -> R {
    let tmpl = read("manifest.template.yaml")?;
    req(
        search("(?m)^origin_url:\\s*\"\"", &tmpl).is_some(),
        "origin_url must default empty (user-supplied)",
    )?;
    let mut paths: Vec<(String, String)> = engine_sources()?;
    for rel in [HINT_LAUNCHER, "skills/upstream-version-watch/scripts/sync_branches.sh"] {
        paths.push((s(rel), read(rel)?));
    }
    for (rel, src) in &paths {
        req(
            !src.contains("github.com/") && !src.contains("git@github.com"),
            format!("{rel} must not hardcode a project remote URL"),
        )?;
    }
    req(
        read(&format!("{HINT_CRATE_SRC}/cli.rs"))?.contains("\"origin\""),
        "the remote name defaults to the generic git alias, not a URL",
    )
}

// plan_26112012 #4 (K1, h56; wording h85). The two clauses read sync_to_sub.sh ([`SYNC_TO_SUB`]) and the hint crate's sources
// ([`HINT_CRATE_SRC`]) and drive the equip tool, the main scan, the role contract and push_branches in process: the base-to-skill
// edges this module already has (tripwire ⑨). C2 and C4 live in claims_tf.rs.

const ENV_FILE_MODE_RS: &str = "rust/role-contract/src/env_file_mode.rs";

/// The code lines of a source: comment lines (`//` in Rust, `#` in shell) dropped -- a module's doc may name what its code never does.
fn code_lines(src: &str, comment: &str) -> String {
    src.lines()
        .filter(|l| !l.trim_start().starts_with(comment))
        .collect::<Vec<_>>()
        .join("\n")
}

/// ENV_SECRET_KEY_LEDGER C1: envs/.env is untracked, never delivered, its mode is narrowed to `mode & 0o600` by lstat alone on the
/// main and on every sub (one correction for both topologies when they share the sub workspace), and the main sync only observes.
#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_ENV_SECRET_KEY_LEDGER_C1() -> R {
    use role_contract::env_file_mode::{self as efm, EnvFileState, NarrowAction};
    use std::os::unix::fs::PermissionsExt;
    // ① untracked: gitignored with only the template re-included, and not in the index of the work tree.
    let gitignore = read(".gitignore")?;
    let ignore_lines = splitlines(&gitignore);
    req(
        ignore_lines.contains(&efm::ENV_FILE_REL)
            && ignore_lines.contains(&"!envs/.env.example")
            && !ignore_lines.contains(&"!envs/.env"),
        "envs/.env must be gitignored (only envs/.env.example is re-included)",
    )?;
    let root = repo_root();
    if root.join(".git").exists() {
        let listed = run(
            &[
                "git",
                "-C",
                &root.display().to_string(),
                "ls-files",
                "--",
                efm::ENV_FILE_REL,
            ],
            None,
            &[],
            None,
            Some(30),
        )?;
        req(
            listed.code == 0 && listed.stdout.trim().is_empty(),
            "envs/.env must not be tracked",
        )?;
    }

    // ② never delivered: the sync's transactional source is the git index of the roots it names, and envs/ is none of them.
    let sync = read(SYNC_TO_SUB)?;
    let sync_lines: Vec<&str> = sync.lines().collect();
    let source_head = "git -C \"$CANONICAL_SRC\" ls-files -z -- ";
    let sources: Vec<usize> = (0..sync_lines.len())
        .filter(|i| sync_lines[*i].contains(source_head))
        .collect();
    req(sources.len() == 1, "the sync must build its transactional source from the git index once (ls-files of the canonical checkout)")?;
    let at = sources[0];
    let roots: Vec<&str> = sync_lines[at]
        .split(source_head)
        .nth(1)
        .unwrap_or("")
        .trim_end_matches('\\')
        .split_whitespace()
        .collect();
    req(
        sync_lines.get(at + 1).is_some_and(|l| l.contains("checkout-index -z --stdin --prefix=\"$TRANSACTIONAL_SRC/\""))
            && !roots.is_empty()
            && roots.iter().all(|r| *r != "." && *r != "envs" && !r.starts_with("envs/")),
        "envs/.env must never be delivered: the transactional source is the index of the named roots and envs/ is none of them",
    )?;

    // ③ terraforming_node's one correction (role_contract::env_file_mode): lstat only, `mode & 0o600`, never widened, never follows a
    //    link, never opens, writes or prints the file, and records before/after.
    let efm_src = read(ENV_FILE_MODE_RS)?;
    let efm_code = code_lines(&efm_src, "//");
    for banned in [
        "fs::read",
        "File::open",
        "read_to_string",
        "OpenOptions",
        "fs::write",
        "File::create",
        "print",
    ] {
        req(
            !efm_code.contains(banned),
            format!("the envs/.env correction must never open, write or print the file ({banned})"),
        )?;
    }
    req(
        crate::claims_tf::rust_fn_body(&efm_src, "observe")?
            .contains("std::fs::symlink_metadata(workspace.join(ENV_FILE_REL))"),
        "the envs/.env mode must be read by lstat (symlink_metadata) of the fixed path",
    )?;
    req(
        efm::NARROWEST_ALLOWED_MODE == 0o600
            && crate::claims_tf::rust_fn_body(&efm_src, "narrow")?
                .contains("let narrowed = mode & NARROWEST_ALLOWED_MODE;"),
        "the envs/.env correction must narrow to mode & 0o600",
    )?;
    let td = TempDir::new("k1-c1-")?;
    let ws = td.path().join("ws");
    let env = ws.join(efm::ENV_FILE_REL);
    let secret = "FIXTURE_KEY=fixture-value-never-printed\n";
    let set_mode = |path: &Path, mode: u32| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .map_err(|e| Fail::new("OSError", e.to_string()))
    };
    let cases = [
        (0o664, 0o600, NarrowAction::Narrowed),
        (0o640, 0o600, NarrowAction::Narrowed),
        (0o700, 0o600, NarrowAction::Narrowed),
        (0o600, 0o600, NarrowAction::Unchanged),
        (0o400, 0o400, NarrowAction::Unchanged),
    ];
    for (mode, after, action) in cases {
        write(&env, secret)?;
        set_mode(&env, mode)?;
        let narrowing = efm::narrow(&ws);
        let record = efm::narrowing_value(&narrowing).to_string();
        req(
            narrowing.before == EnvFileState::Regular(mode)
                && narrowing.after == EnvFileState::Regular(after)
                && narrowing.action == action
                && read_path(&env)? == secret
                && record.contains(&format!("{mode:03o}"))
                && !record.contains("fixture-value")
                && !record.contains("FIXTURE_KEY"),
            format!("the correction must take {mode:03o} to {after:03o} ({}), keep the content and record no key or value", action.as_str()),
        )?;
    }
    set_mode(&env, 0o600)?;
    std::fs::remove_file(&env).map_err(|e| Fail::new("OSError", e.to_string()))?;
    req(
        efm::narrow(&ws).action == NarrowAction::Absent && !env.exists(),
        "an absent envs/.env must be recorded absent and never created",
    )?;
    let elsewhere = td.path().join("elsewhere.env");
    write(&elsewhere, secret)?;
    set_mode(&elsewhere, 0o664)?;
    std::os::unix::fs::symlink(&elsewhere, &env)
        .map_err(|e| Fail::new("OSError", e.to_string()))?;
    let linked = efm::narrow(&ws);
    let target_mode = std::fs::metadata(&elsewhere)
        .map(|m| m.permissions().mode() & 0o7777)
        .unwrap_or(0);
    req(
        linked.action == NarrowAction::Unknown && target_mode == 0o664,
        "a symbolic link must be unknown and never followed (its target keeps its mode)",
    )?;
    std::fs::remove_file(&env).map_err(|e| Fail::new("OSError", e.to_string()))?;

    // ④ the one correction serves the main (scan_node --narrow-env-mode, the workspace of its launcher) and every sub (the equip
    //    tool's --narrow-env-mode); a sub workspace both topologies share (node_role_contract sub_workspace_shared = shared) is
    //    corrected once, in a2a-agent mode, for both.
    write(&env, secret)?;
    set_mode(&env, 0o664)?;
    let owner = ws
        .join("skills/terraforming_node/scripts")
        .join("scan_node.sh");
    let (answer, code) = sweep_stop::scan_node_cli::narrow_env_mode(Some(&owner));
    let line = answer.unwrap_or_default();
    req(
        code == 0
            && line.contains("\"before\": \"664\"")
            && line.contains("\"after\": \"600\"")
            && line.contains("\"action\": \"narrowed\"")
            && !line.contains("fixture-value"),
        "the main's scan_node --narrow-env-mode must narrow its own workspace's envs/.env through the same correction",
    )?;
    let sub_record = |shared: Option<&str>| -> R<(Value, bool)> {
        set_mode(&env, 0o664)?;
        Ok(terraforming_runtime::check_sub_hint_equip::narrow_env_record(&ws, shared))
    };
    let (shared, acted) = sub_record(Some("shared"))?;
    req(
        acted
            && shared["before"] == "664"
            && shared["after"] == "600"
            && shared["covers_source"] == "relayed:sub_workspace_shared=shared"
            && shared["covers_topologies"] == json!(["single", "multi"])
            && !shared.to_string().contains("fixture-value"),
        "the sub's equip tool must narrow its envs/.env through the same correction and, for a shared sub workspace, cover both topologies",
    )?;
    let (distinct, _) = sub_record(Some("distinct"))?;
    let (unrelayed, _) = sub_record(None)?;
    req(
        distinct["covers_topologies"] == json!(["single"])
            && unrelayed["covers_topologies"] == json!(["single"])
            && unrelayed["covers_source"] == "not-relayed",
        "a sub correction covers the multi topology only when the main's verdict sub_workspace_shared = shared is relayed",
    )?;
    let manifest = |work_dir: &str| {
        agent_runtime_support::serde_json::from_str(&format!(
            "{{\"nodes\": [{{\"node_id\": \"main-1\", \"role\": \"main\", \"work_dir\": \"/m\"}}, {{\"node_id\": \"sub-1\", \"role\": \"sub\", \"work_dir\": \"{work_dir}\"}}]}}"
        )).map_err(|error| Fail::new("ValueError", error.to_string()))
    };
    let (single, multi_same, multi_other) = (
        manifest("/w/sub")?,
        manifest("/w/sub")?,
        manifest("/w/other")?,
    );
    let verdict = |a, b| role_contract::sub_workspace_shared(a, b).value;
    req(
        verdict(Some(&single), Some(&multi_same)) == "shared"
            && verdict(Some(&single), Some(&multi_other)) == "distinct"
            && verdict(Some(&single), None) == "unknown",
        "node_role_contract sub_workspace_shared must be shared only when both topologies name one sub workspace",
    )?;

    // ⑤ the main sync only observes and records the sub's mode on every delivery: the lstat probe right after the checksum
    //    verification of B1, never blocking and never correcting; the probe is the sync's only reference to the file.
    let observe = extract_bash_function(&sync, "observe_sub_env_mode")?;
    req(
        observe.contains("sub_run \"$ENV_MODE_PROBE\"") && ["chmod", "exit", "return", "cat ", "source"].iter().all(|b| !observe.contains(b)),
        "the main sync must only observe and record the sub's envs/.env mode (no chmod, never blocking)",
    )?;
    let probe: Vec<&str> = sync_lines
        .iter()
        .copied()
        .filter(|l| l.starts_with("ENV_MODE_PROBE="))
        .collect();
    req(
        probe.len() == 1
            && probe[0].contains("stat -c \"%F|%a\" -- envs/.env")
            && ["cat ", "grep", "chmod", "source", ". envs"]
                .iter()
                .all(|b| !probe[0].contains(b)),
        "the sub's envs/.env probe must be an lstat of the file and nothing else",
    )?;
    let call = sync_lines
        .iter()
        .position(|l| l.trim() == "observe_sub_env_mode \"$t\"");
    req(
        count(&sync, "observe_sub_env_mode \"$t\"") == 1
            && call.is_some_and(|i| {
                sync_lines[..i].iter().rev().find(|l| !l.trim_start().starts_with('#')).is_some_and(|l| l.contains("verify_checksums \"$t\""))
            }),
        "the sub's envs/.env mode must be observed once per B1 target, right after the delivery's checksum verification",
    )?;
    let names_file = re(r"envs/\.env(?![.\w])");
    let naming: Vec<&str> = sync_lines
        .iter()
        .copied()
        .filter(|l| !l.trim_start().starts_with('#') && names_file.is_match(l).unwrap_or(true))
        .collect();
    req(
        naming.len() == 1 && naming[0].starts_with("ENV_MODE_PROBE="),
        "the main sync must never read or correct a sub's envs/.env (the probe is its only reference to the file)",
    )
}

/// ENV_SECRET_KEY_LEDGER C3: GITHUB_TOKEN authenticates only the hint tag push and its remote query; a branch push (the
/// closing-sequence push_branches, the hint-branch guide push) runs on main over an ssh key only.
#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_ENV_SECRET_KEY_LEDGER_C3() -> R {
    // ① the publisher reads the PAT only for an https push address, and no source of it pushes a branch.
    let git_src = read(HINT_GIT_RS)?;
    let reads = index(&git_src, "std::env::var(TOKEN_KEY)")?;
    req(
        git_src.find("if https {").is_some_and(|at| at < reads) && count(&git_src, "TOKEN_ENV_FILE_REL))") == 1,
        "the PAT (GITHUB_TOKEN) must be read only for an https transport (git.rs)",
    )?;
    let pushes: Vec<String> = engine_sources()?
        .into_iter()
        .filter(|(_, src)| src.contains("\"push\","))
        .map(|(rel, _)| rel)
        .collect();
    req(
        pushes == [s(HINT_TAG_RS)] && read(HINT_TAG_RS)?.contains("format!(\"refs/tags/{}\", draft.tag)"),
        "the publisher's only push must be the tag push",
    )?;

    let td = TempDir::new("k1-c3-")?;
    let tmp = td.path();
    let repo = tmp.join("checkout");
    mkdirs(&repo)?;
    git_ok(&repo, &["init", "-q"])?;
    let (https, http, scp, ssh) = (
        "https://example.invalid/o/r.git",
        "http://example.invalid/o/r.git",
        "git@example.invalid:o/r.git",
        "ssh://git@example.invalid/o/r.git",
    );
    git_ok(&repo, &["remote", "add", "push-https", scp])?;
    git_ok(&repo, &["config", "remote.push-https.pushurl", https])?;
    git_ok(&repo, &["remote", "add", "ssh-only", ssh])?;
    let local = tmp.join("bare.git").display().to_string();

    // ② the closing-sequence push_branches refuses a declared http(s) push address (pushurl, else url, else the argument) and
    //    passes an ssh, scp-like or local one -- its judgement in process, over the same fixture checkout.
    use upstream_runtime_main::push_branches as pb;
    let checkout = repo.display().to_string();
    let pushes_refused = |remote: &str| pb::refuses_http_push_address(&checkout, remote);
    git_ok(&repo, &["remote", "add", "url-http", http])?;
    req(
        pb::HTTPS_REFUSED == "BRANCH_PUSH_HTTPS_REFUSED" && [https, http, "push-https", "url-http"].iter().all(|r| pushes_refused(r)),
        "push_branches must refuse every branch when a declared push address is http(s) (BRANCH_PUSH_HTTPS_REFUSED)",
    )?;
    req(
        [scp, ssh, "ssh-only", local.as_str()]
            .iter()
            .all(|r| !pushes_refused(r)),
        "push_branches must pass an ssh, scp-like or local push address",
    )
}
