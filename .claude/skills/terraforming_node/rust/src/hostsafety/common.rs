//! What the installers, the verifier and the purger share: the run context (prefix, `--apply`, the single FAIL
//! verdict), where the assets are, the node identity and the sudoers/earlyoom steps.
use super::host::{find_repo, Host};
use super::units::{self, Dir, Source};
use role_contract::identity::{self, Profile};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// One run of a subcommand. `fail` is the single verdict: assigned, never counted (exit codes stay 0/1/2).
pub struct Ctx {
    pub host: Host,
    pub apply: bool,
    pub prefix: &'static str,
    pub fail: bool,
}

impl Ctx {
    pub fn say(&self, msg: impl AsRef<str>) {
        println!("[{}] {}", self.prefix, msg.as_ref());
    }

    /// A step that changes the host: under `--apply` it is done and a failure is reported and raises FAIL; otherwise
    /// it is only listed (`(dry-run) <what>`).
    pub fn step(&mut self, what: &str, act: impl FnOnce(&Host) -> Result<(), String>) -> bool {
        if !self.apply {
            println!("            (dry-run) {what}");
            return true;
        }
        match act(&self.host) {
            Ok(()) => true,
            Err(e) => {
                self.say(format!("   ✗ 실패({e}): {what}"));
                self.fail = true;
                false
            }
        }
    }

    /// A step that runs an external program (`run CMD …` of the original scripts).
    pub fn cmd(&mut self, argv: &[&str]) -> bool {
        let what = argv.join(" ");
        self.step(&what, |h| {
            let o = h.run(argv);
            if o.ok() {
                Ok(())
            } else {
                Err(format!("rc={}", o.code))
            }
        })
    }
}

/// Where the launchers and their sibling assets are. The launcher passes its own path in `TERRAFORMING_OWNER_PATH`
/// (`…/scripts/{host_safety,node_blackbox}/<name>.sh` on the main checkout, `.claude/runtime/{host_safety,node_blackbox}/`
/// on a Sub); the executables are the ones next to this program (`target/release/`).
pub struct Assets {
    pub host_safety: PathBuf,
    pub node_blackbox: PathBuf,
    pub rust: PathBuf,
    /// The launcher the human typed (for the next-step lines).
    pub launcher_dir: PathBuf,
}

impl Assets {
    pub fn locate() -> Result<Assets, String> {
        let owner = std::env::var_os("TERRAFORMING_OWNER_PATH")
            .filter(|v| !v.is_empty())
            .ok_or("TERRAFORMING_OWNER_PATH 미설정 — install_*.sh·verify_*.sh·purge_*.sh 런처로 실행하라")?;
        let launcher_dir = Path::new(&owner).parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
        let base = launcher_dir.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from(".."));
        let exe = std::env::current_exe().map_err(|e| format!("실행파일 위치를 알 수 없다: {e}"))?;
        let rust = exe.parent().map(Path::to_path_buf).unwrap_or_default();
        Ok(Assets {
            host_safety: base.join("host_safety"),
            node_blackbox: base.join("node_blackbox"),
            rust,
            launcher_dir,
        })
    }

    pub fn source(&self, s: Source) -> PathBuf {
        match s {
            Source::Script(Dir::HostSafety, rel) => self.host_safety.join(rel),
            Source::Script(Dir::NodeBlackbox, rel) => self.node_blackbox.join(rel),
            Source::Rust(name) => self.rust.join(name),
        }
    }

    pub fn repo(&self) -> Option<PathBuf> {
        find_repo(&self.node_blackbox).or_else(|| find_repo(&self.launcher_dir))
    }

    pub fn nb_launcher(&self, name: &str) -> String {
        self.node_blackbox.join(name).display().to_string()
    }
}

/// The node id: an explicit `--node-id` (slug scheme `^[a-z][a-z0-9-]{0,31}$`) or the manifest's, resolved by the single
/// owner `role_contract::identity` (no hostname fallback). Messages go to stderr; `None` = fail-loud.
pub fn node_id(repo: Option<&Path>, explicit: Option<&str>) -> Option<String> {
    if let Some(v) = explicit.filter(|v| !v.is_empty()) {
        if identity::valid_slug(v.as_bytes()) {
            return Some(v.to_string());
        }
        eprintln!("[node-identity] FAIL: --node-id='{v}' 가 스킴 위반이다(정규식 ^[a-z][a-z0-9-]{{0,31}}$).");
        return None;
    }
    let Some(repo) = repo else {
        eprintln!("[node-identity] FAIL: repo 루트를 못 찾았다(node_id 해소 불가).");
        return None;
    };
    let env = |name: &str| std::env::var_os(name);
    let (a, c, l) = (env("LC_ALL"), env("LC_CTYPE"), env("LANG"));
    let profile = Profile::from_locale_variables(
        a.as_deref().map(|v| v.as_bytes()),
        c.as_deref().map(|v| v.as_bytes()),
        l.as_deref().map(|v| v.as_bytes()),
    );
    let r = identity::resolve(repo.as_os_str().as_bytes(), profile);
    eprint!("{}", String::from_utf8_lossy(&r.stderr));
    if r.status != 0 {
        return None;
    }
    let v = String::from_utf8_lossy(&r.stdout).trim_end_matches('\n').to_string();
    (!v.is_empty()).then_some(v)
}

