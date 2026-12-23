//! `bb_host` — the node blackbox's host side: installation (`install`, `host-safety`), the proof-of-capture gate
//! (`verify`) and the legacy removal (`purge`), started by a human with sudo through the launchers
//! `scripts/node_blackbox/install_node_blackbox.sh`, `scripts/host_safety/install_host_safety.sh`,
//! `scripts/node_blackbox/verify_node_blackbox.sh` and `scripts/node_blackbox/purge_host_safety.sh`; `identity` is the
//! node-id resolver behind `scripts/node_blackbox/node_identity.sh`.
//!
//! `--root DIR` stages every file under DIR instead of `/` (a chroot or an image being prepared); see [`host`].
pub mod attribution;
pub mod clock;
pub mod common;
pub mod daemon;
pub mod drop_caches;
pub mod eta_watchdog;
pub mod host;
pub mod host_safety;
pub mod identity;
pub mod install;
pub mod mem_watchdog;
pub mod netconsole;
pub mod purge;
pub mod target;
pub mod thermal_watchdog;
pub mod units;
pub mod verify;
pub mod vram_watchdog;
pub mod watchdog_cli;

use clap::{Arg, ArgAction, ArgMatches, Command};
use std::ffi::OsString;
use std::path::PathBuf;

const ROOT_HELP: &str = "파일 시스템 루트(기본 /). / 가 아니면 /etc·/usr/local/sbin·/proc·/sys·/boot·/run·/var·/dev 를 \
모두 이 디렉터리 아래로 읽고 쓴다(chroot·이미지 스테이징 설치). 이때 --apply 의 권한 조건은 root 가 아니라 이 \
디렉터리의 쓰기 권한이고, 유닛 기동 대기(sleep)는 생략한다. 외부 명령(systemctl·visudo·apt-get …)은 PATH 에서 찾는다";

