//! `inline_json` — the small JSON readers that the entry-point shells (`sync_branches.sh`, `sync_to_sub.sh`,
//! `multinode_serve_smoke.sh`, `single_serve_down.sh`) used to run as inline `python3 -c` / `python3 - <<PY`.
//! Each subcommand keeps the stdout bytes and exit status of the heredoc it replaced (failure → the same fallback text).
//! Delivered to the sub by the main node like `sub_runner`; no Python and no cargo is needed where it runs.
use agent_runtime_support::{json, json::wire, serde_json::json};
use std::io::{Read, Write};
use std::process::ExitCode;

#[path = "inline_json/c22_rollout.rs"]
mod c22_rollout;


use upstream_runtime::shell_json::{strip, Field, ShellJson};

fn worker_docker_policy(args: &[String]) -> Result<(), String> {
    use agent_runtime_support::{serde_json::Value, yaml};
    use role_contract::build_method::{BuildMethod, ManifestPolicy};

    let [repo, endpoint, work_dir] = args else {
        return Err("usage: inline_json worker-docker-policy REPO USER@HOST WORK_DIR".into());
    };
    let (user, host) = endpoint.split_once('@').ok_or("invalid worker endpoint")?;
    let manifest = role_contract::manifest_path_for(std::path::Path::new(repo), "multi");
    let main = std::fs::read(&manifest).map_err(|e| format!("main manifest: {e}"))?;
    let main = yaml::from_slice(&main).map_err(|e| format!("main manifest: {e}"))?;
    const LIMIT: u64 = 1024 * 1024;
    let mut bytes = Vec::new();
    std::io::stdin()
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err("worker manifest exceeds the preflight read limit".into());
    }
    let worker = yaml::from_slice(&bytes).map_err(|e| format!("worker manifest: {e}"))?;
    let topology = Value::from("multi");
    let sub_role = Value::from("sub");
    let worker_rank = |doc: &Value| {
        let nodes = doc.get("nodes")?;
        let rank = role_contract::resolve_rank(&topology, nodes, &sub_role).ok()?;
        let rank = rank.value.as_u64()? as usize;
        let row = nodes.get(rank)?;
        (row.get("host").and_then(Value::as_str) == Some(host)
            && row.get("ssh_user").is_none_or(|v| v.as_str() == Some(user))
            && row.get("work_dir").is_none_or(|v| {
                v.as_str()
                    .is_some_and(|p| p.trim_end_matches('/') == work_dir.trim_end_matches('/'))
            }))
        .then_some(rank)
    };
    let rank =
        worker_rank(&main).ok_or("selected endpoint does not match main manifest nodes[sub]")?;
    if worker.get("self_role").and_then(Value::as_str) != Some("sub")
        || worker_rank(&worker) != Some(rank)
    {
        return Err(
            "worker manifest identity does not match the selected multi rank and endpoint".into(),
        );
    }
    ManifestPolicy::from_manifest(&worker, "multi")
        .and_then(|policy| policy.resolve(Some(BuildMethod::Docker), None))
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn emit(text: &str) {
    let mut o = std::io::stdout();
    let _ = o.write_all(text.as_bytes());
    let _ = o.flush();
}

fn cmd_allowed() -> i32 {
    let mut bytes = Vec::new();
    let ok = std::io::stdin().read_to_end(&mut bytes).is_ok()
        && matches!(
            wire::from_stdin(&bytes),
            Ok(doc) if matches!(doc.root().kind(), wire::Kind::Object(fields)
                if fields.get("allowed").is_some_and(|value| matches!(value.kind(), wire::Kind::Bool(true))))
        );
    emit(if ok { "true\n" } else { "false\n" });
    0
}

fn gate_unreadable(action: &str, code: &str, msg: &str, mode: Option<&str>) {
    let report = json!({
        "action": action,
        "allowed": false,
        "authorization_state": null,
        "exit_code": 2,
        "identity": null,
        "messages": { (code): msg },
        "mode": mode,
        "reason_codes": [code],
        "schema_version": 1,
        "task_class": null,
    });
    emit(&format!("{}\n", json::pretty(&report)));
}

