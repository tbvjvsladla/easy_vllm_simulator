use super::{intake::intake_with, *};

fn ssh() -> Ssh {
    Ssh {
        host: "main.example".into(),
        user: "wiki".into(),
        repo_root: "/main".into(),
        wiki_dir: "__llm-wiki".into(),
        identity_file: "/keys/id".into(),
        known_hosts: "/keys/hosts".into(),
        node_id: "sub-a".into(),
        source: "output/single/manifest.yaml".into(),
    }
}

fn reply(status: u8, stdout: &str, stderr: &str) -> Result<Reply> {
    Ok(Reply {
        status: Some(status),
        stdout: stdout.into(),
        stderr: stderr.into(),
    })
}

#[test]
fn wire_preserves_arguments_and_remote_streams_and_refusal() {
    let ssh = ssh();
    let argv = ["query", "--terms", "문서  'a;b'\n", "--limit", "2"].map(str::to_owned);
    for status in [0, 1, 126] {
        let result = forward_with(&ssh, &argv, &mut |program, args, cwd, max| {
            assert_eq!(program, "ssh");
            assert_eq!(cwd, None);
            assert_eq!(max, 64 * 1024 * 1024);
            assert_eq!(
                &args[..15],
                [
                    "-F",
                    "/dev/null",
                    "-o",
                    "BatchMode=yes",
                    "-o",
                    "StrictHostKeyChecking=yes",
                    "-o",
                    "UserKnownHostsFile=/keys/hosts",
                    "-o",
                    "IdentitiesOnly=yes",
                    "-o",
                    "ConnectTimeout=10",
                    "-i",
                    "/keys/id",
                    "wiki@main.example"
                ]
            );
            assert_eq!(
                decode_argv(args[15].strip_prefix("wiki-desk-v1 ").unwrap()).unwrap(),
                argv
            );
            reply(status, "stdout\n", "stderr\n")
        })
        .unwrap();
        assert_eq!(
            (result.code, result.stdout.as_str(), result.stderr.as_str()),
            (status, "stdout\n", "stderr\n")
        );
    }
    let result = forward_with(&ssh, &argv, &mut |_, _, _, _| {
        reply(255, "discard", " unreachable \n")
    })
    .unwrap();
    assert_eq!(result.code, 4);
    assert!(result.stderr.is_empty());
    assert_eq!(result.stdout, "{\"ok\":false,\"error\":\"library-unreachable\",\"command\":\"query\",\"stage\":\"ssh\",\"status\":255,\"stderr\":\"unreachable\"}\n");
    assert_eq!(decode_argv("WyJzdG!F0dXMiXQ==").unwrap(), ["status"]);
    assert!(decode_argv("e30").is_err());
    assert_eq!(
        remote_reason("source\n  TypeError: bad input\n  at code"),
        "TypeError: bad input"
    );
}

#[test]
fn intake_is_additive_and_retries_only_the_final_request_with_one_id() {
    let ssh = ssh();
    let local = TempDir::intake().unwrap();
    fs::create_dir_all(local.0.join("docs/plan/tmp")).unwrap();
    for path in ["keep.md", "skip.md", "tmp/hidden.md", "skip.txt"] {
        fs::write(local.0.join("docs/plan").join(path), path).unwrap();
    }
    let mut first_sync = Vec::new();
    let mut stage = 0;
    let report = intake_with(&ssh, &local.0, &[], Some("fixed-id-0001"), &mut |program, args, cwd, _| {
        stage += 1;
        match stage {
            1 => {
                assert!(args.last().unwrap().ends_with(&encode_argv(&["contract".into()])));
                reply(0, r#"{"source_suffixes":[".md"],"node_intake_excluded":["docs/plan/skip.md"]}"#, "")
            }
            2 => {
                assert_eq!(program, "rsync");
                assert_eq!(cwd, Some(local.0.as_path()));
                assert!(args.iter().any(|arg| arg == "--relative"));
                assert!(!args.iter().any(|arg| arg.starts_with("--delete")));
                assert_eq!(args.last().unwrap(), "wiki@main.example:.");
                reply(0, "", "")
            }
            3 => {
                assert_eq!(program, "rsync");
                let manifest = cwd.unwrap().join(crate::shelf::INTAKE_MANIFEST);
                let parsed = parse_json(&fs::read_to_string(manifest).unwrap())?;
                assert_eq!(parsed["entries"].as_array().unwrap().len(), 1);
                assert_eq!(parsed["entries"][0][0], "docs/plan/keep.md");
                reply(0, "", "")
            }
            4..=6 => {
                let argv = decode_argv(args.last().unwrap().split_once(' ').unwrap().1)?;
                assert_eq!(&argv[..5], ["sync", "--apply", "--request-id", "fixed-id-0001", "--payload-sha"]);
                if stage == 4 { first_sync.clone_from(&argv); }
                assert_eq!(argv, first_sync);
                if stage < 6 { reply(255, "", "retry") } else { reply(0, r#"{"replayed":true}"#, "") }
            }
            _ => panic!("unexpected call {stage}"),
        }
    }).unwrap();
    assert_eq!(stage, 6);
    assert_eq!(report["ingest_status"], "ingested");
    assert_eq!(report["files"], 1);
    assert_eq!(report["replayed"], true);
    assert_eq!(report["payload_sha256"], first_sync[5]);

    for (failed_call, name, code) in [
        (1, "contract", 255),
        (2, "rsync", 12),
        (3, "rsync-manifest", 10),
        (4, "sync", 255),
    ] {
        let mut call = 0;
        let deferred = intake_with(
            &ssh,
            &local.0,
            &[],
            Some("fixed-id-0001"),
            &mut |_, _, _, _| {
                call += 1;
                if call >= failed_call {
                    reply(code, "", " transport down \n")
                } else {
                    reply(0, r#"{"source_suffixes":[".md"]}"#, "")
                }
            },
        )
        .unwrap();
        assert_eq!(
            deferred,
            json!({"ingest_status":"not-yet-ingested", "stage":name, "status":code, "stderr":"transport down"})
        );
        assert_eq!(call, if name == "sync" { 6 } else { failed_call });
    }
}
