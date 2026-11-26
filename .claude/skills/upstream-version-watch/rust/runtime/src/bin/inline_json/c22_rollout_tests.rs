use super::*;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use upstream_runtime::http_direct::PyException;
use upstream_runtime::tempdir::{with_temporary_directory, Provenance, TempBase};

const SESSION: &str = "017fffff-1234-7abc-8def-001122334455";
const WORKSPACE: &str = "/work/c22";
const TURN: &str = "018aaaaa-1234-7abc-8def-001122334455";
const FIXTURE: &str = concat!(
    r#"{"timestamp":"2026-11-26T00:01:00Z","type":"session_meta","payload":{"id":"017fffff-1234-7abc-8def-001122334455","cwd":"/work/c22","source":"exec","cli_version":"0.172.0","originator":"private-creator","instructions":"private-prompt","git":{"branch":"single-node","commit_hash":"0123456789abcdef0123456789abcdef01234567","repository_url":"https://user:private-credential@example.invalid/repo"}},"metadata":"private-envelope"}"#,
    "\n",
    r#"{"timestamp":"2026-11-26T00:01:00Z","type":"event_msg","payload":{"type":"task_started","turn_id":"older-turn"}}"#,
    "\n",
    r#"{"timestamp":"2026-11-26T00:01:01Z","type":"turn_context","payload":{"turn_id":"older-turn","cwd":"/work/older","model":"private-old-model"}}"#,
    "\n",
    r#"{"timestamp":"2026-11-26T00:01:02Z","type":"event_msg","payload":{"type":"task_complete","turn_id":"older-turn","last_agent_message":"private-old-answer"}}"#,
    "\n",
    r#"{"timestamp":"2026-11-26T00:02:00.000Z","type":"event_msg","payload":{"type":"task_started","turn_id":"018aaaaa-1234-7abc-8def-001122334455","metadata":"private-start"}}"#,
    "\n",
    r#"{"timestamp":"2026-11-26T00:02:01.123456789Z","type":"turn_context","payload":{"turn_id":"018aaaaa-1234-7abc-8def-001122334455","cwd":"/work/c22","model":"gpt-6.2-sol","effort":"high","approval_policy":"never","sandbox_policy":{"type":"private-sandbox"},"permission_profile":{"type":"managed","network":"restricted","credential":"private-profile","file_system":{"type":"restricted","metadata":"private-filesystem","entries":[{"access":"read","path":{"type":"path","path":"/private-read-root"}},{"access":"write","path":{"type":"path","path":"/work/c22/configs","metadata":"private-write-path"},"metadata":"private-write-entry"}]}}}}"#,
    "\n",
    r#"{"timestamp":"2026-11-26T00:02:02Z","type":"response_item","payload":{"type":"message","content":[{"type":"input_text","text":"private-message \" [ } NaN Infinity"}]}}"#,
    "\n",
    r#"{"timestamp":"2026-11-26T00:02:03+00:00","type":"event_msg","payload":{"type":"task_complete","turn_id":"018aaaaa-1234-7abc-8def-001122334455","last_agent_message":"private-answer"}}"#,
    "\n",
);
const EXPECTED: &str = concat!(
    r#"{"timestamp":"2026-11-26T00:01:00Z","type":"session_meta","payload":{"id":"017fffff-1234-7abc-8def-001122334455","cwd":"/work/c22","source":"exec","cli_version":"0.172.0","git":{"branch":"single-node","commit_hash":"0123456789abcdef0123456789abcdef01234567"}}}"#,
    "\n",
    r#"{"timestamp":"2026-11-26T00:02:00.000Z","type":"event_msg","payload":{"type":"task_started","turn_id":"018aaaaa-1234-7abc-8def-001122334455"}}"#,
    "\n",
    r#"{"timestamp":"2026-11-26T00:02:01.123456789Z","type":"turn_context","payload":{"turn_id":"018aaaaa-1234-7abc-8def-001122334455","cwd":"/work/c22","model":"gpt-6.2-sol","effort":"high","approval_policy":"never","permission_profile":{"type":"managed","network":"restricted","file_system":{"type":"restricted","entries":[{"access":"write","path":{"type":"path","path":"/work/c22/configs"}}]}}}}"#,
    "\n",
    r#"{"timestamp":"2026-11-26T00:02:03+00:00","type":"event_msg","payload":{"type":"task_complete","turn_id":"018aaaaa-1234-7abc-8def-001122334455"}}"#,
    "\n",
);

fn project_fixture(input: &str) -> Result<String> {
    project(input.as_bytes(), SESSION, WORKSPACE, Some(TURN))
}