fn cmd_gate_unreadable_branches(a: &[String]) -> i32 {
    if a.len() != 3 {
        eprintln!("usage: inline_json gate-unreadable-branches MODE MANIFEST EXIT");
        return 2;
    }
    let mode = if a[0] == "experimental" || a[0] == "promotion" { Some(a[0].as_str()) } else { None };
    let msg = format!("completion_gate.sh authorize (exit={}) did not produce parseable JSON stdout", a[2]);
    gate_unreadable("sync_branches", "SYNC_BRANCHES_GATE_OUTPUT_UNREADABLE", &msg, mode);
    0
}

fn cmd_gate_unreadable_sub() -> i32 {
    gate_unreadable("sync_to_sub", "SYNC_TO_SUB_GATE_OUTPUT_UNREADABLE", "completion gate produced no parseable JSON", None);
    0
}

fn truthy(field: Option<Field<'_>>) -> Option<Field<'_>> {
    field.filter(|field| field.truthy())
}

fn or_str(field: Option<Field<'_>>, default: &str) -> Option<String> {
    match truthy(field) {
        Some(field) => field.string().map(|text| text.into_owned()),
        None => Some(default.to_owned()),
    }
}

fn join_strs(field: Field<'_>) -> Option<String> {
    if let Some(items) = field.array() {
        let parts = items
            .map(|item| item.is_string().then(|| item.display()))
            .collect::<Option<Vec<_>>>()?;
        return Some(parts.join(","));
    }
    let text = field.string()?;
    Some(text.chars().map(String::from).collect::<Vec<_>>().join(","))
}

fn cmd_divergence_summary() -> i32 {
    let Some(report) = ShellJson::stdin() else {
        emit("unreadable\t-\t-\t-\n");
        return 0;
    };
    let line = (|| {
        let root = report.root();
        if !root.truthy() {
            return Some("unknown\t-\t-\t-\t0".to_owned());
        }
        let status = or_str(root.member("status")?, "unknown")?;
        let basis = or_str(root.member("basis")?, "-")?;
        let base = or_str(root.member("base")?, "-")?;
        let base: String = base.chars().take(12).collect();
        let sync_status = match truthy(root.member("sync_point")?) {
            Some(point) => or_str(point.member("status")?, "-")?,
            None => "-".to_owned(),
        };
        let absorbed = match truthy(root.member("absorbed")?) {
            Some(field) => field.item_count()?,
            None => 0,
        };
        Some(format!(
            "{status}\t{basis}\t{base}\t{sync_status}\t{absorbed}"
        ))
    })();
    emit(&format!(
        "{}\n",
        line.as_deref().unwrap_or("unreadable\t-\t-\t-\t0")
    ));
    0
}

fn cmd_parity_summary() -> i32 {
    let line = (|| {
        let report = ShellJson::stdin()?;
        let root = report.root();
        let verdict = or_str(root.member("verdict")?, "-")?;
        let topology = or_str(root.member("topology")?, "-")?;
        let joined = |key| match truthy(root.member(key)?) {
            Some(field) => join_strs(field),
            None => Some(String::new()),
        };
        let codes = joined("reason_codes")?;
        let codes = if codes.is_empty() { "-" } else { &codes };
        let judged = joined("legs_judged")?;
        let checked = root
            .member("legs_checked")?
            .map_or_else(|| "None".to_owned(), Field::display);
        let mut out = format!("{verdict}\t{topology}\t{codes}\t{judged}({checked}/4)\n");
        if let Some(reasons) = truthy(root.member("reasons")?) {
            for reason in reasons.array()? {
                out.push_str(&reason.display());
                out.push('\n');
            }
        }
        Some(out)
    })();
    if let Some(line) = line {
        emit(&line);
        0
    } else {
        1
    }
}

fn cmd_delivery_source() -> i32 {
    let source = (|| {
        let report = ShellJson::stdin()?;
        let plane = truthy(report.root().member("delivery_plane")?)?;
        Some(truthy(plane.member("source")?)?.display())
    })();
    emit(&format!("{}\n", source.as_deref().unwrap_or("unknown")));
    0
}

fn cmd_propagation_fields() -> i32 {
    let Some(report) = ShellJson::stdin() else {
        return 0;
    };
    let Some(scope) = report.root().member("propagation_scope") else {
        return 1;
    };
    let Some(scope) = truthy(scope) else { return 0 };
    let line = (|| {
        let field = |key| Some(scope.member(key)??.string()?.into_owned());
        let planes = join_strs(scope.member("planes")??)?;
        let mut fields = vec![
            field("status")?,
            field("topology")?,
            field("node_id")?,
            field("ssh_host")?,
            field("work_dir")?,
            planes,
        ];
        if scope.member("c22_b_source_commit")?.is_some() {
            let commit = field("c22_b_source_commit")?;
            if !matches!(commit.len(), 40 | 64)
                || !commit
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            {
                return None;
            }
            fields.push(commit);
        }
        Some(fields.join("\t"))
    })();
    if let Some(line) = line {
        emit(&format!("{line}\n"));
    }
    0
}

fn read_response(args: &[String]) -> Option<ShellJson> {
    let bytes = std::fs::read(args.first()?).ok()?;
    ShellJson::file(&bytes).ok()
}

fn cmd_chat_verdict(a: &[String]) -> i32 {
    let line = (|| {
        let report = read_response(a)?;
        let choice = report.root().member("choices")??.array()?.next()?;
        let (content_len, reasoning_len) = match truthy(choice.member("message")?) {
            Some(message) => {
                let content = message.member("content")?;
                let reasoning =
                    truthy(message.member("reasoning")?).or(message.member("reasoning_content")?);
                (stripped_len(content)?, stripped_len(reasoning)?)
            }
            None => (0, 0),
        };
        let verdict = if content_len > 0 {
            "content"
        } else if reasoning_len > 0 {
            "reasoning-only"
        } else {
            "empty"
        };
        let finish = choice
            .member("finish_reason")?
            .map_or_else(|| "None".to_owned(), Field::display);
        Some(format!("{verdict} {content_len} {reasoning_len} {finish}"))
    })();
    emit(&format!(
        "{}\n",
        line.as_deref().unwrap_or("unparsable 0 0 none")
    ));
    0
}

fn stripped_len(value: Option<Field<'_>>) -> Option<usize> {
    value.map_or(Some(0), Field::stripped_len)
}

fn cmd_completions_len(a: &[String]) -> i32 {
    let len = (|| {
        let report = read_response(a)?;
        let choice = report.root().member("choices")??.array()?.next()?;
        stripped_len(choice.member("text")?)
    })();
    emit(&format!("{}\n", len.unwrap_or(0)));
    0
}

fn os_error_text(e: &std::io::Error, path: &str) -> String {
    let t = e.to_string();
    let base = t.split(" (os error").next().unwrap_or(&t).to_string();
    match e.raw_os_error() {
        Some(n) => format!("[Errno {n}] {base}: '{path}'"),
        None => base,
    }
}

fn cmd_campaign_budget(a: &[String]) -> i32 {
    if a.len() != 2 {
        eprintln!("usage: inline_json campaign-budget REPO KEY");
        return 2;
    }
    let (repo, key) = (&a[0], &a[1]);
    let Ok(raw) = std::fs::read(format!("{repo}/campaigns/ACTIVE")) else {
        return 0;
    };
    let Ok(camp) = std::str::from_utf8(&raw) else {
        return 1;
    };
    let normalized;
    let camp = if camp.contains('\r') {
        normalized = camp.replace("\r\n", "\n").replace('\r', "\n");
        normalized.as_str()
    } else {
        camp
    };
    let camp = strip(camp);
    if camp.is_empty() || camp == "_bootstrap" {
        return 0;
    }
    let path = format!("{repo}/campaigns/{camp}/campaign.yaml");
    let fail = |why: String| {
        eprintln!("[mn] ⚠ 활성 캠페인 선언을 읽지 못했다({path}: {why}) — 선언값 없이 진행(아래 게이트가 판정)");
        0
    };
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) => return fail(os_error_text(&e, &path)),
    };
    let doc = match ShellJson::file(&bytes) {
        Ok(doc) => doc,
        Err(error) => return fail(error.to_string()),
    };
    let Some(budgets) = doc.root().member("budgets") else {
        return 1;
    };
    if let Some(budgets) = truthy(budgets) {
        let Some(limit) = budgets.member(key) else {
            return 1;
        };
        if let Some(limit) = limit.and_then(Field::positive_integer) {
            emit(&format!("{limit}\n"));
        }
    }
    0
}

