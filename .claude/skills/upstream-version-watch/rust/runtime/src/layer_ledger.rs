//! `layer_ledger.py` (non-self-test part): the branch-layer classification ledger and the common-layer sync point / divergence judge.
//!
//! Subcommands of the original: `common-layer`, `sync-point`, `divergence`, `validate`, `append`, `merge` (same arguments, same JSON on
//! stdout in the same key order, exit codes 0/2/5). Four new subcommands replace the inline Python of `closing_sequence.sh`:
//! `emit-skeleton` (the classification blank), `entry-id`, `evidence-rels`, `utc-to-kst`.
//! `--self-test` is ported (`layer_ledger_selftest.rs`). Usage and error lines keep argparse's shape; `-h` prints, on stderr, the
//! usage generated from the subcommand table `SUBCOMMANDS` that the parser reads.

use crate::shell_json::{Field, ShellJson};
use agent_runtime_support::json;
use agent_runtime_support::pyjson::{self, LoadError};
use agent_runtime_support::pyvalue::{PyDict, PyValue};
use agent_runtime_support::serde_json::{json, Value};
use fancy_regex::Regex;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

const LEDGER_REL: &str = ".claude/policies/branch_layer_ledger.json";
const SYNC_SCRIPT_REL: &str = ".claude/skills/upstream-version-watch/scripts/sync_branches.sh";
const VERDICTS_REPR: &str = "('common_promote', 'branch_only')";
const FILL_MARK: &str = "<FILL";
const MAX_LANDING_SCAN: usize = 400;
const EMPTY_TREE_FALLBACK: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// A Python exception that the original's `main` reports (or lets escape).
struct Exc {
    kind: String,
    msg: String,
}

impl Exc {
    fn new(kind: &str, msg: impl Into<String>) -> Self {
        Exc { kind: kind.to_string(), msg: msg.into() }
    }
}

fn os_exc(err: &std::io::Error, path: &str) -> Exc {
    let text = err.to_string();
    let desc = match text.rfind(" (os error") {
        Some(at) => text[..at].to_string(),
        None => text,
    };
    let code = err.raw_os_error().unwrap_or(0);
    let kind = match err.kind() {
        std::io::ErrorKind::NotFound => "FileNotFoundError",
        std::io::ErrorKind::PermissionDenied => "PermissionError",
        _ if code == 21 => "IsADirectoryError",
        _ => "OSError",
    };
    Exc::new(kind, format!("[Errno {code}] {desc}: '{path}'"))
}

fn read_text(path: &Path) -> Result<String, Exc> {
    let bytes = std::fs::read(path).map_err(|error| os_exc(&error, &path.to_string_lossy()))?;
    let text = String::from_utf8(bytes).map_err(|error| {
        Exc::new(
            "UnicodeDecodeError",
            pyjson::utf8_error_text(error.as_bytes(), &error.utf8_error()),
        )
    })?;
    if text.contains('\r') {
        return Ok(text.replace("\r\n", "\n").replace('\r', "\n"));
    }
    Ok(text)
}

fn load_exc(err: &LoadError) -> Exc {
    let kind = match err {
        LoadError::Decode { .. } => "JSONDecodeError",
        LoadError::IntegerTooLong { .. } => "ValueError",
        LoadError::Encoding(_) => "UnicodeDecodeError",
        LoadError::TooDeep { .. } => "RecursionError",
    };
    Exc::new(kind, err.to_string())
}

// ---------------------------------------------------------------- value helpers

fn s(t: &str) -> PyValue {
    PyValue::str(t)
}

fn n(i: usize) -> PyValue {
    PyValue::int(i as i64)
}

fn obj(items: Vec<(&str, PyValue)>) -> PyValue {
    let mut d = PyDict::new();
    for (k, v) in items {
        d.set(k, v);
    }
    PyValue::Dict(d)
}

fn str_list(items: &[String]) -> PyValue {
    PyValue::List(items.iter().map(|x| s(x)).collect())
}

fn dget<'a>(v: &'a PyValue, key: &str) -> Option<&'a PyValue> {
    match v.peel() {
        PyValue::Dict(d) => d.get(key),
        _ => None,
    }
}

fn dstr(v: &PyValue, key: &str) -> Option<String> {
    match dget(v, key).map(|x| x.peel()) {
        Some(PyValue::Str(t)) => t.to_utf8(),
        _ => None,
    }
}

fn text_of(v: &PyValue) -> String {
    v.display_text().to_utf8().unwrap_or_default()
}