fn cli() -> Command {
    Command::new("bb_host")
        .about("노드 블랙박스 호스트 측 설치 — 기본은 dry-run, --apply 는 사람이 sudo 로 실행한다")
        .disable_version_flag(true)
        .subcommand_required(true)
        .arg(Arg::new("root").long("root").global(true).value_name("DIR").default_value("/").help(ROOT_HELP))
        .subcommand(
            Command::new("install")
                .about("노드 블랙박스 설치(L1 무재부팅 · L2 netconsole(multi) · L3 efi_pstore 확보, 재부팅 1회). 종료: 0 성공/도움말 · 1 전제·설치·검증 실패 · 2 인자 오류")
                .arg(Arg::new("apply").long("apply").action(ArgAction::SetTrue).help("실제로 설치한다(없으면 dry-run)"))
                .arg(Arg::new("level").long("level").value_name("L1|L2|L3").help("활성화 계층(기본 L1)"))
                .arg(Arg::new("level_word").value_name("LEVEL").value_parser(["L1", "L2", "L3"]).hide(true))
                .arg(Arg::new("suggest_ramoops").long("suggest-ramoops").action(ArgAction::SetTrue).help("ramoops 예약 방식·잔존성 판정만(변경 없음, root 필요)"))
                .arg(Arg::new("logs_root").long("logs-root").value_name("DIR").help("로그 루트(기본 <repo>/docs/logs)"))
                .arg(Arg::new("user").long("user").value_name("NAME").help("sudoers 위임·로그 소유 사용자(기본 SUDO_USER)"))
                .arg(Arg::new("node_id").long("node-id").value_name("SLUG").value_parser(node_id).help("node_id 명시(없으면 manifest 에서 해소)"))
                .arg(Arg::new("now").long("now").value_name("ISO").value_parser(utc_timestamp).help("설치 직후 검증이 찾을 오늘 샘플 파일의 UTC 시각(YYYY-MM-DDTHH:MM:SSZ, 기본 현재 시각)"))
                .arg(Arg::new("manifest").long("manifest").value_name("PATH").help("노드 manifest(output/<topology>/manifest.yaml · 필수) — ETA 절대밴드 abs_band_mib = host_safety.mem_floor_mib(기본값 없음), 수명 유닛의 envelope 재생성도 이 경로를 읽는다")),
        )
        .subcommand(
            Command::new("host-safety")
                .about("호스트 안전체계 설치(memwatch 상시 유닛 · drop-caches+sudoers · earlyoom · SBSA 하드웨어 워치독). 종료: 0 성공/도움말 · 1 전제·설치·검증 실패 · 2 인자 오류")
                .arg(Arg::new("apply").long("apply").action(ArgAction::SetTrue).help("실제로 설치한다(없으면 dry-run)"))
                .arg(Arg::new("with_kdump").long("with-kdump").action(ArgAction::SetTrue).help("폐지됨(2026-07-31) — 사유와 함께 거부한다(종료 2)"))
                .arg(Arg::new("user").long("user").value_name("NAME").help("sudoers 위임 사용자(기본 SUDO_USER)"))
                .arg(Arg::new("earlyoom_deb").long("earlyoom-deb").value_name("PATH").help("오프라인 earlyoom .deb"))
                .arg(Arg::new("watchdog_sec").long("watchdog-sec").value_name("N").default_value("60").help("하드웨어 워치독 타임아웃(초, 하한 15)"))
                .arg(Arg::new("no_watchdog").long("no-watchdog").action(ArgAction::SetTrue).help("하드웨어 워치독 무장을 건너뛴다"))
                .arg(Arg::new("manifest").long("manifest").value_name("PATH").help("노드 manifest(output/<topology>/manifest.yaml · 필수) — memwatch 임계 host_safety.mem_floor_mib · gpu_memory_model(discrete 면 VRAM 워치독 배치, host_safety.vram_margin_mib 필수)")),
        )
        .subcommand(
            Command::new("verify")
                .about("proof-of-capture 게이트 — 비파괴 검사·파괴적 크래시 시험·크래시 후 확인. capture_verified.json 의 capture_proven 은 --post-crash 만 쓴다. 종료: 0 검사 실패 없음/도움말 · 1 전제·검사 실패 · 2 인자 오류 · 3 크래시 시험 거부")
                .arg(Arg::new("check").long("check").action(ArgAction::SetTrue).overrides_with_all(["crash_test", "post_crash"]).help("비파괴 전수 검사(기본)"))
                .arg(Arg::new("crash_test").long("crash-test").action(ArgAction::SetTrue).overrides_with_all(["check", "post_crash"]).help("★파괴적★ 강제 커널 패닉(서빙 컨테이너 없음·포착 수단·--confirm=CRASH-<hostname> 세 게이트)"))
                .arg(Arg::new("post_crash").long("post-crash").action(ArgAction::SetTrue).overrides_with_all(["check", "crash_test"]).help("재부팅 후 efi_pstore 실착지 확인 → capture_proven 확정"))
                .arg(Arg::new("node_id").long("node-id").value_name("SLUG").value_parser(node_id).help("node_id 명시(없으면 manifest 에서 해소)"))
                .arg(Arg::new("logs_root").long("logs-root").value_name("DIR").help("로그 루트(기본 <repo>/docs/logs)"))
                .arg(Arg::new("peer").long("peer").value_name("IP").help("netconsole kmsg 왕복을 시험할 peer"))
                .arg(Arg::new("confirm").long("confirm").value_name("TOKEN").help("--crash-test 확인 문자열"))
                .arg(Arg::new("now").long("now").value_name("ISO").value_parser(utc_timestamp).help("판정 기록 시각·오늘 샘플 파일의 UTC 시각(기본 현재 시각)")),
        )
        .subcommand(
            Command::new("identity")
                .about("node_id 단일 해소기 — 명시 --node-id > manifest self_role > 유일한 role: main(hostname 폴백 없음). 종료: 0 해소(stdout 에 슬러그 한 줄)/도움말 · 1 해소·자체검사 실패 · 2 인자 오류")
                .arg(Arg::new("resolve").long("resolve").action(ArgAction::SetTrue).help("해소한다(기본 동작, node_identity.sh 호출 모양 호환)"))
                .arg(Arg::new("repo").long("repo").value_name("PATH").help("레포 루트(기본 런처 위치에서 파생)"))
                .arg(Arg::new("node_id").long("node-id").value_name("SLUG").value_parser(node_id).help("node_id 명시 override"))
                .arg(Arg::new("self_test").long("self-test").action(ArgAction::SetTrue).help("런처 도달·슬러그 스킴·fail-loud 자체검사(부수효과 없음)")),
        )
        .subcommand(
            Command::new("purge")
                .about("레거시 호스트 안전체계 전면 제거(설치와 분리 — 재설치는 install). 기본 dry-run · Phase 0 시드 선행. 종료: 0 성공/도움말 · 1 전제·제거·검증 실패 · 2 인자 오류")
                .arg(Arg::new("apply").long("apply").action(ArgAction::SetTrue).help("실제로 제거한다(없으면 dry-run, root 필요)"))
                .arg(Arg::new("purge_packages").long("purge-packages").action(ArgAction::SetTrue).help("earlyoom·kdump-tools 패키지까지 제거"))
                .arg(Arg::new("purge_watchdog").long("purge-watchdog").action(ArgAction::SetTrue).help("하드웨어 워치독 drop-in 도 제거(기본 보존)"))
                .arg(Arg::new("seed_dir").long("seed-dir").value_name("DIR").help("Phase 0 시드 디렉터리(기본 <repo>/docs/logs/<node>/seed)"))
                .arg(Arg::new("node_id").long("node-id").value_name("SLUG").value_parser(node_id).help("node_id 명시(없으면 manifest 에서 해소)"))
                .arg(Arg::new("require_seed").long("require-seed").action(ArgAction::SetTrue).overrides_with("no_require_seed").help("Phase 0 시드 선행 요구(기본)"))
                .arg(Arg::new("no_require_seed").long("no-require-seed").action(ArgAction::SetTrue).overrides_with("require_seed").help("시드 선행 요구를 명시 우회")),
        )
}