fn cmd_open_sessions(a: &[String]) -> i32 {
    let Some(node_dir) = a.first() else {
        eprintln!("usage: inline_json open-sessions NODE_DIR");
        return 2;
    };
    let dir = format!("{node_dir}/sessions");
    let mut names: Vec<std::ffi::OsString> = std::fs::read_dir(&dir)
        .map(|rd| rd.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default();
    use std::os::unix::ffi::OsStrExt;
    names.retain(|n| {
        let b = n.as_bytes();
        !b.starts_with(b".") && b.ends_with(b".json")
    });
    names.sort_by(|x, y| x.as_bytes().cmp(y.as_bytes()));
    for n in names {
        let path = std::path::Path::new(&dir).join(&n);
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let Ok(doc) = ShellJson::file(&bytes) else {
            continue;
        };
        let root = doc.root();
        let Some(stopped) = root.member("stopped_utc") else {
            return 1;
        };
        if stopped.is_none_or(Field::is_null) {
            match truthy(root.member("session_id").flatten()) {
                Some(id) => emit(&format!("{}\n", id.display())),
                None => {
                    let stem = n.as_bytes();
                    let stem = &stem[..stem.len() - 5];
                    let mut o = std::io::stdout();
                    let _ = o.write_all(stem);
                    let _ = o.write_all(b"\n");
                }
            }
        }
    }
    0
}

fn pad(s: &str, w: usize) -> String {
    let n = s.chars().count();
    if n >= w { s.to_string() } else { format!("{s}{}", " ".repeat(w - n)) }
}

/// `container_inventory.sh` body: env IMG_RAW / PS_RAW / REPO / TOPO / FILTER / FMT in, the text or JSON inventory out.
fn cmd_inventory() -> i32 {
    use std::collections::BTreeMap;
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    let (repo, topo, filt, fmt) = (env("REPO"), env("TOPO"), env("FILTER"), env("FMT"));
    let (img_raw, ps_raw) = (env("IMG_RAW"), env("PS_RAW"));
    let topos: Vec<&str> = if topo == "both" { vec!["single", "multi"] } else { vec![topo.as_str()] };
    let mut refs: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for t in &topos {
        let d = format!("{repo}/output/{t}/envs");
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        let mut names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        for name in names {
            if !name.starts_with(".env.") { continue; }
            let Ok(bytes) = std::fs::read(format!("{d}/{name}")) else { continue };
            for line in String::from_utf8_lossy(&bytes).split('\n') {
                if let Some(rest) = line.strip_prefix("IMAGE_TAG=") {
                    refs.entry(rest.trim().to_string()).or_default().push(format!("{t}/{name}"));
                    break;
                }
            }
        }
    }
    struct Img { r: String, iid: String, digest: Option<String>, created: String, size: String, by: Vec<String> }
    let mut images: Vec<Img> = Vec::new();
    for line in img_raw.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() != 5 { continue; }
        let (r, iid, digest, created, size) = (parts[0], parts[1], parts[2], parts[3], parts[4]);
        if !filt.is_empty() && !r.contains(&filt) { continue; }
        let mut by = refs.get(r).cloned().unwrap_or_default();
        by.sort();
        images.push(Img {
            r: r.into(), iid: iid.into(),
            digest: if digest == "<none>" || digest.is_empty() { None } else { Some(digest.into()) },
            created: created.into(), size: size.into(), by,
        });
    }
    images.sort_by(|a, b| a.r.cmp(&b.r));
    struct Run { name: String, image: String, status: String, ports: String, cand: bool }
    let mut running: Vec<Run> = Vec::new();
    for line in ps_raw.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() != 4 { continue; }
        let low = parts[0].to_lowercase();
        running.push(Run {
            name: parts[0].into(), image: parts[1].into(), status: parts[2].into(), ports: parts[3].into(),
            cand: low.contains("serv") || low.contains("vllm"),
        });
    }
    let have: std::collections::HashSet<&str> = images.iter().map(|i| i.r.as_str()).collect();
    let missing: Vec<(&String, &Vec<String>)> = refs.iter().filter(|(t, _)| !have.contains(t.as_str())).collect();

    if fmt == "json" {
        let images = images
            .iter()
            .map(|i| {
                json!({
                    "ref": i.r,
                    "image_id": i.iid,
                    "digest": i.digest,
                    "digest_note": if i.digest.is_none() { "local-build(no registry identity)" } else { "registry" },
                    "created": i.created,
                    "size_reported": i.size,
                    "size_note": "노드 간 비교 무효(storage driver 차이) — 신원은 digest 가 답한다",
                    "referenced_by": i.by,
                    "referenced": !i.by.is_empty(),
                })
            })
            .collect::<Vec<_>>();
        let running = running
            .iter()
            .map(|r| {
                json!({
                    "name": r.name,
                    "image": r.image,
                    "status": r.status,
                    "ports": r.ports,
                    "is_serve_candidate": r.cand,
                })
            })
            .collect::<Vec<_>>();
        let missing = missing
            .iter()
            .map(|(tag, sources)| json!({ "image_tag": tag, "referenced_by": sources }))
            .collect::<Vec<_>>();
        let report = json!({
            "schema_version": 1,
            "topologies": topos,
            "filter": filt,
            "images": images,
            "running": running,
            "referenced_but_absent": missing,
        });
        emit(&format!("{}\n", json::pretty(&report)));
        return 0;
    }
    let mut out = String::new();
    out.push_str(&format!("[inventory] 빌드된 이미지 (filter={filt})\n"));
    for e in &images {
        let mark = if e.by.is_empty() { "미참조" } else { "사용중" };
        out.push_str(&format!("  {} {}  {} {}\n", pad(&e.r, 52), e.iid, pad(mark, 8), e.created));
        if !e.by.is_empty() {
            out.push_str(&format!("      ← {}\n", e.by.join(", ")));
        }
    }
    if images.is_empty() { out.push_str("  (없음)\n"); }
    out.push_str("[inventory] 서빙 중 컨테이너\n");
    for c in &running {
        out.push_str(&format!("  {} {} {}\n", pad(&c.name, 46), pad(&c.image, 52), c.status));
    }
    if running.is_empty() { out.push_str("  (없음)\n"); }
    if !missing.is_empty() {
        out.push_str("[inventory] ⚠ envfile 이 가리키는데 이미지가 없다(기동 시 실패한다):\n");
        for (t, srcs) in &missing {
            out.push_str(&format!("  {} ← {}\n", pad(t, 52), srcs.join(", ")));
        }
    }
    out.push_str("[inventory] 크기는 싣지 않는다 — storage driver 가 다르면 같은 내용도 다른 값이 나온다(신원=digest).\n");
    emit(&out);
    0
}