/// Python `==` on JSON values: dicts compare without regard to key order.
fn jeq(a: &PyValue, b: &PyValue) -> bool {
    match (a.peel(), b.peel()) {
        (PyValue::Dict(x), PyValue::Dict(y)) => {
            x.len() == y.len()
                && x.iter().all(|(k, v)| match k.to_utf8().and_then(|key| y.get(&key)) {
                    Some(w) => jeq(v, w),
                    None => false,
                })
        }
        (PyValue::List(x), PyValue::List(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| jeq(p, q)),
        (PyValue::Int(x), PyValue::Bool(y)) | (PyValue::Bool(y), PyValue::Int(x)) => x == &num_bigint::BigInt::from(*y as i64),
        (PyValue::Int(x), PyValue::Float(y)) | (PyValue::Float(y), PyValue::Int(x)) => {
            num_traits::ToPrimitive::to_f64(x).map(|f| f == *y).unwrap_or(false)
        }
        (x, y) => x == y,
    }
}

fn dumps(v: &PyValue) -> String {
    match v.dumps_pretty() {
        Ok(t) => t.to_utf8().unwrap_or_default(),
        Err(e) => format!("{e:?}"),
    }
}

fn is_zero_sha(t: &str) -> bool {
    !t.is_empty() && t.bytes().all(|b| b == b'0')
}

fn splitlines(t: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut it = t.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\n' => out.push(std::mem::take(&mut cur)),
            '\r' => {
                if it.peek() == Some(&'\n') {
                    it.next();
                }
                out.push(std::mem::take(&mut cur));
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn py_split_ws(t: &str) -> Vec<&str> {
    t.split_whitespace().collect()
}

fn short(t: &str, n: usize) -> String {
    t.chars().take(n).collect()
}

// ---------------------------------------------------------------- git

struct Out {
    code: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

impl Out {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
    fn err_text(&self) -> String {
        String::from_utf8_lossy(&self.stderr).trim().to_string()
    }
}

fn git<S: AsRef<str>>(repo: &Path, args: &[S]) -> Out {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(repo);
    for a in args {
        cmd.arg(a.as_ref());
    }
    match cmd.output() {
        Ok(o) => Out { code: o.status.code().unwrap_or(-1), stdout: o.stdout, stderr: o.stderr },
        Err(e) => Out { code: 127, stdout: Vec::new(), stderr: e.to_string().into_bytes() },
    }
}

fn sv(xs: &[&str]) -> Vec<String> {
    xs.iter().map(|x| x.to_string()).collect()
}

fn with_spec(head: &[&str], mid: &[&str], spec: &[String]) -> Vec<String> {
    let mut v = sv(head);
    v.extend(mid.iter().map(|x| x.to_string()));
    v.push("--".to_string());
    v.extend(spec.iter().cloned());
    v
}

// ---------------------------------------------------------------- sync script declarations

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("static pattern")
}

fn shell_array(src: &str, name: &str) -> Vec<String> {
    let pattern = format!(r"(?sm)^{}=\((.*?)^\)", fancy_regex::escape(name));
    let Ok(Some(c)) = re(&pattern).captures(src) else { return Vec::new() };
    let mut out = Vec::new();
    for line in splitlines(c.get(1).map(|m| m.as_str()).unwrap_or("")) {
        let line = line.split('#').next().unwrap_or("").trim().to_string();
        if !line.is_empty() {
            out.push(line);
        }
    }
    out
}

fn exclude_pathspecs(src: &str) -> Vec<String> {
    let any = matches!(re(r"(?s)PATHS\+=\((.*?)\)").find(src), Ok(Some(_)));
    if !any {
        return Vec::new();
    }
    let toks = re(r"':\(exclude\)[^']*'");
    toks.find_iter(src).filter_map(|m| m.ok()).map(|m| m.as_str().to_string()).collect()
}

fn docs_case_arms(src: &str) -> Vec<(Vec<String>, String)> {
    let arm = re(r"^\s*((?:docs/[^\s|)]+)(?:\|docs/[^\s|)]+)*)\)(.*)$");
    let lines = splitlines(src);
    let mut arms = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let Ok(Some(c)) = arm.captures(&lines[i]) else {
            i += 1;
            continue;
        };
        let mut body = vec![c.get(2).map(|m| m.as_str()).unwrap_or("").to_string()];
        let mut j = i;
        while !body.last().unwrap().contains(";;") && j + 1 < lines.len() {
            j += 1;
            body.push(lines[j].clone());
        }
        let pats = c.get(1).map(|m| m.as_str()).unwrap_or("").split('|').map(|x| x.to_string()).collect();
        arms.push((pats, body.join("\n")));
        i = j + 1;
    }
    arms
}

struct CommonLayer {
    include: Vec<String>,
    include_docs: Vec<String>,
    union_docs: Vec<String>,
    copy_only_docs: Vec<String>,
    exclude: Vec<String>,
    pathspec: Vec<String>,
    reach_pathspec: Vec<String>,
}

fn common_layer_data(repo: &Path) -> Result<CommonLayer, Exc> {
    let src = read_text(&repo.join(SYNC_SCRIPT_REL))?;
    let include = shell_array(&src, "ALLOWLIST");
    let arms = docs_case_arms(&src);
    let pick = |f: &dyn Fn(&str) -> bool| -> Vec<String> {
        arms.iter().filter(|(_, body)| f(body)).flat_map(|(pats, _)| pats.iter().cloned()).collect()
    };
    let copy_arms = pick(&|b| b.contains("PATHS+=(\"$f\")") && !b.contains("REPORT_ADD"));
    let union_arms = pick(&|b| b.contains("REPORT_ADD"));
    let mirror_arms = pick(&|b| b.contains("DELETE_PATHS+="));
    if include.is_empty() || copy_arms.is_empty() || union_arms.is_empty() || mirror_arms.is_empty() {
        let repr = |v: &Vec<String>| PyValue::List(v.iter().map(|x| s(x)).collect()).repr();
        return Err(Exc::new(
            "RuntimeError",
            format!(
                "{SYNC_SCRIPT_REL} 에서 공통층 선언을 읽지 못했다 (ALLOWLIST={} · 복사 arm={} · 합집합 arm={} · 미러 arm={})",
                include.len(),
                repr(&copy_arms),
                repr(&union_arms),
                repr(&mirror_arms)
            ),
        ));
    }
    let include_docs: Vec<String> = copy_arms.iter().filter(|p| mirror_arms.contains(p)).cloned().collect();
    let copy_only_docs: Vec<String> = copy_arms.iter().filter(|p| !mirror_arms.contains(p)).cloned().collect();
    let mut union_docs = union_arms.clone();
    union_docs.extend(copy_only_docs.iter().cloned());
    let exclude: Vec<String> = exclude_pathspecs(&src).iter().map(|t| t.trim_matches('\'').to_string()).collect();
    let mut pathspec = include.clone();
    pathspec.extend(include_docs.iter().cloned());
    pathspec.extend(exclude.iter().cloned());
    pathspec.extend(union_docs.iter().map(|p| format!(":(exclude){p}")));
    let mut reach = include.clone();
    reach.extend(include_docs.iter().cloned());
    reach.extend(copy_only_docs.iter().cloned());
    reach.extend(exclude.iter().cloned());
    reach.extend(union_arms.iter().map(|p| format!(":(exclude){p}")));
    Ok(CommonLayer { include, include_docs, union_docs, copy_only_docs, exclude, pathspec, reach_pathspec: reach })
}

fn common_layer(repo: &Path) -> Result<ShellJson, Exc> {
    let c = common_layer_data(repo)?;
    Ok(ShellJson::Native(json!({
        "include": c.include,
        "include_docs": c.include_docs,
        "union_docs": c.union_docs,
        "copy_only_docs": c.copy_only_docs,
        "exclude": c.exclude,
        "pathspec": c.pathspec,
        "reach_pathspec": c.reach_pathspec,
        "source": SYNC_SCRIPT_REL,
    })))
}

// ---------------------------------------------------------------- ledger read

fn parse_ledger_text(text: &str) -> Result<ShellJson, String> {
    ShellJson::text(text)
        .map_err(|error| format!("JSON 파싱 실패: {error}"))
        .and_then(open_records::validate_shape)
}

fn history_id(field: Option<Field<'_>>) -> ShellJson {
    match field {
        Some(Field::Native(value)) => ShellJson::Native(value.clone()),
        Some(Field::Historical(value)) => ShellJson::Historical(value.clone()),
        None => ShellJson::Native(Value::Null),
    }
}

fn report_array(items: Vec<ShellJson>) -> ShellJson {
    if items
        .iter()
        .all(|item| matches!(item, ShellJson::Native(_)))
    {
        ShellJson::Native(Value::Array(
            items
                .into_iter()
                .map(|item| match item {
                    ShellJson::Native(value) => value,
                    ShellJson::Historical(_) => unreachable!("native report items"),
                })
                .collect(),
        ))
    } else {
        ShellJson::Historical(PyValue::List(
            items.into_iter().map(ShellJson::into_historical).collect(),
        ))
    }
}

// Fixed report fields use native JSON. An open ledger ID can still require the
// historical writer, including its float spelling and lone-surrogate behavior.
fn report_with(
    mut report: Value,
    fields: impl IntoIterator<Item = (&'static str, ShellJson)>,
) -> ShellJson {
    let mut historical = Vec::new();
    for (key, field) in fields {
        match field {
            ShellJson::Native(value) => report[key] = value,
            ShellJson::Historical(value) => historical.push((key, value)),
        }
    }
    if historical.is_empty() {
        return ShellJson::Native(report);
    }
    let PyValue::Dict(mut report) = PyValue::from(report) else {
        unreachable!("report fields belong to an object");
    };
    for (key, value) in historical {
        report.set(key, value);
    }
    ShellJson::Historical(PyValue::Dict(report))
}

fn field<'a>(doc: &'a ShellJson, name: &str) -> Option<Field<'a>> {
    doc.root().member(name).flatten()
}

#[derive(Default)]
struct Ledgers {
    sources: Vec<Value>,
    entries: Vec<ShellJson>,
    conflicts: Vec<ShellJson>,
}

fn take(st: &mut Ledgers, label: &str, text: Option<&str>, status_if_none: &str, detail: &str) {
    use open_records::{entry_id, rows, same};

    let Some(text) = text else {
        let mut row = json!({"source": label, "status": status_if_none, "entries": 0});
        if !detail.is_empty() {
            row["detail"] = json!(detail);
        }
        st.sources.push(row);
        return;
    };
    match parse_ledger_text(text) {
        Err(why) => st
            .sources
            .push(json!({"source": label, "status": "unreadable", "detail": why})),
        Ok(doc) => {
            let entries = rows(&doc);
            st.sources
                .push(json!({"source": label, "status": "ok", "entries": entries.len()}));
            for entry in entries {
                let id = entry_id(&entry);
                if let Some(prior) = st.entries.iter().find(|prior| same(entry_id(prior), id)) {
                    if !same(Some(prior.root()), Some(entry.root()))
                        && !st
                            .conflicts
                            .iter()
                            .any(|other| same(Some(other.root()), id))
                    {
                        st.conflicts.push(history_id(id));
                    }
                    continue;
                }
                st.entries.push(entry);
            }
        }
    }
}

fn read_ledgers(repo: &Path, refs: &[String]) -> Ledgers {
    let mut st = Ledgers::default();
    let path = repo.join(LEDGER_REL);
    if path.is_file() {
        match read_text(&path) {
            Err(error) => st.sources.push(json!({
                "source": "worktree",
                "status": "unreadable",
                "detail": error.msg,
            })),
            Ok(text) => take(&mut st, "worktree", Some(&text), "absent", ""),
        }
    } else {
        take(&mut st, "worktree", None, "absent", "");
    }
    for r in refs {
        let label = format!("ref:{r}");
        if git(repo, &["rev-parse", "--verify", "--quiet", &format!("{r}^{{commit}}")]).code != 0 {
            take(&mut st, &label, None, "ref-unresolved", "ref 를 커밋으로 풀 수 없다");
            continue;
        }
        let out = git(repo, &["show", &format!("{r}:{LEDGER_REL}")]);
        let text = (out.code == 0).then(|| out.text());
        take(&mut st, &label, text.as_deref(), "absent", "");
    }
    st.entries.sort_by_cached_key(open_records::ordered_key);
    st
}

// ---------------------------------------------------------------- sync point

fn empty_tree(repo: &Path) -> String {
    let out = git(repo, &["hash-object", "-t", "tree", "/dev/null"]);
    if out.code == 0 {
        out.text().trim().to_string()
    } else {
        EMPTY_TREE_FALLBACK.to_string()
    }
}

#[derive(Default)]
struct TreeChanges {
    empty: Option<String>,
    by_commit: HashMap<String, Option<Rc<[u8]>>>,
}

impl TreeChanges {
    fn for_commit(&mut self, repo: &Path, commit: &str, spec: &[String]) -> Option<Rc<[u8]>> {
        if let Some(changes) = self.by_commit.get(commit) {
            return changes.clone();
        }
        let empty = self.empty.get_or_insert_with(|| empty_tree(repo));
        let out = git(
            repo,
            &with_spec(
                &["diff", "--raw", "-z", "--no-abbrev", "--no-renames"],
                &[empty, commit],
                spec,
            ),
        );
        let changes: Option<Rc<[u8]>> = (out.code == 0).then(|| out.stdout.into());
        self.by_commit.insert(commit.to_owned(), changes.clone());
        changes
    }
}

fn find_landing(
    repo: &Path,
    spec: &[String],
    departure: &str,
    dep_commit: &str,
    target: &str,
    changes: &mut TreeChanges,
) -> Option<(String, String)> {
    if git(repo, &["rev-parse", "--verify", "--quiet", &format!("{dep_commit}^{{commit}}")]).code != 0 {
        return None;
    }
    let mut line: Vec<String> = py_split_ws(&git(repo, &["rev-list", "--ancestry-path", &format!("{dep_commit}..{departure}")]).text())
        .iter()
        .map(|x| x.to_string())
        .collect();
    line.push(git(repo, &["rev-parse", &format!("{dep_commit}^{{commit}}")]).text().trim().to_string());
    let mut departure_rank = BTreeMap::new();
    for (rank, sha) in line.iter().enumerate() {
        if let Some(raw) = changes.for_commit(repo, sha, spec) {
            departure_rank.entry(raw).or_insert((rank, sha));
        }
    }
    let mut best: Option<(usize, String, String)> = None;
    let listing = git(repo, &["rev-list", &format!("--max-count={MAX_LANDING_SCAN}"), target]).text();
    for sha in py_split_ws(&listing) {
        let Some(raw) = changes.for_commit(repo, sha, spec) else {
            continue;
        };
        let Some((rank, dep_sha)) = departure_rank.get(&raw) else {
            continue;
        };
        if best.as_ref().map(|b| *rank < b.0).unwrap_or(true) {
            best = Some((*rank, (*dep_sha).clone(), sha.to_string()));
            if *rank == 0 {
                break;
            }
        }
    }
    best.map(|b| (b.1, b.2))
}

fn sync_point(
    repo: &Path,
    branch: &str,
    counterpart: Option<&str>,
    refs: &[String],
) -> Result<ShellJson, Exc> {
    let led = read_ledgers(repo, refs);
    let base = |extra: Value| {
        let Value::Object(extra) = extra else {
            unreachable!("sync point report is an object");
        };
        let mut report = json!({"sources": led.sources});
        report.as_object_mut().expect("report object").extend(extra);
        report
    };
    if !led.conflicts.is_empty() {
        return Ok(report_with(
            base(json!({
                "status": "ledger-conflict",
                "commit": null,
                "conflicts": null,
                "detail": "같은 entry_id 가 원장 출처마다 다른 내용이다 -- append-only 가 깨졌다. 어느 쪽도 고르지 않는다",
            })),
            [("conflicts", report_array(led.conflicts))],
        ));
    }
    let bad: Vec<String> = led
        .sources
        .iter()
        .filter(|row| {
            matches!(
                row["status"].as_str(),
                Some("unreadable" | "ref-unresolved")
            )
        })
        .map(|row| {
            format!(
                "{}={}({})",
                row["source"].as_str().unwrap_or_default(),
                row["status"].as_str().unwrap_or_default(),
                row["detail"].as_str().unwrap_or_default()
            )
        })
        .collect();
    if !bad.is_empty() {
        return Ok(ShellJson::Native(base(json!({
            "status": "ledger-unreadable",
            "commit": null,
            "detail": format!("원장을 읽지 못했다 -- 빈 원장으로 접지 않는다: {}", bad.join("; ")),
        }))));
    }
    if led.entries.is_empty() {
        return Ok(ShellJson::Native(base(json!({
            "status": "empty-ledger",
            "commit": null,
            "detail": "원장에 항목이 없다 -- 첫 동기화(부트스트랩)다",
        }))));
    }
    let spec = common_layer_data(repo)?.pathspec;
    let mut changes = TreeChanges::default();
    let mut searched = Vec::new();
    for entry in led.entries.iter().rev() {
        let id = || history_id(open_records::entry_id(entry));
        let search_row = |result: &str| {
            report_with(
                json!({"entry_id": null, "result": result}),
                [("entry_id", id())],
            )
        };
        let dep = field(entry, "departure").filter(|value| value.truthy());
        let commit = field(entry, "departure_commit").filter(|value| value.truthy());
        let (Some(dep), Some(commit)) = (dep, commit) else {
            searched.push(search_row("출발 필드 결손 -- 건너뜀"));
            continue;
        };
        let dep = open_records::display(dep);
        let dc = open_records::display(commit);
        if branch != dep && counterpart.is_some() && Some(dep.as_str()) != counterpart {
            searched.push(search_row(&format!("다른 브랜치 쌍({dep}) -- 건너뜀")));
            continue;
        }
        if branch == dep && counterpart.is_none() {
            return Ok(report_with(
                base(json!({
                    "status": "departure",
                    "commit": dc,
                    "entry_id": null,
                    "landing_verified": false,
                    "detail": "출발 브랜치이고 --counterpart 가 없어 착지를 확인하지 않았다 -- 기록된 출발 커밋이다",
                })),
                [("entry_id", id())],
            ));
        }
        let target = if branch == dep {
            counterpart.unwrap()
        } else {
            branch
        };
        let Some((landed_dep, landed_target)) =
            find_landing(repo, &spec, &dep, &dc, target, &mut changes)
        else {
            searched.push(search_row(&format!(
                "{target} 에 착지 흔적(공통층 트리 동치) 없음"
            )));
            continue;
        };
        let drift =
            changes.for_commit(repo, &dc, &spec) != changes.for_commit(repo, &landed_dep, &spec);
        let (status, commit, cp_commit) = if branch == dep {
            ("departure-landed", &landed_dep, &landed_target)
        } else {
            ("converged", &landed_target, &landed_dep)
        };
        let mut report = base(json!({
            "entry_id": null,
            "recorded_departure_commit": dc,
            "landed_departure_commit": landed_dep,
            "landing_commit": landed_target,
            "counterpart_commit": cp_commit,
            "departure_drift": drift,
            "landing_verified": true,
            "skipped": null,
        }));
        if drift {
            report["drift_note"] = json!("원장 기록 커밋과 실제로 내려앉은 출발 트리가 다르다 -- 같은 분류표로 재실행한 회차다(과거 항목은 고치지 않는다 · append-only)");
        }
        report["status"] = json!(status);
        report["commit"] = json!(commit);
        return Ok(report_with(
            report,
            [("entry_id", id()), ("skipped", report_array(searched))],
        ));
    }
    Ok(report_with(
        base(json!({
            "status": "unresolved",
            "commit": null,
            "searched": null,
            "detail": "원장 항목 중 어느 것도 이 브랜치 쌍에 내려앉은 흔적(공통층 트리 동치)을 찾지 못했다 -- 모든 회차가 중단됐거나 이력이 다시 쓰였다",
        })),
        [("searched", report_array(searched))],
    ))
}

// ---------------------------------------------------------------- divergence

fn parse_raw_z(text: &str) -> Vec<(String, String, String)> {
    let tokens: Vec<&str> = text.split('\0').collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let tok = tokens[i].trim_start_matches('\n');
        if tok.starts_with(':') && i + 1 < tokens.len() {
            let meta = py_split_ws(&tok[1..]);
            if meta.len() >= 5 {
                out.push((meta[2].to_string(), meta[3].to_string(), tokens[i + 1].to_string()));
            }
            i += 2;
            continue;
        }
        i += 1;
    }
    out
}

