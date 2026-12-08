//! `selftest_claude_native_events` executable (see `terraforming_main::selftests::claude_native_events`; launcher `scripts/selftest_claude_native_events.sh`).
fn main() {
    std::process::exit(terraforming_main::selftests::claude_native_events::run());
}