fn main() -> ExitCode {
    let Ok(args) = std::env::args_os()
        .skip(1)
        .map(std::ffi::OsString::into_string)
        .collect::<Result<Vec<_>, _>>()
    else {
        eprintln!("inline_json: expected UTF-8 arguments");
        return ExitCode::from(2);
    };
    let rest = args.get(1..).unwrap_or(&[]);
    let code = match args.first().map(String::as_str) {
        Some("allowed") => cmd_allowed(),
        Some("gate-unreadable-branches") => cmd_gate_unreadable_branches(rest),
        Some("gate-unreadable-sub") => cmd_gate_unreadable_sub(),
        Some("divergence-summary") => cmd_divergence_summary(),
        Some("parity-summary") => cmd_parity_summary(),
        Some("delivery-source") => cmd_delivery_source(),
        Some("propagation-fields") => cmd_propagation_fields(),
        Some("chat-verdict") => cmd_chat_verdict(rest),
        Some("completions-len") => cmd_completions_len(rest),
        Some("campaign-budget") => cmd_campaign_budget(rest),
        Some("worker-docker-policy") => match worker_docker_policy(rest) {
            Ok(()) => 0,
            Err(reason) => {
                eprintln!("[mn] FAIL: worker Docker policy: {reason}");
                2
            }
        },
        Some("open-sessions") => cmd_open_sessions(rest),
        Some("inventory") => cmd_inventory(),
        Some("attestation-write") => upstream_runtime::mn_attest::attestation_write(rest),
        Some("serve-proof") => upstream_runtime::mn_attest::serve_proof(rest),
        Some("c22-rollout") => c22_rollout::run(rest),
        Some("c22-fresh-rollout") => c22_rollout::run_fresh(rest),
        _ => {
            eprintln!("usage: inline_json {{allowed|gate-unreadable-branches|gate-unreadable-sub|divergence-summary|parity-summary|delivery-source|propagation-fields|chat-verdict|completions-len|campaign-budget|worker-docker-policy|open-sessions|inventory|attestation-write|serve-proof|c22-rollout|c22-fresh-rollout}} ...");
            2
        }
    };
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}
