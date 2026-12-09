//! `fetch_sub_docs.sh` (main-only: the main mirrors a sub's docs; plan_26120905 X3) checks the campaign-read runtime before
//! any remote access: with no runtime it stops with exit 127 and both launchers' messages and calls neither `ssh` nor
//! `rsync`; with a runtime present the guard passes silently and starts no actor (validate-only). Moved here from the
//! sub-delivered adversarial-benchmark crate, whose checks run on a sub where this script is never delivered.

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn skills_dir() -> PathBuf {
    fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")).expect("skills dir")
}

fn scratch(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("fetch_sub_docs").join(format!("{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("scratch");
    fs::canonicalize(&path).expect("canonical scratch")
}

struct Ran {
    status: Option<i32>,
    stderr: Vec<u8>,
}

fn spawn(program: &str, args: &[String], env: &[(String, String)], cwd: &Path) -> Ran {
    let mut child = Command::new(program)
        .args(args)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    child.stdin.take().unwrap().write_all(b"").ok();
    let out = child.wait_with_output().expect("wait");
    Ran { status: out.status.code(), stderr: out.stderr }
}

/// A stand-in campaign-read runtime that records its argv and the validate-only flag.
fn recorder(dir: &Path) -> PathBuf {
    let path = dir.join("campaign_read");
    fs::write(
        &path,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$STUB_OUT.argv\"\nprintf '%s' \"${CAMPAIGN_READ_VALIDATE_ONLY-unset}\" > \"$STUB_OUT.validate\"\n",
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn fetch_sub_docs_validates_the_runtime_before_any_remote_access() {
    let script = skills_dir().join("upstream-version-watch/scripts/fetch_sub_docs.sh");
    let base = scratch("fetch-guard");
    let src = base.join("src");
    let scripts = src.join(".claude/skills/terraforming_node/scripts");
    fs::create_dir_all(&scripts).unwrap();
    fs::copy(skills_dir().join("terraforming_node/scripts/campaign_init.sh"), scripts.join("campaign_init.sh")).unwrap();
    let bin_dir = base.join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    for tool in ["ssh", "rsync"] {
        let stub = bin_dir.join(tool);
        fs::write(&stub, format!("#!/bin/sh\necho {tool} >> \"{}\"\n", base.join("remote-calls").display())).unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let run_fetch = |bin: Option<&Path>| {
        let mut env = vec![
            ("PATH".to_string(), format!("{}:/usr/bin:/bin", bin_dir.display())),
            ("SRC".into(), format!("{}/", src.display())),
            ("STUB_OUT".into(), base.join("stub").display().to_string()),
        ];
        if let Some(b) = bin {
            env.push(("CAMPAIGN_READ_BIN".into(), b.display().to_string()));
        }
        spawn("bash", &[script.display().to_string()], &env, &base)
    };
    let ran = run_fetch(None);
    assert_eq!(ran.status, Some(127));
    let err = String::from_utf8_lossy(&ran.stderr);
    assert!(
        err.contains("[campaign_init] ERROR Rust 실행파일이 없다/실행 불가") && err.contains("[fetch] ERROR 캠페인 읽기 런타임"),
        "{err}"
    );
    assert!(!base.join("remote-calls").exists(), "no remote access after a failed availability check");
    // a present runtime: the guard passes silently and runs no business (the script then continues on its own terms)
    let good = recorder(&base);
    let ran = run_fetch(Some(&good));
    assert!(!String::from_utf8_lossy(&ran.stderr).contains("캠페인 읽기 런타임"), "{}", String::from_utf8_lossy(&ran.stderr));
    assert!(!base.join("stub.argv").exists(), "validate-only started no actor");
}