struct Hist {
    new: HashMap<String, i64>,
    old: HashSet<String>,
    deleted: Option<i64>,
}

fn history(repo: &Path, rev: &str, paths: &[String]) -> Option<HashMap<String, Hist>> {
    if paths.is_empty() {
        return Some(HashMap::new());
    }
    let lit: Vec<String> = paths.iter().map(|p| format!(":(literal){p}")).collect();
    let out = git(
        repo,
        &with_spec(&["log", "--topo-order", "--format=%x01", "--raw", "-z", "--no-abbrev", "--no-renames", "-m"], &[rev], &lit),
    );
    if out.code != 0 {
        return None;
    }
    let text = out.text();
    let mut res: HashMap<String, Hist> = HashMap::new();
    let mut idx: i64 = -1;
    let tokens: Vec<&str> = text.split('\0').collect();
    let mut i = 0;
    while i < tokens.len() {
        let tok = tokens[i].trim_start_matches('\n');
        if tok.starts_with('\u{1}') {
            idx += 1;
            i += 1;
            continue;
        }
        if tok.starts_with(':') && i + 1 < tokens.len() {
            let meta = py_split_ws(&tok[1..]);
            if meta.len() >= 5 {
                let (old, new, path) = (meta[2], meta[3], tokens[i + 1]);
                let h = res.entry(path.to_string()).or_insert_with(|| Hist { new: HashMap::new(), old: HashSet::new(), deleted: None });
                if is_zero_sha(new) {
                    if h.deleted.is_none() {
                        h.deleted = Some(idx);
                    }
                } else {
                    h.new.entry(new.to_string()).or_insert(idx);
                }
                if !is_zero_sha(old) {
                    h.old.insert(old.to_string());
                }
            }
            i += 2;
            continue;
        }
        i += 1;
    }
    Some(res)
}