/// Places the single NOPASSWD sudoers fragment: the candidate passes `visudo -cf`, is placed with mode 0440, and the
/// placed file is re-read (present, mode 440, `visudo -cf` again) before ✓ is printed. sudo ignores a fragment of any
/// other mode, so a fragment that is present but not 0440 is a failure.
pub fn place_sudoers(ctx: &mut Ctx, user: &str, indent: &str) {
    let line = units::sudoers_line(user);
    let frag = units::SUDOERS_FRAGMENT;
    if !ctx.apply {
        println!("            (dry-run) sudoers {frag} ← {}", line.trim_end());
        return;
    }
    let cand = std::env::temp_dir().join(format!("bb-host-sudoers-{}", std::process::id()));
    let written = std::fs::write(&cand, &line);
    let cand_s = cand.display().to_string();
    let cand_ok = written.is_ok() && ctx.host.run(&["visudo", "-cf", &cand_s]).ok();
    if cand_ok {
        let placed = ctx.host.write(frag, &line, 0o440);
        let placed_s = ctx.host.p(frag).display().to_string();
        let ok = placed.is_ok()
            && ctx.host.is_file(frag)
            && ctx.host.mode(frag).as_deref() == Some("440")
            && ctx.host.run(&["visudo", "-cf", &placed_s]).ok();
        if ok {
            ctx.say(format!("{indent}✓ sudoers(visudo 검증 통과 · {frag} 0440 배치 확인)"));
        } else {
            if let Err(e) = placed {
                ctx.say(format!("{indent}✗ 실패({e}): install -m 0440 → {frag}"));
            }
            ctx.say(format!("{indent}✗ sudoers 배치 실패: {frag} (실재·모드 0440·배치본 visudo 재검증 중 하나가 실패)"));
            ctx.say(format!("{indent}  확인: ls -l {frag} · visudo -cf {frag}"));
            ctx.fail = true;
        }
    } else {
        ctx.say(format!("{indent}✗ sudoers 후보 visudo 검증 실패 — 미설치"));
        ctx.fail = true;
    }
    let _ = std::fs::remove_file(&cand);
}

/// earlyoom as the process-level last line: installed from a staged `.deb` when one is given (dpkg, then apt as the
/// fallback) or from apt, its defaults written, enabled and restarted, then judged by `is-active`.
pub fn ensure_earlyoom(ctx: &mut Ctx, deb: Option<&Path>, blackbox: bool, indent: &str, missing_hint: &str) {
    if !ctx.apply {
        return;
    }
    if ctx.host.which("earlyoom").is_none() {
        let deb_ok = deb.map(|d| d.display().to_string());
        let installed = match deb_ok {
            Some(d) => ctx.host.run(&["dpkg", "-i", &d]).ok() || ctx.host.run(&["apt-get", "install", "-y", "earlyoom"]).ok(),
            None => ctx.host.run(&["apt-get", "install", "-y", "earlyoom"]).ok(),
        };
        if !installed {
            ctx.say(format!("{indent}✗ earlyoom 설치 실패({missing_hint})"));
        }
    }
    if ctx.host.which("earlyoom").is_none() {
        ctx.say(format!("{indent}✗ earlyoom 없음 — 설치되지 않았다({missing_hint})"));
        ctx.fail = true;
        return;
    }
    if let Err(e) = ctx.host.write("/etc/default/earlyoom", units::earlyoom_defaults(blackbox), 0o644) {
        ctx.say(format!("{indent}✗ /etc/default/earlyoom 기록 실패: {e}"));
        ctx.fail = true;
    }
    ctx.host.run(&["systemctl", "enable", "--now", "earlyoom"]);
    ctx.host.run(&["systemctl", "restart", "earlyoom"]);
    if ctx.host.run(&["systemctl", "is-active", "--quiet", "earlyoom"]).ok() {
        ctx.say(format!("{indent}✓ earlyoom active"));
    } else {
        ctx.say(format!("{indent}✗ earlyoom 비활성"));
        ctx.fail = true;
    }
}

/// The first `earlyoom_*.deb` in `dir` (name order).
pub fn staged_deb(dir: &Path) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("earlyoom_") && n.ends_with(".deb"))
        })
        .collect();
    found.sort();
    found.into_iter().next()
}

/// `--apply` refused for lack of privilege: the live host needs root, a staging root must be writable.
pub fn privilege_refusal(ctx: &Ctx, live_hint: &str) -> String {
    if ctx.host.staged {
        format!("FAIL: --apply 는 스테이징 루트 쓰기 권한 필요 — {} 에 쓸 수 없다", ctx.host.root.display())
    } else {
        format!("FAIL: --apply 는 root 필요 — {live_hint}")
    }
}