fn node_id(value: &str) -> Result<String, &'static str> {
    if value.is_empty() || role_contract::identity::valid_slug(value.as_bytes()) {
        Ok(value.to_owned())
    } else {
        Err("node_id 가 스킴 위반이다(정규식 ^[a-z][a-z0-9-]{0,31}$)")
    }
}

fn utc_timestamp(value: &str) -> Result<String, &'static str> {
    // The sample path uses the first ten bytes and the verifier records the original value.
    const SHAPE: &[u8] = b"0000-00-00T00:00:00Z";
    let matches_shape = value.len() == SHAPE.len()
        && value
            .bytes()
            .zip(SHAPE.iter().copied())
            .all(|(actual, expected)| {
                if expected == b'0' {
                    actual.is_ascii_digit()
                } else {
                    actual == expected
                }
            });
    if matches_shape && crate::pytime::strptime(value, "%Y-%m-%dT%H:%M:%SZ").is_some() {
        Ok(value.to_owned())
    } else {
        Err("유효한 UTC 시각(YYYY-MM-DDTHH:MM:SSZ)이 필요하다")
    }
}

fn s(m: &ArgMatches, k: &str) -> Option<String> {
    m.get_one::<String>(k).cloned()
}

/// Parses `argv` (without the program name) and runs the subcommand; the return value is the exit code. Usage errors
/// are exit 2, help is exit 0.
pub fn main_with(argv: impl IntoIterator<Item = OsString>) -> i32 {
    let m = match cli().try_get_matches_from(std::iter::once(OsString::from("bb_host")).chain(argv))
    {
        Ok(m) => m,
        Err(e) => {
            let code = if e.use_stderr() { 2 } else { 0 };
            let _ = e.print();
            return code;
        }
    };
    let root = PathBuf::from(s(&m, "root").unwrap_or_else(|| "/".into()));
    match m.subcommand() {
        Some(("install", sm)) => {
            let level = s(sm, "level")
                .or_else(|| s(sm, "level_word"))
                .unwrap_or_else(|| "L1".into());
            install::run(install::Args {
                root,
                apply: sm.get_flag("apply"),
                level,
                suggest_ramoops: sm.get_flag("suggest_ramoops"),
                logs_root: s(sm, "logs_root"),
                user: s(sm, "user"),
                node_id: s(sm, "node_id"),
                now: s(sm, "now"),
                manifest: s(sm, "manifest"),
            })
        }
        Some(("host-safety", sm)) => host_safety::run(host_safety::Args {
            root,
            apply: sm.get_flag("apply"),
            with_kdump: sm.get_flag("with_kdump"),
            user: s(sm, "user"),
            earlyoom_deb: s(sm, "earlyoom_deb"),
            watchdog_sec: s(sm, "watchdog_sec").unwrap_or_else(|| "60".into()),
            no_watchdog: sm.get_flag("no_watchdog"),
            manifest: s(sm, "manifest"),
        }),
        Some(("verify", sm)) => verify::run(verify::Args {
            root,
            mode: if sm.get_flag("crash_test") {
                verify::Mode::Crash
            } else if sm.get_flag("post_crash") {
                verify::Mode::Post
            } else {
                verify::Mode::Check
            },
            node_id: s(sm, "node_id"),
            logs_root: s(sm, "logs_root"),
            peer: s(sm, "peer"),
            confirm: s(sm, "confirm"),
            now: s(sm, "now"),
        }),
        Some(("identity", sm)) => identity::run(identity::Args {
            repo: s(sm, "repo"),
            node_id: s(sm, "node_id"),
            self_test: sm.get_flag("self_test"),
        }),
        Some(("purge", sm)) => purge::run(purge::Args {
            root,
            apply: sm.get_flag("apply"),
            purge_packages: sm.get_flag("purge_packages"),
            purge_watchdog: sm.get_flag("purge_watchdog"),
            seed_dir: s(sm, "seed_dir"),
            node_id: s(sm, "node_id"),
            require_seed: !sm.get_flag("no_require_seed"),
        }),
        _ => 2,
    }
}