fn pending(repo: &Path, counterpart: &str, branch: &str, spec: &[String]) -> Option<BTreeMap<String, String>> {
    let out = git(repo, &with_spec(&["diff", "--raw", "-z", "--no-abbrev", "--no-renames"], &[counterpart, branch], spec));
    if out.code != 0 {
        return None;
    }
    Some(parse_raw_z(&out.text()).into_iter().map(|(_o, new, path)| (path, new)).collect())
}

fn unjudged(basis: &str, sp: ShellJson, detail: &str) -> ShellJson {
    report_with(
        json!({
            "status": "UNDETERMINED",
            "diverged": null,
            "basis": basis,
            "base": null,
            "files": [],
            "commits": [],
            "sync_point": null,
            "detail": detail,
        }),
        [("sync_point", sp)],
    )
}

fn blob_ancestry(
    repo: &Path,
    branch: &str,
    counterpart: &str,
    spec: &[String],
    sp: ShellJson,
) -> ShellJson {
    let Some(pend) = pending(repo, counterpart, branch, spec) else {
        return unjudged("blob-ancestry", sp, &format!("git diff {counterpart} {branch} 실패"));
    };
    let paths: Vec<String> = pend.keys().cloned().collect();
    let (cp_hist, tg_hist) = (history(repo, counterpart, &paths), history(repo, branch, &paths));
    let (Some(cp_hist), Some(tg_hist)) = (cp_hist, tg_hist) else {
        return unjudged("blob-ancestry", sp, "git log 실패(경로 이력을 읽지 못했다)");
    };
    let mut target_only: Vec<String> = Vec::new();
    let mut reasons: Vec<(String, String)> = Vec::new();
    for path in &paths {
        let blob = &pend[path];
        let Some(th) = tg_hist.get(path) else { continue };
        let ch = cp_hist.get(path);
        let deleted = is_zero_sha(blob);
        let mut here: Option<i64> = if deleted { ch.and_then(|c| c.deleted) } else { ch.and_then(|c| c.new.get(blob).copied()) };
        if !deleted && here.is_none() {
            if let Some(c) = ch {
                if c.old.contains(blob) {
                    here = Some(c.new.values().copied().max().unwrap_or(0) + 1);
                }
            }
        }
        let mut held: Vec<&String> = th.new.keys().collect();
        held.extend(th.old.iter());
        let mut newer: Vec<String> = Vec::new();
        if let (Some(h), Some(c)) = (here, ch) {
            let mut seen = HashSet::new();
            for b in held {
                if seen.insert(b.clone()) && c.new.get(b).copied().unwrap_or(h) < h {
                    newer.push(b.clone());
                }
            }
        }
        newer.sort();
        if here.is_none() || !newer.is_empty() {
            target_only.push(path.clone());
            let mut why = String::from(if deleted { "대상 삭제" } else { "대상 바이트" });
            if here.is_none() {
                why.push_str(" · 상대 이력에 없음");
            } else {
                why.push_str(&format!(" · 상대 이력의 더 새 판본({})을 든 뒤 옛 판본으로 되돌림", short(&newer[0], 12)));
            }
            reasons.push((path.clone(), why));
        }
    }
    let diverged = !target_only.is_empty();
    let sp_status = field(&sp, "status").and_then(Field::string);
    let sp_status = sp_status.as_deref().unwrap_or("None");
    let file_reasons: agent_runtime_support::serde_json::Map<_, _> = reasons
        .into_iter()
        .map(|(path, reason)| (path, json!(reason)))
        .collect();
    let mut report = json!({
        "status": if diverged { "diverged" } else { "clean" },
        "diverged": diverged,
        "basis": "blob-ancestry",
        "base": null,
        "files": target_only,
        "commits": [],
        "sync_point": null,
        "file_reasons": file_reasons,
        "detail": format!(
            "동기 지점이 없어({sp_status}) blob 조상으로 판정했다 -- {branch} 의 공통층 중 {counterpart} 과 다른 {}건 · 동기 지점이 없어 '언제부터' 를 모르는 약한 판정이다",
            paths.len()
        ),
    });
    if diverged {
        report["remediation"] = json!(format!(
            "{branch} 의 위 파일 변경은 {counterpart} 가 받지 않았다 -- 덮으면 사라진다. 보존할 변경이면 {counterpart} 로 먼저 옮기고(cherry-pick), 버릴 변경이면 사람이 {branch} 에서 되돌린 뒤 다시 동기화하라."
        ));
    }
    report_with(report, [("sync_point", sp)])
}

