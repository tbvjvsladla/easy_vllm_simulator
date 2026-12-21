//! `vllm_drop_caches` — the single-purpose helper installed as `/usr/local/sbin/vllm-drop-caches`: it drops the page
//! cache (the GB10's unified memory is shared between the OS page cache and CUDA, so the load gate and the teardown
//! routines call it). The sudoers line delegates exactly this path without arguments, so the executable takes none and
//! ignores any it is given; it has no sub-commands.
use super::clock;

pub const DROP_FILE: &str = "/proc/sys/vm/drop_caches";

/// The helper with the caller's effective user id and the file that receives the request. Returns the exit code:
/// 0 done · 1 not root or the write failed.
pub fn run_with(euid: u32, drop_file: &str) -> i32 {
    if euid != 0 {
        eprintln!("[vllm-drop-caches] root 필요: sudo -n /usr/local/sbin/vllm-drop-caches");
        return 1;
    }
    // SAFETY: sync has no preconditions.
    unsafe { libc::sync() };
    if let Err(e) = std::fs::write(drop_file, "3\n") {
        eprintln!("[vllm-drop-caches] {drop_file} 쓰기 실패: {e}");
        return 1;
    }
    println!(
        "[vllm-drop-caches] done {}",
        clock::iso(clock::epoch_secs())
    );
    0
}

pub fn main_with() -> i32 {
    // SAFETY: geteuid has no preconditions.
    run_with(unsafe { libc::geteuid() }, DROP_FILE)
}
