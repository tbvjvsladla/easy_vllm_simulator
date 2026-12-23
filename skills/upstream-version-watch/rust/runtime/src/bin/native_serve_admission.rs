//! Stable read-only admission entrypoint in the node-local upstream runtime.
use std::{
    env, fs, io,
    os::unix::{fs::MetadataExt, process::CommandExt},
    process::{Command, ExitCode},
};

fn run() -> io::Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args == ["--help"] {
        println!("native_serve_admission --verify-live REPO TOPOLOGY CAMPAIGN CELL RUN");
        return Ok(());
    }
    if args.len() != 6 || args[0] != "--verify-live" {
        return Err(io::Error::other(
            "expected --verify-live REPO TOPOLOGY CAMPAIGN CELL RUN",
        ));
    }
    let sibling = env::current_exe()?.with_file_name("native_vllm_scope");
    let meta = fs::symlink_metadata(&sibling)?;
    // SAFETY: geteuid takes no arguments.
    let uid = unsafe { libc::geteuid() };
    if !meta.is_file() || meta.uid() != uid || meta.mode() & 0o022 != 0 || meta.mode() & 0o100 == 0
    {
        return Err(io::Error::other("untrusted node-local Native scope owner"));
    }
    Err(Command::new(sibling).args(args).env_clear().exec())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("native_serve_admission: {error}");
            ExitCode::FAILURE
        }
    }
}