fn divergence(
    repo: &Path,
    branch: &str,
    since: Option<&str>,
    counterpart: Option<&str>,
    refs: &[String],
) -> Result<ShellJson, Exc> {
    let mut sp = ShellJson::Native(Value::Null);
    let mut base: Option<String> = since.map(|x| x.to_string()).filter(|x| !x.is_empty());
    let basis = if base.is_some() { "since" } else { "ledger-sync-point" };
    if base.is_none() {
        sp = sync_point(repo, branch, counterpart, refs)?;
        let status = field(&sp, "status").and_then(Field::string);
        if let Some(st @ ("ledger-conflict" | "ledger-unreadable")) = status.as_deref() {
            let detail = format!(
                "원장 무결성 결함({st}) -- 동기 지점을 정할 수 없어 판정하지 않는다. 원장을 고친 뒤(append-only 복원 · ref 확인) 다시 판정하라"
            );
            return Ok(unjudged("ledger-integrity", sp, &detail));
        }
        base = field(&sp, "commit")
            .and_then(Field::string)
            .filter(|x| !x.is_empty())
            .map(|x| x.into_owned());
    }
    let spec = common_layer_data(repo)?.pathspec;
    let Some(base) = base else {
        let Some(cp) = counterpart else {
            return Ok(report_with(
                json!({
                    "status": "no-sync-point",
                    "diverged": null,
                    "sync_point": null,
                    "detail": "동기 지점이 없고 --counterpart 가 없어 blob 조상 판정도 할 수 없다 (첫 실행이거나 중단된 동기화)",
                }),
                [("sync_point", sp)],
            ));
        };
        return Ok(blob_ancestry(repo, branch, cp, &spec, sp));
    };
    let clean = |absorbed: Vec<Value>, sp: ShellJson| {
        report_with(
            json!({
                "status": "clean",
                "diverged": false,
                "basis": basis,
                "base": base,
                "files": [],
                "commits": [],
                "absorbed": absorbed,
                "sync_point": null,
            }),
            [("sync_point", sp)],
        )
    };
    let quiet = git(repo, &with_spec(&["diff", "--quiet"], &[&base, branch], &spec));
    if quiet.code != 0 && quiet.code != 1 {
        let e = quiet.err_text();
        return Ok(unjudged(
            basis,
            sp,
            &format!("git diff {base} {branch} 실패: {}", short(&e, 300)),
        ));
    }
    if quiet.code == 0 {
        return Ok(clean(vec![], sp));
    }
    let names = git(repo, &with_spec(&["diff", "--name-only", "-z"], &[&base, branch], &spec)).text();
    let changed: Vec<String> = names.split('\0').filter(|x| !x.is_empty()).map(|x| x.to_string()).collect();
    let mut absorbed = Vec::new();
    let files: Vec<String>;
    match counterpart {
        None => files = changed,
        Some(cp) => {
            let Some(pend) = pending(repo, cp, branch, &spec) else {
                return Ok(unjudged(basis, sp, &format!("git diff {cp} {branch} 실패")));
            };
            let cp_base = field(&sp, "counterpart_commit")
                .and_then(Field::string)
                .filter(|x| !x.is_empty());
            let cand: Vec<(&String, &String)> = changed
                .iter()
                .filter_map(|p| pend.get(p).map(|b| (p, b)))
                .collect();
            let mut carried: HashSet<String> = HashSet::new();
            if let (false, Some(cb)) = (cand.is_empty(), cp_base.as_ref()) {
                let mut sorted: Vec<String> = cand.iter().map(|(p, _)| (*p).clone()).collect();
                sorted.sort();
                let Some(hist) = history(repo, &format!("{cb}..{cp}"), &sorted) else {
                    let detail = format!("git log {cb}..{cp} 실패");
                    return Ok(unjudged(basis, sp, &detail));
                };
                for (p, blob) in &cand {
                    if let Some(h) = hist.get(*p) {
                        let hit = if is_zero_sha(blob) { h.deleted.is_some() } else { h.new.contains_key(*blob) };
                        if hit {
                            carried.insert((*p).clone());
                        }
                    }
                }
            }
            files = changed.iter().filter(|p| pend.contains_key(*p) && !carried.contains(*p)).cloned().collect();
            for p in changed.iter().filter(|p| !files.contains(p)) {
                let why = if !pend.contains_key(p) {
                    "상대와 바이트 동일 -- 동기화가 바꿀 것이 없다"
                } else {
                    "동기 지점 이후 상대 계보에 같은 바이트가 들어왔다(옮겨졌다)"
                };
                absorbed.push(json!({"file": p, "why": why}));
            }
        }
    }
    if files.is_empty() {
        return Ok(clean(absorbed, sp));
    }
    let lit: Vec<String> = files.iter().map(|f| format!(":(literal){f}")).collect();
    let log = git(
        repo,
        &with_spec(&["log", "--oneline"], &[&format!("{base}..{branch}")], &lit),
    )
    .text();
    Ok(report_with(
        json!({
            "status": "diverged",
            "diverged": true,
            "basis": basis,
            "base": base,
            "files": files,
            "commits": splitlines(&log),
            "absorbed": absorbed,
            "sync_point": null,
            "remediation": "대상 브랜치의 공통층이 출발 브랜치가 받지 않은 변경을 들고 있다. 덮어쓰면 사라진다 -- 보존할 변경이면 위 커밋을 출발 브랜치로 먼저 옮기고(cherry-pick · 옮기면 이 판정이 흡수로 인식한다), 버릴 변경이면 사람이 대상 브랜치에서 되돌린 뒤 다시 동기화하라.",
        }),
        [("sync_point", sp)],
    ))
}

// ---------------------------------------------------------------- ledger write

#[path = "layer_ledger/open_records.rs"]
mod open_records;

fn fill_re() -> Regex {
    re(&format!(
        r"(?<!<){}(?::[^<>]*)?>(?!>)",
        fancy_regex::escape(FILL_MARK)
    ))
}

fn placeholder_paths(re: &Regex, value: Field<'_>, path: &str, out: &mut Vec<String>) {
    if let Some(text) = value.string() {
        if matches!(re.is_match(text.as_ref()), Ok(true)) {
            out.push(if path.is_empty() {
                "<root>".to_owned()
            } else {
                path.to_owned()
            });
        }
        return;
    }
    let child_path = |key: &str| {
        if path.is_empty() {
            key.to_owned()
        } else {
            format!("{path}.{key}")
        }
    };
    match value {
        Field::Native(Value::Object(fields)) => {
            for (key, value) in fields {
                placeholder_paths(re, Field::Native(value), &child_path(key), out);
            }
        }
        Field::Historical(PyValue::Dict(fields)) => {
            for (key, value) in fields.iter() {
                placeholder_paths(
                    re,
                    Field::Historical(value),
                    &child_path(&key.to_utf8().unwrap_or_default()),
                    out,
                );
            }
        }
        _ => {
            if let Some(items) = value.array() {
                for (i, item) in items.enumerate() {
                    placeholder_paths(re, item, &format!("{path}[{i}]"), out);
                }
            }
        }
    }
}

fn validate_entry(entry: Field<'_>) -> Vec<String> {
    if entry.member("entry_id").is_none() {
        return vec![format!(
            "항목이 객체가 아니다: {}",
            open_records::output_value(Some(entry)).type_name()
        )];
    }
    let mut problems = Vec::new();
    for key in [
        "entry_id",
        "utc",
        "departure",
        "departure_commit",
        "approved_by",
        "approved_utc",
        "classification",
    ] {
        if !entry.member(key).flatten().is_some_and(Field::truthy) {
            problems.push(format!("필수 필드 없음: {key}"));
        }
    }
    let mut holes = Vec::new();
    placeholder_paths(&fill_re(), entry, "", &mut holes);
    for path in holes {
        problems.push(format!(
            "자리표시자가 남아 있다({FILL_MARK}…>): {path} -- ③ 승인 전에 채워야 한다"
        ));
    }
    if let Some(rows) = entry.member("classification").flatten() {
        if let Some(items) = rows.array() {
            for row in items {
                validate_classification_row(row, &mut problems);
            }
        } else {
            // A malformed string or object was iterated by the original validator.
            let mut invalid_row = |field: PyValue| {
                problems.push(format!("분류 행이 객체가 아니다: {}", field.repr()))
            };
            match rows {
                Field::Native(Value::String(text)) => {
                    text.chars().for_each(|c| invalid_row(s(&c.to_string())))
                }
                Field::Historical(PyValue::Str(text)) => text
                    .code_points()
                    .iter()
                    .for_each(|c| invalid_row(s(&char::from_u32(*c).unwrap_or('?').to_string()))),
                Field::Native(Value::Object(fields)) => {
                    fields.keys().for_each(|key| invalid_row(s(key)))
                }
                Field::Historical(PyValue::Dict(fields)) => fields
                    .iter()
                    .for_each(|(key, _)| invalid_row(PyValue::Str(key.clone()))),
                _ => {}
            }
        }
    }
    problems
}

fn validate_classification_row(row: Field<'_>, problems: &mut Vec<String>) {
    let Some(file) = row.member("file") else {
        problems.push(format!(
            "분류 행이 객체가 아니다: {}",
            open_records::output_value(Some(row)).repr()
        ));
        return;
    };
    if !file.is_some_and(Field::truthy) {
        problems.push("분류 행에 file 이 없다".to_owned());
    }
    let verdict = row.member("verdict").flatten();
    if !matches!(
        verdict.and_then(Field::string).as_deref(),
        Some("common_promote" | "branch_only")
    ) {
        let repr = open_records::output_value(verdict).repr();
        problems.push(format!("판정은 {VERDICTS_REPR} 중 하나여야 한다: {repr}"));
    }
    if !row.member("reason").flatten().is_some_and(Field::truthy) {
        let repr = open_records::output_value(file).repr();
        problems.push(format!(
            "분류 행에 근거가 없다: {repr} -- 근거 없는 판정은 사람이 검토할 수 없다"
        ));
    }
    let provenance = row.member("provenance").flatten();
    if provenance.and_then(Field::string).as_deref() != Some("agent-judged") {
        let repr = open_records::output_value(provenance).repr();
        problems.push(format!("provenance 는 'agent-judged' 여야 한다: {repr}"));
    }
}