#[test]
fn projects_only_the_selected_gate_fields() {
    let result = project_fixture(FIXTURE).unwrap();
    assert_eq!(result, EXPECTED);
    assert!(!result.contains("private-"));
    assert!(!result.contains("older-turn"));
    assert!(!result.contains("https://"));
}

#[test]
fn projection_counts_ascii_escaped_bytes_for_unicode_roots() {
    let workspace = "/work/한🦀";
    let input = FIXTURE.replace(WORKSPACE, workspace);
    let expected = EXPECTED.replace(WORKSPACE, r"/work/\ud55c\ud83e\udd80");
    assert_eq!(
        project(input.as_bytes(), SESSION, workspace, Some(TURN)).unwrap(),
        expected
    );

    let root = format!(
        r#"{{"access":"write","path":{{"type":"path","path":"/work/c22/{}"}}}}"#,
        "한".repeat(1000)
    );
    let input = FIXTURE.replace(
        r#"{"access":"read","path":{"type":"path","path":"/private-read-root"}}"#,
        &vec![root; 11].join(","),
    );
    assert!(input.len() < MAX_OUTPUT);
    assert_eq!(
        project_fixture(&input),
        Err("rollout projection exceeds output byte limit")
    );
}

#[test]
fn older_ignored_fields_keep_the_projection_and_validate_the_whole_row() {
    let extra = r#"{"timestamp":"2026-11-26T00:02:04Z","type":"event_msg","payload":{"type":"message","unused":"\ud800","number":1e400}}"#;
    assert_eq!(
        project_fixture(&format!("{FIXTURE}{extra}\n")).unwrap(),
        EXPECTED
    );
    let duplicate = extra.replace(r#""number":1e400"#, r#""number":1e400,"\u006eumber":0"#);
    assert_eq!(
        project_fixture(&format!("{FIXTURE}{duplicate}\n")),
        Err("invalid rollout JSON")
    );
    let invalid_cwd = FIXTURE.replace(WORKSPACE, r"/work/\ud800");
    assert_eq!(
        project_fixture(&invalid_cwd),
        Err("missing or invalid rollout string")
    );
}

#[test]
fn rejects_wrong_or_ambiguous_bindings() {
    let bytes = FIXTURE.as_bytes();
    assert!(project(
        bytes,
        "017fffff-1234-7abc-8def-001122334456",
        WORKSPACE,
        Some(TURN)
    )
    .is_err());
    assert!(project(bytes, SESSION, "/work/elsewhere", Some(TURN)).is_err());
    assert!(project(bytes, SESSION, WORKSPACE, Some("missing-turn")).is_err());
    assert!(project_fixture(&FIXTURE.replacen(
        r#""cwd":"/work/c22","model":"gpt-6.2-sol""#,
        r#""cwd":"/work/elsewhere","model":"gpt-6.2-sol""#,
        1
    ))
    .is_err());
    let rows: Vec<_> = FIXTURE.split_inclusive('\n').collect();
    for index in [0, 4, 5, 7] {
        assert!(project_fixture(&format!("{FIXTURE}{}", rows[index])).is_err());
    }
    assert!(project_fixture(&rows[..7].concat()).is_err());
    let out_of_order = rows[..4].concat() + rows[7] + rows[5] + rows[4];
    assert!(project_fixture(&out_of_order).is_err());
}

#[test]
fn rejects_malformed_or_bounded_out_input_even_after_the_selected_turn() {
    let bad_suffixes = [
        "{\n".to_string(),
        r#"{"timestamp":"2026-11-26T00:02:04Z","type":"event_msg","payload":{"type":"message","type":"task_complete"}}"#.to_owned() + "\n",
        r#"{"timestamp":"2026-02-30T00:02:04Z","type":"event_msg","payload":{"type":"message"}}"#.to_owned() + "\n",
        r#"{"timestamp":"2026-11-26T00:02:04Z","type":"event_msg","payload":{"type":"message","data":NaN}}"#.to_owned() + "\n",
        format!("{}null{}\n", "[".repeat(MAX_DEPTH + 1), "]".repeat(MAX_DEPTH + 1)),
        " ".repeat(MAX_LINE + 1),
    ];
    for suffix in bad_suffixes {
        assert!(project_fixture(&format!("{FIXTURE}{suffix}")).is_err());
    }
    assert!(project_fixture(FIXTURE.trim_end_matches('\n')).is_err());
    let invalid_utf8 = [FIXTURE.as_bytes(), &[0xff, b'\n']].concat();
    assert!(project(invalid_utf8.as_slice(), SESSION, WORKSPACE, Some(TURN)).is_err());
    let root = format!(
        r#"{{"access":"write","path":{{"type":"path","path":"/work/c22/{}"}}}}"#,
        "a".repeat(2000)
    );
    let too_many_roots = FIXTURE.replace(
        r#"{"access":"read","path":{"type":"path","path":"/private-read-root"}}"#,
        &vec![root; 40].join(","),
    );
    assert!(project_fixture(&too_many_roots).is_err());
}

#[test]
fn requires_regular_single_link_files_within_the_input_limit() {
    with_temporary_directory::<_, Box<PyException>>(
        &TempBase::fixed(std::env::temp_dir()),
        &mut Provenance::default(),
        |path, _| {
            let file = path.join("rollout.jsonl");
            fs::write(&file, FIXTURE).unwrap();
            assert_eq!(
                recover(file.to_str().unwrap(), SESSION, WORKSPACE, TURN).unwrap(),
                EXPECTED
            );

            let alias = path.join("alias.jsonl");
            symlink(&file, &alias).unwrap();
            assert!(open_rollout(alias.to_str().unwrap()).is_err());
            fs::remove_file(&alias).unwrap();
            fs::hard_link(&file, &alias).unwrap();
            assert!(open_rollout(file.to_str().unwrap()).is_err());
            fs::remove_file(&alias).unwrap();

            let subdir = path.join("sub");
            fs::create_dir(&subdir).unwrap();
            fs::rename(&file, subdir.join("rollout.jsonl")).unwrap();
            symlink(&subdir, path.join("linked-dir")).unwrap();
            assert!(open_rollout(path.join("linked-dir/rollout.jsonl").to_str().unwrap()).is_err());
            assert!(open_rollout(subdir.to_str().unwrap()).is_err());
            assert!(open_rollout("/dev/null").is_err());

            let large = File::create(&file).unwrap();
            large.set_len(MAX_INPUT as u64 + 1).unwrap();
            assert_eq!(
                recover(file.to_str().unwrap(), SESSION, WORKSPACE, TURN),
                Err("rollout exceeds input byte limit")
            );
            Ok(())
        },
    )
    .unwrap();
}

const DAY: &str = "2026/11/26";
const OTHER_DAY: &str = "2026/11/25";
const ROLLOUT: &str = "rollout-2026-11-26T09-02-00-017fffff-1234-7abc-8def-001122334455.jsonl";

fn fresh_fixture() -> String {
    FIXTURE
        .split_inclusive('\n')
        .enumerate()
        .filter_map(|(i, line)| (!(1..=3).contains(&i)).then_some(line))
        .collect()
}

fn project_fresh(input: &str) -> Result<String> {
    project(input.as_bytes(), SESSION, WORKSPACE, None)
}

#[test]
fn fresh_requires_exactly_one_ordered_completed_turn() {
    let fresh = fresh_fixture();
    let world_state = r#"{"timestamp":"2026-11-26T00:02:00Z","type":"world_state","payload":{}}"#;
    let rows: Vec<_> = fresh.split_inclusive('\n').collect();
    let with_native_envelope = format!("{}{world_state}\n{}", rows[0], rows[1..].concat());
    assert_eq!(project_fresh(&with_native_envelope).unwrap(), EXPECTED);
    assert!(project_fresh(FIXTURE).is_err());
    assert!(project_fresh(&rows[..4].concat()).is_err());
    assert!(project_fresh(&[rows[0], rows[2], rows[1], rows[4]].concat()).is_err());
    assert!(project_fresh(&[rows[0], rows[1], rows[4], rows[2]].concat()).is_err());
    for row in [rows[0], rows[1], rows[2], rows[4]] {
        assert!(project_fresh(&format!("{fresh}{row}")).is_err());
        assert!(project_fresh(&format!("{fresh}{}", row.replace(TURN, "other-turn"))).is_err());
    }
    for event in ["turn_aborted", "thread_rolled_back"] {
        let suffix = rows[4].replace("task_complete", event);
        assert!(project_fresh(&format!("{fresh}{suffix}")).is_err());
    }
    let wrong_meta = fresh.replace(SESSION, "017fffff-1234-7abc-8def-001122334456");
    assert!(project_fresh(&wrong_meta).is_err());
}

fn with_sessions(test: impl FnOnce(&Path)) {
    with_temporary_directory::<_, Box<PyException>>(
        &TempBase::fixed(std::env::temp_dir()),
        &mut Provenance::default(),
        |path, _| {
            test(path);
            Ok(())
        },
    )
    .unwrap();
}

fn lookup(root: &Path, days: &[&str]) -> Result<File> {
    let days: Vec<_> = days.iter().map(ToString::to_string).collect();
    find_fresh_rollout(root.to_str().unwrap(), SESSION, &days)
}

#[test]
fn fresh_lookup_matches_only_the_exact_basename_key_in_requested_days() {
    with_sessions(|root| {
        let day = root.join(DAY);
        fs::create_dir_all(&day).unwrap();
        for near in [
            format!("not-rollout-time-{SESSION}.jsonl"),
            format!("rollout-time-0{SESSION}.jsonl"),
            format!("rollout-time-{SESSION}0.jsonl"),
            format!("rollout-time-{SESSION}.jsonl.bak"),
            ROLLOUT.replace(SESSION, "017fffff-1234-7abc-8def-001122334456"),
        ] {
            fs::write(day.join(near), "unrelated").unwrap();
        }
        assert!(lookup(root, &[DAY]).is_err());
        fs::write(day.join(ROLLOUT), fresh_fixture()).unwrap();
        let file = lookup(root, &[OTHER_DAY, DAY, DAY]).unwrap();
        assert_eq!(
            recover_file(file, SESSION, WORKSPACE, None).unwrap(),
            EXPECTED
        );
        assert!(lookup(root, &[OTHER_DAY]).is_err());
    });
}

#[test]
fn fresh_lookup_rejects_ambiguity_and_enforces_the_file_limit() {
    with_sessions(|root| {
        let day = root.join(DAY);
        let other = root.join(OTHER_DAY);
        fs::create_dir_all(&day).unwrap();
        fs::create_dir_all(&other).unwrap();
        let path = day.join(ROLLOUT);
        fs::write(&path, fresh_fixture()).unwrap();
        let duplicate = day.join(ROLLOUT.replace("09-02-00", "10-02-00"));
        fs::write(&duplicate, fresh_fixture()).unwrap();
        assert_eq!(
            lookup(root, &[DAY]).unwrap_err(),
            "ambiguous session rollout UUID"
        );
        fs::remove_file(duplicate).unwrap();
        fs::write(
            other.join(ROLLOUT.replace("11-26", "11-25")),
            fresh_fixture(),
        )
        .unwrap();
        assert_eq!(
            lookup(root, &[DAY, OTHER_DAY]).unwrap_err(),
            "ambiguous session rollout UUID"
        );
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_len(MAX_INPUT as u64 + 1)
            .unwrap();
        let file = lookup(root, &[DAY]).unwrap();
        assert_eq!(
            recover_file(file, SESSION, WORKSPACE, None),
            Err("rollout exceeds input byte limit")
        );
    });
}

#[test]
fn fresh_lookup_rejects_scope_escape_and_symlinks() {
    with_sessions(|base| {
        let root = base.join("sessions");
        let day = root.join(DAY);
        let outside = base.join("outside");
        fs::create_dir_all(day.join("nested")).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(day.join("nested").join(ROLLOUT), fresh_fixture()).unwrap();
        fs::write(outside.join(ROLLOUT), fresh_fixture()).unwrap();
        assert!(lookup(&root, &[DAY]).is_err());

        symlink(&outside, root.join(OTHER_DAY)).unwrap();
        assert!(lookup(&root, &[OTHER_DAY]).is_err());
        symlink(&root, base.join("linked-root")).unwrap();
        assert!(lookup(&base.join("linked-root"), &[DAY]).is_err());
        symlink(outside.join(ROLLOUT), day.join(ROLLOUT)).unwrap();
        assert!(lookup(&root, &[DAY]).is_err());

        fs::remove_file(day.join(ROLLOUT)).unwrap();
        fs::write(day.join(ROLLOUT), fresh_fixture()).unwrap();
        assert!(lookup(&root, &[DAY, OTHER_DAY]).is_err());
        symlink(root.join("2026"), root.join("2027")).unwrap();
        assert!(lookup(&root, &["2027/11/26"]).is_err());

        let args = |days: &[&str]| {
            [root.to_str().unwrap(), SESSION, WORKSPACE]
                .into_iter()
                .chain(days.iter().copied())
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        };
        for invalid in [
            "../outside",
            "/2026/11/26",
            "2026//11/26",
            "2026/11/6",
            "2026/02/29",
        ] {
            assert_eq!(run_fresh(&args(&[DAY, invalid])), 2);
        }
        assert_eq!(run_fresh(&args(&[])), 2);
        assert_eq!(run_fresh(&args(&[DAY; 4])), 2);
        assert!(calendar_day(b"2028/02/29", b'/'));
    });
}

#[test]
fn fresh_lookup_bounds_total_entries_across_days() {
    with_sessions(|root| {
        let day = root.join(DAY);
        let other = root.join(OTHER_DAY);
        fs::create_dir_all(&day).unwrap();
        fs::create_dir_all(&other).unwrap();
        fs::write(day.join(ROLLOUT), fresh_fixture()).unwrap();
        for index in 0..MAX_SESSION_ENTRIES {
            File::create(other.join(index.to_string())).unwrap();
        }
        assert_eq!(
            lookup(root, &[DAY, OTHER_DAY]).unwrap_err(),
            "scoped session entry limit exceeded"
        );
    });
}