fn append(repo: &Path, entry: ShellJson) -> Result<PyValue, Exc> {
    use open_records::{entry_id, output_value, same};

    let problems = validate_entry(entry.root());
    if !problems.is_empty() {
        return Ok(obj(vec![
            ("status", s("rejected")),
            ("problems", str_list(&problems)),
        ]));
    }
    let doc = match open_records::load(repo) {
        Ok(doc) => doc,
        Err(error) => {
            return Ok(obj(vec![
                ("status", s("rejected")),
                (
                    "problems",
                    str_list(&[format!(
                        "기존 원장을 읽을 수 없어 쓰지 않는다(덮어쓰기 방지): {error}"
                    )]),
                ),
            ]))
        }
    };
    let mut entries = open_records::rows(&doc);
    let id = entry_id(&entry);
    for prior in &entries {
        if !same(entry_id(prior), id) {
            continue;
        }
        if same(Some(prior.root()), Some(entry.root())) {
            return Ok(obj(vec![
                ("status", s("already-recorded")),
                ("entry_id", output_value(id)),
                ("total", n(entries.len())),
                ("path", s(LEDGER_REL)),
            ]));
        }
        let id_text = id.map_or_else(|| "None".to_owned(), open_records::display);
        return Ok(obj(vec![
            ("status", s("rejected")),
            ("problems", str_list(&[format!(
                "entry_id 중복이고 내용이 다르다: {id_text} -- 원장은 append-only 다(재실행이면 같은 바이트여야 한다)"
            )])),
        ]));
    }
    let id = output_value(id);
    entries.push(entry);
    let total = entries.len();
    open_records::save(repo, doc, entries)?;
    Ok(obj(vec![
        ("status", s("appended")),
        ("entry_id", id),
        ("total", n(total)),
        ("path", s(LEDGER_REL)),
    ]))
}

fn merge(repo: &Path, from_ref: &str) -> Result<PyValue, Exc> {
    use open_records::{entry_id, output_value, same};

    let out = git(repo, &["show", &format!("{from_ref}:{LEDGER_REL}")]);
    if out.code != 0 {
        return Ok(obj(vec![
            ("status", s("absent")),
            ("detail", s(&format!("{from_ref} 에 원장이 없다"))),
            ("added", n(0)),
        ]));
    }
    let other = ShellJson::text(&out.text())
        .map_err(|error| format!("JSON 파싱 실패: {error}"))
        .and_then(open_records::validate_shape);
    let other = match other {
        Ok(doc) => doc,
        Err(why) => {
            return Ok(obj(vec![
                ("status", s("unreadable")),
                ("detail", s(&why)),
                ("added", n(0)),
            ]))
        }
    };
    let doc = match open_records::load(repo) {
        Ok(doc) => doc,
        Err(error) => {
            return Ok(obj(vec![
                ("status", s("unreadable")),
                (
                    "detail",
                    s(&format!("기존 원장을 읽을 수 없어 쓰지 않는다: {error}")),
                ),
                ("added", n(0)),
            ]))
        }
    };
    let mut entries = open_records::rows(&doc);
    let mut added = open_records::rows(&other);
    added.retain(|row| {
        !entries
            .iter()
            .any(|prior| same(entry_id(prior), entry_id(row)))
    });
    let ids: Vec<_> = added
        .iter()
        .map(|row| output_value(entry_id(row)))
        .collect();
    let count = ids.len();
    let total = entries.len() + count;
    if count > 0 {
        entries.append(&mut added);
        entries.sort_by_key(open_records::ordered_key);
        open_records::save(repo, doc, entries)?;
    }
    Ok(obj(vec![
        ("status", s("merged")),
        ("added", n(count)),
        ("added_ids", PyValue::List(ids)),
        ("total", n(total)),
    ]))
}

// ---------------------------------------------------------------- closing_sequence.sh replacements

fn emit_skeleton(repo: &Path, cur: &str, other: &str) -> Result<ShellJson, Exc> {
    let sp = sync_point(repo, cur, Some(other), &[other.to_string()])?;
    let base = field(&sp, "commit")
        .and_then(Field::string)
        .filter(|x| !x.is_empty());
    let spec = common_layer_data(repo)?;
    let names = {
        let out = git(repo, &with_spec(&["diff", "--name-only", "-z"], &[other, "HEAD"], &spec.reach_pathspec));
        if out.code == 0 { out.text() } else { String::new() }
    };
    let files: Vec<String> = names.split('\0').filter(|x| !x.is_empty()).map(|x| x.to_string()).collect();
    let status = field(&sp, "status").and_then(Field::string);
    let status = status.as_deref().unwrap_or("None");
    let reach = match &base {
        Some(b) => format!("{other} vs HEAD 트리차이 · 동기 지점 {}({status})", short(b, 12)),
        None => format!("{other} vs HEAD 트리차이 (동기 지점 없음 — {status})"),
    };
    let f = FILL_MARK;
    let rows: Vec<Value> = files
        .iter()
        .map(|file| {
            json!({
                "file": file,
                "verdict": "<common_promote|branch_only>",
                "reason": format!("{f}>"),
                "provenance": "agent-judged",
            })
        })
        .collect();
    Ok(ShellJson::Native(json!({
        "entry_id": format!("{f}: 예 sync-YYYYMMDDHHMM>"),
        "utc": format!("{f}: 시각은 주입만 받는다>"),
        "departure": cur,
        "departure_commit": format!("{f}: 분류한 시점의 출발 브랜치 HEAD — 원장 파일은 동기화 제외라 ④ 커밋과 공통층이 같다>"),
        "approved_by": format!("{f}: 사람>"),
        "approved_utc": format!("{f}>"),
        "_reach": reach,
        "classification": rows,
    })))
}

fn realpath(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir().unwrap_or_default().join(p) };
    if let Ok(c) = std::fs::canonicalize(&abs) {
        return c;
    }
    let mut parts: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = abs.clone();
    loop {
        if let Ok(c) = std::fs::canonicalize(&cur) {
            let mut out = c;
            for part in parts.iter().rev() {
                match Path::new(part).components().next() {
                    Some(Component::ParentDir) => {
                        out.pop();
                    }
                    Some(Component::CurDir) | None => {}
                    _ => out.push(part),
                }
            }
            return out;
        }
        match (cur.file_name().map(|x| x.to_os_string()), cur.parent().map(|x| x.to_path_buf())) {
            (Some(name), Some(parent)) => {
                parts.push(name);
                cur = parent;
            }
            _ => {
                if let Some(Component::ParentDir) = cur.components().next_back() {
                    cur.pop();
                    parts.push(std::ffi::OsString::from(".."));
                    continue;
                }
                return abs;
            }
        }
    }
}

fn relpath(path: &Path, start: &Path) -> String {
    let a: Vec<_> = path.components().collect();
    let b: Vec<_> = start.components().collect();
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut parts: Vec<String> = vec!["..".to_string(); b.len() - common];
    parts.extend(a[common..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned()));
    if parts.is_empty() { ".".to_string() } else { parts.join("/") }
}

/// Lines to print; `Err` carries the message of `sys.exit(msg)` (exit code 1).
fn evidence_rels(repo: &str, cwd: &str, arg: &str) -> Result<Vec<String>, String> {
    let repo = realpath(Path::new(repo));
    let man_in = if Path::new(arg).is_absolute() { PathBuf::from(arg) } else { Path::new(cwd).join(arg) };
    let man = realpath(&man_in);
    if !man.is_file() {
        return Err(format!("work-manifest 가 없다: {}", man.display()));
    }
    let rel_under = |path: &Path, what: &str| -> Result<String, String> {
        let rel = relpath(path, &repo);
        if rel.starts_with("..") {
            return Err(format!("{what} 가 저장소 밖이다(게이트가 해소하지 못한다): {}", path.display()));
        }
        Ok(rel)
    };
    let mut out = vec![rel_under(&man, "work-manifest")?];
    let doc = open_records::read_entry(&man.to_string_lossy()).map_err(|e| format!("{}: {}", e.kind, e.msg))?;
    let plan = doc
        .root()
        .member("execution_approval")
        .flatten()
        .and_then(|approval| approval.member("plan_path").flatten())
        .filter(|plan| plan.truthy());
    if let Some(p) = plan {
        if !p.is_string() {
            return Err("TypeError: plan_path is not a string".to_string());
        }
        let plan_path = p.string().unwrap_or_default();
        let joined = man.parent().unwrap_or(Path::new("/")).join(plan_path.as_ref());
        out.push(rel_under(&realpath(&joined), "plan")?);
    }
    Ok(out)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

/// `strptime(utc, "%Y-%m-%dT%H:%M:%SZ")` (1-2 digit fields as `strptime` takes them) converted UTC → KST and formatted `%Y-%m-%dT%H:%M:%S`.
fn utc_to_kst(utc: &str) -> Result<String, String> {
    let fail = || format!("time data '{utc}' does not match format '%Y-%m-%dT%H:%M:%SZ'");
    let b = utc.as_bytes();
    let mut i = 0;
    let num = |min: usize, max: usize, i: &mut usize| -> Option<i64> {
        let start = *i;
        while *i < b.len() && *i - start < max && b[*i].is_ascii_digit() {
            *i += 1;
        }
        if *i - start < min {
            return None;
        }
        utc[start..*i].parse().ok()
    };
    let lit = |c: u8, i: &mut usize| -> bool {
        if *i < b.len() && b[*i] == c {
            *i += 1;
            true
        } else {
            false
        }
    };
    let y = num(4, 4, &mut i).ok_or_else(fail)?;
    if !lit(b'-', &mut i) {
        return Err(fail());
    }
    let mo = num(1, 2, &mut i).ok_or_else(fail)?;
    if !lit(b'-', &mut i) {
        return Err(fail());
    }
    let d = num(1, 2, &mut i).ok_or_else(fail)?;
    if !lit(b'T', &mut i) {
        return Err(fail());
    }
    let h = num(1, 2, &mut i).ok_or_else(fail)?;
    if !lit(b':', &mut i) {
        return Err(fail());
    }
    let mi = num(1, 2, &mut i).ok_or_else(fail)?;
    if !lit(b':', &mut i) {
        return Err(fail());
    }
    let se = num(1, 2, &mut i).ok_or_else(fail)?;
    if !lit(b'Z', &mut i) || i != b.len() {
        return Err(if i < b.len() { format!("unconverted data remains: {}", &utc[i..]) } else { fail() });
    }
    let dim = [31, if leap(y) { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if y < 1 || !(1..=12).contains(&mo) || d < 1 || d > dim[(mo - 1) as usize] || h > 23 || mi > 59 || se > 59 {
        return Err("day is out of range for month".to_string());
    }
    let total = days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + se + 9 * 3600;
    let (days, rem) = (total.div_euclid(86400), total.rem_euclid(86400));
    let (yy, mm, dd) = civil_from_days(days);
    if yy > 9999 {
        return Err("date value out of range".to_string());
    }
    Ok(format!("{yy:04}-{mm:02}-{dd:02}T{:02}:{:02}:{:02}", rem / 3600, rem % 3600 / 60, rem % 60))
}

#[path = "layer_ledger_selftest.rs"]
mod selftest;

// ---------------------------------------------------------------- command line

/// One subcommand: every option it takes (each takes one value, `--opt VALUE` or `--opt=VALUE`) and the ones it requires.
/// The parser and the `-h` text both read [`SUBCOMMANDS`], so the help cannot drift from what is accepted.
struct Subcommand {
    name: &'static str,
    options: &'static [&'static str],
    required: &'static [&'static str],
}

/// In the order of the usage line.
const SUBCOMMANDS: [Subcommand; 10] = [
    Subcommand { name: "common-layer", options: &["--repo"], required: &[] },
    Subcommand { name: "sync-point", options: &["--repo", "--branch", "--counterpart", "--ledger-ref"], required: &["--branch"] },
    Subcommand {
        name: "divergence",
        options: &["--repo", "--branch", "--counterpart", "--ledger-ref", "--since"],
        required: &["--branch"],
    },
    Subcommand { name: "validate", options: &["--entry-file"], required: &["--entry-file"] },
    Subcommand { name: "append", options: &["--repo", "--entry-file"], required: &["--entry-file"] },
    Subcommand { name: "merge", options: &["--repo", "--from-ref"], required: &["--from-ref"] },
    Subcommand { name: "emit-skeleton", options: &["--repo", "--branch", "--counterpart"], required: &["--branch"] },
    Subcommand { name: "entry-id", options: &["--entry-file"], required: &["--entry-file"] },
    Subcommand { name: "evidence-rels", options: &["--repo", "--cwd", "--manifest"], required: &["--cwd", "--manifest"] },
    Subcommand { name: "utc-to-kst", options: &["--entry-file"], required: &["--entry-file"] },
];

/// The one option that may be given more than once (every value is kept, in order); any other option keeps its last value.
const REPEATABLE_OPTION: &str = "--ledger-ref";

const HELP_TAIL: &str = "\
options:
  -h, --help     show this help message and exit
  --self-test    run the built-in self-test and exit

-h and --self-test go before the subcommand. Each subcommand option takes one value (--opt VALUE or --opt=VALUE).
--repo defaults to the current directory. --ledger-ref may be given more than once; any other option given twice
keeps its last value. Output is JSON on stdout; entry-id, utc-to-kst and evidence-rels print plain lines.
exit status: 0 done; 2 usage error, or an error reported as {\"status\": \"error\"}; 5 diverged (divergence) or
rejected (validate, append); 1 a failure of entry-id, utc-to-kst or evidence-rels, or a failed self-test.
";

fn subcommand(name: &str) -> Option<&'static Subcommand> {
    SUBCOMMANDS.iter().find(|c| c.name == name)
}

fn usage_line() -> String {
    let names: Vec<&str> = SUBCOMMANDS.iter().map(|c| c.name).collect();
    format!("usage: layer_ledger.sh [-h] [--self-test] {{{}}} ...", names.join(","))
}

/// `--entry-file` -> `ENTRY_FILE`.
fn metavar(option: &str) -> String {
    option.trim_start_matches('-').replace('-', "_").to_uppercase()
}

/// The `-h` text: the usage line, then each subcommand with its required options first and the optional ones in brackets.
fn help_text() -> String {
    let width = SUBCOMMANDS.iter().map(|c| c.name.len()).max().unwrap_or(0);
    let mut text = usage_line();
    text.push_str("\n\nThe branch-layer classification ledger and the common-layer sync point / divergence judge.\n\nsubcommands:\n");
    for c in &SUBCOMMANDS {
        let mut words: Vec<String> = c.required.iter().map(|o| format!("{o} {}", metavar(o))).collect();
        for o in c.options.iter().filter(|o| !c.required.contains(o)) {
            let repeat = if *o == REPEATABLE_OPTION { "..." } else { "" };
            words.push(format!("[{o} {}]{repeat}", metavar(o)));
        }
        text.push_str(format!("  {:<width$}  {}", c.name, words.join(" ")).trim_end());
        text.push('\n');
    }
    text.push('\n');
    text.push_str(HELP_TAIL);
    text
}

fn usage_err(msg: &str) -> i32 {
    eprintln!("{}", usage_line());
    eprintln!("layer_ledger.sh: error: {msg}");
    2
}

fn resolve(p: &str) -> PathBuf {
    realpath(Path::new(p))
}

fn print_json(report: &ShellJson) {
    match report {
        ShellJson::Native(value) => println!("{}", json::pretty(value)),
        ShellJson::Historical(value) => println!("{}", dumps(value)),
    }
}

pub fn run(args: &[String]) -> i32 {
    let mut i = 0;
    let mut cmd: Option<String> = None;
    while i < args.len() {
        match args[i].as_str() {
            "--self-test" => {
                return selftest::self_test();
            }
            "-h" | "--help" => {
                eprint!("{}", help_text());
                return 0;
            }
            other if other.starts_with('-') => return usage_err(&format!("unrecognized arguments: {other}")),
            other => {
                cmd = Some(other.to_string());
                i += 1;
                break;
            }
        }
    }
    let Some(cmd) = cmd else {
        eprintln!("{}", usage_line());
        return 2;
    };
    let Some(spec) = subcommand(&cmd) else {
        return usage_err(&format!("argument cmd: invalid choice: '{cmd}'"));
    };
    let mut opts: HashMap<String, String> = HashMap::new();
    let mut ledger_refs: Vec<String> = Vec::new();
    while i < args.len() {
        let a = &args[i];
        let (name, inline) = match a.split_once('=') {
            Some((k, v)) if k.starts_with("--") => (k.to_string(), Some(v.to_string())),
            _ => (a.clone(), None),
        };
        if !spec.options.contains(&name.as_str()) {
            return usage_err(&format!("unrecognized arguments: {a}"));
        }
        let value = match inline {
            Some(v) => v,
            None => {
                i += 1;
                match args.get(i) {
                    Some(v) => v.clone(),
                    None => return usage_err(&format!("argument {name}: expected one argument")),
                }
            }
        };
        if name == REPEATABLE_OPTION {
            ledger_refs.push(value);
        } else {
            opts.insert(name, value);
        }
        i += 1;
    }
    let need = |names: &[&str]| -> Option<String> {
        let miss: Vec<&str> = names.iter().copied().filter(|k| !opts.contains_key(*k)).collect();
        if miss.is_empty() { None } else { Some(format!("the following arguments are required: {}", miss.join(", "))) }
    };
    if let Some(m) = need(spec.required) {
        return usage_err(&m);
    }
    let get = |k: &str| opts.get(k).cloned();
    let repo_arg = get("--repo").unwrap_or_else(|| ".".to_string());

    // The three shell replacements keep their original, plain behaviour: stdout text, exit 1 on failure.
    match cmd.as_str() {
        "entry-id" => {
            return match open_records::read_entry(&get("--entry-file").unwrap()) {
                Ok(doc) => match open_records::entry_id(&doc) {
                    Some(v) => {
                        println!("{}", open_records::display(v));
                        0
                    }
                    None => {
                        eprintln!("KeyError: 'entry_id'");
                        1
                    }
                },
                Err(e) => {
                    eprintln!("{}: {}", e.kind, e.msg);
                    1
                }
            };
        }
        "utc-to-kst" => {
            return match open_records::read_entry(&get("--entry-file").unwrap()) {
                Ok(doc) => match doc.root().member("utc").flatten() {
                    Some(v) if v.is_string() => match utc_to_kst(&v.string().unwrap_or_default()) {
                        Ok(k) => {
                            println!("{k}");
                            0
                        }
                        Err(m) => {
                            eprintln!("ValueError: {m}");
                            1
                        }
                    },
                    Some(_) => {
                        eprintln!("TypeError: strptime() argument 1 must be str");
                        1
                    }
                    None => {
                        eprintln!("KeyError: 'utc'");
                        1
                    }
                },
                Err(e) => {
                    eprintln!("{}: {}", e.kind, e.msg);
                    1
                }
            };
        }
        "evidence-rels" => {
            return match evidence_rels(&repo_arg, &get("--cwd").unwrap(), &get("--manifest").unwrap()) {
                Ok(lines) => {
                    for l in lines {
                        println!("{l}");
                    }
                    0
                }
                Err(m) => {
                    eprintln!("{m}");
                    1
                }
            };
        }
        _ => {}
    }

    let result: Result<ShellJson, Exc> = (|| match cmd.as_str() {
        "validate" => {
            let entry = open_records::read_entry(&get("--entry-file").unwrap())?;
            let problems = validate_entry(entry.root());
            Ok(ShellJson::Historical(obj(vec![
                (
                    "status",
                    s(if problems.is_empty() {
                        "valid"
                    } else {
                        "rejected"
                    }),
                ),
                ("problems", str_list(&problems)),
            ])))
        }
        "common-layer" => common_layer(&resolve(&repo_arg)),
        "sync-point" => {
            let b = get("--branch").unwrap();
            sync_point(
                &resolve(&repo_arg),
                &b,
                get("--counterpart").as_deref(),
                &ledger_refs,
            )
        }
        "divergence" => {
            let b = get("--branch").unwrap();
            divergence(
                &resolve(&repo_arg),
                &b,
                get("--since").as_deref(),
                get("--counterpart").as_deref(),
                &ledger_refs,
            )
        }
        "append" => {
            let entry = open_records::read_entry(&get("--entry-file").unwrap())?;
            append(&resolve(&repo_arg), entry).map(ShellJson::Historical)
        }
        "merge" => {
            merge(&resolve(&repo_arg), &get("--from-ref").unwrap()).map(ShellJson::Historical)
        }
        _ => {
            let b = get("--branch").unwrap();
            let other = get("--counterpart").unwrap_or_default();
            emit_skeleton(&resolve(&repo_arg), &b, &other)
        }
    })();
    match result {
        Err(e) => {
            let mut d = PyDict::new();
            d.set("status", s("error"));
            d.set("detail", s(&format!("{}: {}", e.kind, e.msg)));
            let text = PyValue::Dict(d).dumps_unicode().ok().and_then(|t| t.to_utf8()).unwrap_or_default();
            println!("{text}");
            2
        }
        Ok(res) => {
            print_json(&res);
            let st = field(&res, "status").and_then(Field::string);
            let truthy_div = matches!(
                field(&res, "diverged"),
                Some(Field::Native(Value::Bool(true)) | Field::Historical(PyValue::Bool(true)))
            );
            if cmd == "divergence" && truthy_div {
                5
            } else if (cmd == "append" || cmd == "validate") && st.as_deref() == Some("rejected") {
                5
            } else {
                0
            }
        }
    }
}

#[cfg(test)]
mod command_line_tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    /// Tripwire: the options each subcommand accepts and requires, as the parser's own tables held them before they moved
    /// into `SUBCOMMANDS`. A change here is a change of the command line, not of the help.
    #[test]
    fn the_subcommand_table_keeps_the_accepted_and_required_options() {
        let want: [(&str, &[&str], &[&str]); 10] = [
            ("common-layer", &["--repo"], &[]),
            ("sync-point", &["--repo", "--branch", "--counterpart", "--ledger-ref"], &["--branch"]),
            ("divergence", &["--repo", "--branch", "--counterpart", "--ledger-ref", "--since"], &["--branch"]),
            ("validate", &["--entry-file"], &["--entry-file"]),
            ("append", &["--repo", "--entry-file"], &["--entry-file"]),
            ("merge", &["--repo", "--from-ref"], &["--from-ref"]),
            ("emit-skeleton", &["--repo", "--branch", "--counterpart"], &["--branch"]),
            ("entry-id", &["--entry-file"], &["--entry-file"]),
            ("evidence-rels", &["--repo", "--cwd", "--manifest"], &["--cwd", "--manifest"]),
            ("utc-to-kst", &["--entry-file"], &["--entry-file"]),
        ];
        let got: Vec<(&str, &[&str], &[&str])> = SUBCOMMANDS.iter().map(|c| (c.name, c.options, c.required)).collect();
        assert_eq!(got, want.to_vec());
        assert_eq!(
            usage_line(),
            "usage: layer_ledger.sh [-h] [--self-test] {common-layer,sync-point,divergence,validate,append,merge,emit-skeleton,entry-id,evidence-rels,utc-to-kst} ..."
        );
    }

    #[test]
    fn the_help_lists_every_subcommand_with_its_options() {
        let help = help_text();
        assert!(help.starts_with(&format!("{}\n", usage_line())));
        assert!(!help.contains("Python"), "{help}");
        for c in &SUBCOMMANDS {
            let prefix = format!("  {} ", c.name);
            let line = help.lines().find(|l| l.starts_with(&prefix)).unwrap_or_else(|| panic!("no help line for {}", c.name));
            for o in c.options {
                let word = format!("{o} {}", metavar(o));
                if c.required.contains(o) {
                    assert!(line.contains(&format!(" {word}")) && !line.contains(&format!("[{word}]")), "{line}");
                } else {
                    assert!(line.contains(&format!("[{word}]")), "{line}");
                }
            }
        }
        assert!(help.contains("[--ledger-ref LEDGER_REF]..."), "{help}");
        assert_eq!(metavar("--entry-file"), "ENTRY_FILE");
    }

    #[test]
    fn the_parser_accepts_and_requires_what_the_table_says() {
        assert_eq!(run(&args(&["-h"])), 0);
        assert_eq!(run(&args(&["--help"])), 0);
        assert_eq!(run(&args(&[])), 2, "no subcommand");
        assert_eq!(run(&args(&["bogus"])), 2, "unknown subcommand");
        assert_eq!(run(&args(&["--bogus"])), 2, "unknown global option");
        assert_eq!(run(&args(&["validate"])), 2, "missing --entry-file");
        assert_eq!(run(&args(&["evidence-rels", "--cwd", "."])), 2, "missing --manifest");
        assert_eq!(run(&args(&["common-layer", "--branch", "x"])), 2, "option of another subcommand");
        assert_eq!(run(&args(&["merge", "--repo=."])), 2, "missing --from-ref after an inline value");
        assert_eq!(run(&args(&["sync-point", "--branch"])), 2, "option without its value");
        assert_eq!(run(&args(&["sync-point", "-h"])), 2, "-h goes before the subcommand");
    }
}
