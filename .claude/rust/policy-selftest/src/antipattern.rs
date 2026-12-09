//! Port of `.claude/policies/runtime/antipattern_scan.py`: harness antipattern inventory + removal tripwire +
//! public-surface tripwire. Messages, exit codes and the JSONL inventory are the original's.
use crate::gitx;
use crate::pytext::{self, py_splitlines, py_strip, take_chars};
use agent_runtime_support::json;
use agent_runtime_support::serde_json::Value;
use fancy_regex::Regex;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;

pub const SELF_REL: &str = ".claude/policies/runtime/antipattern_scan.py";
/// This Rust port, which spells every removed shape in [`REMOVED_SHAPES`]: the definition of a shape is not an instance.
pub const SELF_RS: &str = ".claude/rust/policy-selftest/src/antipattern.rs";
pub const RC_OK: i32 = 0;
pub const RC_ARGS: i32 = 2;
pub const RC_REVIVED: i32 = 3;

pub struct Shape {
    pub id: &'static str,
    pub path_re: &'static str,
    pub pattern: &'static str,
    pub why: &'static str,
}

pub const REMOVED_SHAPES: [Shape; 40] = [
    Shape {
        id: "G-A1-sonnet-gate",
        path_re: r"^\.claude/skills/terraforming_node/rust-main/src/(agent_control(/[a-z_]+)?|provider_[a-z_]+)\.rs$",
        pattern: r#"request\[["']model["']\]\s*!=\s*["']sonnet["']|REQUESTED_MODEL_NOT_SONNET"#,
        why: "모델 게이트 — 모델은 요청의 선언이고 실행 모델은 기록한다(G-A1)",
    },
    Shape {
        id: "G-A2-grade-table",
        path_re: concat!(
            r"^\.claude/skills/terraforming_node/scripts/(turn_budget|relay|bootstrap_canary)\.py$",
            r"|^\.claude/rust/role-contract/src/turn_budget\.rs$",
            r"|^\.claude/skills/adversarial-benchmark/rust-main/src/(bin/)?turn_budget[^/]*\.rs$"
        ),
        pattern: r"^GRADES\s*=|MAX_ATTEMPTS_BEFORE_HITL|ESCALATION_FACTOR|GRADE_MAX_TURNS",
        why: "턴 예산 등급표 — 예산은 선언이다(G-A2)",
    },
    Shape {
        id: "G-C3-bench-drift-gate",
        path_re: concat!(
            r"^\.claude/skills/adversarial-benchmark/scripts/resolve_bench_tool\.(py|sh)$",
            r"|^\.claude/skills/adversarial-benchmark/rust/src/(bin/)?(bench_tool|resolve_bench_tool)[^/]*\.rs$"
        ),
        pattern: r"RC_DRIFT",
        why: "벤치 도구 digest 드리프트 게이트 — digest 는 provenance 다(G-C3)",
    },
    Shape {
        id: "G-B1-overhead-default",
        path_re: r"^\.claude/(skills/.*/scripts/.*|policies/.*)\.(py|sh)$",
        pattern: r#"(overhead[_-]?mib\W{0,12}|OVERHEAD_MIB["']?\s*[:=-]{1,2}\s*)12288|:-12288"#,
        why: "예산 overhead 기본값 12288 — 선언 필수(G-B1 · 정상 로드 사살 실적)",
    },
    Shape {
        id: "G-B2-ttl-mirror",
        path_re: concat!(
            r"^\.claude/(skills/upstream-version-watch/scripts/(single_serve_up|multinode_serve_smoke)\.sh",
            r"|skills/terraforming_node/rust/src/renew_loop\.rs)$"
        ),
        pattern: r"(TTL_S\s*=\s*7200|:-7200|BUDGET_TTL_MIN_S\s*=\s*7200)",
        why: "예산 TTL 손기재 — 단일 소유자(blackbox_session budget-defaults)에게 묻는다(G-B2)",
    },
    Shape {
        id: "G-B3-decl-const-mirror",
        path_re: r"^\.claude/skills/(terraforming_node/scripts/node_blackbox/.*|upstream-version-watch/scripts/multinode_serve_smoke\.sh)$",
        pattern: concat!(
            r#"(BB_DECL_(MARGIN|MIN_CEILING)_MIB="?\$\{BB_DECL_[A-Z_]+:-[0-9]"#,
            r"|_(WD|DECL)_FALLBACK\s*=\s*\{",
            r"|_WD_MARGIN=[0-9]|_WD_MIN_CEIL=[0-9])"
        ),
        why: "선언 상수 거울 — 정본은 blackbox_eta.DEFAULTS / eta_params.env 하나다(G-B3)",
    },
    Shape {
        id: "G-B6-ready-max-default",
        path_re: r"^\.claude/skills/upstream-version-watch/scripts/multinode_serve_smoke\.sh$",
        pattern: r"READY_MAX:-[0-9]",
        why: "READY_MAX 기본값 — 로드 시간은 모델·HW 의 함수라 선언한다(G-B6)",
    },
    Shape {
        id: "G-C1-worktree-drift-gate",
        path_re: r"^\.claude/rust/policy-audit/src/registry\.rs$",
        pattern: r"worktree_drift|_git_worktree_blob_sha",
        why: "정책 증거의 워크트리 대조 — 드리프트는 git status 가 답한다(G-C1)",
    },
    // ── plan_26120817 stage 5 (D13): the shapes stages 0–4 removed. Each path scope names where the shape was removed
    //    (render sources, harness scripts, runtime `src/`); legitimate homes stay outside it: the ledgers
    //    (`.claude/policies/*.json`), the rendered `output/` trees, the history docs, the negative tests under `checks/`
    //    that plant or assert-absent a shape, and this definition file (skipped by `SELF_RS`).
    Shape {
        id: "H-D3-exempt-version",
        path_re: r"^\.claude/(skills/[^/]+/(rust/.*/src|rust/src|scripts)/.*\.(rs|sh)|rust/[^/]+/src/.*\.rs)$",
        pattern: r"\bEXEMPT_VERSION\b",
        why: "천장 면제 버전 상수 — 천장은 원장(requirements_ceiling_ledger)이 duplicate/withdrawn/applied 로 판정한다(D3)",
    },
    Shape {
        id: "H-D3-known-incompat",
        path_re: r"^\.claude/(skills/[^/]+/(rust/.*/src|rust/src|scripts)/.*\.(rs|sh)|rust/[^/]+/src/.*\.rs)$",
        pattern: r"\bKNOWN_INCOMPAT\b",
        why: "손 천장 표 상수 — 천장의 정본은 추적 원장 requirements_ceiling_ledger.json 이다(D3)",
    },
    Shape {
        id: "H-D1-vllm-version-default",
        path_re: concat!(
            r"^(Dockerfile[^/]*\.template|docker-compose[^/]*\.template\.yaml",
            r"|\.claude/skills/upstream-version-watch/(templates/[^/]+|assets/build_plane/Dockerfile[^/]*)",
            r"|\.claude/skills/[^/]+/scripts/.*\.sh)$"
        ),
        pattern: r"VLLM_VERSION:-[0-9]",
        why: "compose 의 침묵 기본 vLLM 버전 — target 은 HITL 값 또는 조회 시점 최신 릴리즈, 미해소면 정지(D1)",
    },
    Shape {
        id: "H-D6-gmu-grid",
        path_re: r"^\.claude/skills/vllm-recipe-explorer/(rust/runtime/src/.*\.rs|scripts/.*\.sh)$",
        pattern: r"\[\s*0\.85\s*,\s*0\.90?\s*,\s*0\.95\s*\]",
        why: "gmu 격자 — unified 는 gmu_policy 의 단일 상수, discrete 는 미지정이다(D6)",
    },
    Shape {
        id: "H-D5-context-cap",
        path_re: r"^\.claude/skills/vllm-recipe-explorer/(rust/runtime/src/.*\.rs|scripts/.*\.sh)$",
        pattern: concat!(
            r"\.min\(\s*(big\(\s*)?131072\b",
            r"|\[\s*4096\s*,\s*8192\s*,\s*16384\s*,\s*32768\s*\]"
        ),
        why: "context 손 상한 131072·4096~32768 폴백 — 상한은 config(max_position_embeddings+rope) 파생, 부재는 원장 대체+출처(D5)",
    },
    Shape {
        id: "H-D4-source-build-min",
        path_re: r"^\.claude/(skills/[^/]+/(rust/.*/src|rust/src|scripts)/.*\.(rs|sh)|rust/[^/]+/src/.*\.rs)$",
        pattern: r"\bSOURCE_BUILD_MIN\b",
        why: "빌드 트랙 torch 임계 상수 — wheel 우선(NGC torch 접두어 일치+아키텍처 wheel 자산), 아니면 source 제안(D4·D8)",
    },
    Shape {
        id: "H-D9-ray-pin",
        path_re: concat!(
            r"^(Dockerfile[^/]*\.template|docker-compose[^/]*\.template\.yaml",
            r"|\.claude/skills/upstream-version-watch/(templates/[^/]+|assets/build_plane/Dockerfile[^/]*)",
            r"|\.claude/skills/[^/]+/scripts/.*\.sh)$"
        ),
        pattern: r"\bray==[0-9]|RAY_VERSION\s*=\s*[0-9]|RAY_VERSION:-[0-9]",
        why: "ray 손 핀 — 대상 requirements 의 선언, 없으면 source_build_ledger.json 의 ray 항목을 렌더한다(D9)",
    },
    Shape {
        id: "H-D9-build-jobs-literal",
        path_re: concat!(
            r"^(Dockerfile[^/]*\.template|docker-compose[^/]*\.template\.yaml",
            r"|\.claude/skills/upstream-version-watch/(templates/[^/]+|assets/build_plane/Dockerfile[^/]*)",
            r"|\.claude/skills/[^/]+/scripts/.*\.sh)$"
        ),
        pattern: r"BUILD_JOBS\s*=\s*[0-9]|BUILD_JOBS:-[0-9]",
        why: "빌드 병렬도 손 기본값 — manifest host_safety(host_cpu_count·host_ram_mib−mem_floor_mib)÷원장 compile_job_mib 렌더(D9)",
    },
    Shape {
        id: "H-D9-torch-cuda-arch-literal",
        path_re: concat!(
            r"^(Dockerfile[^/]*\.template|docker-compose[^/]*\.template\.yaml",
            r"|\.claude/skills/upstream-version-watch/(templates/[^/]+|assets/build_plane/Dockerfile[^/]*)",
            r"|\.claude/skills/[^/]+/scripts/.*\.sh)$"
        ),
        pattern: r#"TORCH_CUDA_ARCH(_LIST)?\s*=\s*["']?[0-9]|TORCH_CUDA_ARCH(_LIST)?:-[0-9]"#,
        why: "CUDA arch 손 리터럴(12.1a 등) — manifest compute_capability 에서 렌더 파생한다(D9)",
    },
    Shape {
        id: "H-D6p-memwatch-default-thresh",
        path_re: r"^\.claude/skills/[^/]+/(rust/.*/src|rust/src|scripts)/.*\.(rs|sh)$",
        pattern: r"\bDEFAULT_THRESH_MIB\b",
        why: "메모리 워치독 기본 임계 — 임계는 manifest host_safety.mem_floor_mib 이고 누락은 사용 오류다(D6')",
    },
    Shape {
        id: "H-D12-watchdog-thresh-literal",
        path_re: r"^\.claude/skills/[^/]+/(rust/.*/src|rust/src|scripts)/.*\.(rs|sh)$",
        pattern: r"WATCHDOG_THRESH_MIB(:-|\s*:\s*[ui](64|32|size)\s*=\s*)[0-9]",
        why: "협역 워치독·Native 하한의 손 사본(10240) — 노드 하한은 manifest host_safety.mem_floor_mib 하나다(D12)",
    },
    Shape {
        id: "H-D7-native-guidellm-pin-gate",
        path_re: r"^\.claude/(skills/[^/]+/rust/.*\.rs|rust/[^/]+/src/.*\.rs)$",
        pattern: r"include_str!\s*\([^)]*native_guidellm_pin\.json",
        why: "native GuideLLM 버전 컴파일 게이트 — 버전은 벤치 진입 직전 조회·기록한다(D7)",
    },
    Shape {
        id: "H-D7-bench-pin-default-version",
        // the record only: the Rust readers legitimately strip the legacy key and assert its absence
        path_re: r"^\.claude/skills/adversarial-benchmark/bench_tool_pin\.json$",
        pattern: r#""default_version"\s*:"#,
        why: "벤치 도구 기본 버전 — 마지막 스테이징분이 조용히 이기던 키. 버전은 선언하거나 진입 직전 최신 해소(D7)",
    },
    Shape {
        id: "H-D10-build-method-default-for",
        path_re: r"^\.claude/(rust/[^/]+/src/.*\.rs|skills/[^/]+/rust/src/.*\.rs)$",
        pattern: r"\bdefault_for\s*\(",
        why: "build_method 부재 → docker 가정 — 필드 부재는 Uninitialized 로 fail-closed(D10)",
    },
    Shape {
        id: "H-D12-eta-band-default",
        path_re: r"^\.claude/skills/terraforming_node/rust(-main)?/src/.*\.rs$",
        pattern: r#"\(\s*"abs_band_mib"\s*,\s*D::[IF]\(|default_(int|float)\(\s*"abs_band_mib"|DEFAULTS\.abs_band_mib"#,
        why: "ETA 이중규칙 절대밴드의 기본값(10240) — 밴드는 노드 manifest host_safety.mem_floor_mib 이고 설치기가 --set abs_band_mib 로 넘긴다(D12)",
    },
    Shape {
        id: "H-D12-eta-watchdog-band-fallback",
        path_re: r"^\.claude/skills/terraforming_node/rust/src/hostsafety/.*\.rs$",
        pattern: r"\babs_band_mib:\s*(Some\(\s*)?[0-9]",
        why: "ETA 워치독의 내장 절대밴드 — 파라미터 파일에 밴드가 없으면 이중규칙 OFF(더 죽이는 쪽)이지 숫자가 아니다(D12)",
    },
    Shape {
        id: "H-D12-agent-guard-band-literal",
        path_re: r"^\.claude/skills/terraforming_node/rust/src/agent_guard\.rs$",
        pattern: r#"get\(derived,\s*"abs_band_mib"\)\?\s*,\s*$"#,
        why: "에이전트 가드가 envelope 밴드를 리터럴 기본값(10240) 피커에 넘기던 자리 — 밴드는 envelope 또는 --manifest 이고 둘 다 없으면 거부(D12)",
    },
    Shape {
        id: "H-D12-recipe-floor-default",
        path_re: r"^\.claude/(skills/vllm-recipe-explorer/rust/runtime/src|rust/policy-predicates/src)/.*\.rs$",
        pattern: r"\bDEFAULT_FLOOR_MIB\b",
        why: "preload RAM 게이트의 기본 하한(10240) — 하한은 manifest host_safety.mem_floor_mib 이고 호출자가 명시한다(D12)",
    },
    Shape {
        id: "H-D12-nas-root-default",
        path_re: r"^\.claude/skills/vllm-recipe-explorer/rust/runtime/src/.*\.rs$",
        pattern: r#"\bDEFAULT_NAS_HOST_ROOT\b|"/mnt/models""#,
        why: "/app/models 매핑 호스트 루트 기본값 — 루트는 manifest nas_model_path 이고 --nas-root 로 명시한다(D12)",
    },
    Shape {
        id: "H-D12-smoke-floor-literal",
        path_re: r"^\.claude/skills/upstream-version-watch/rust/runtime/src/smoke_model\.rs$",
        pattern: r"\bfloor\s*=\s*integer\(\s*[0-9]+\s*\)",
        why: "스모크 RAM 게이트의 손 하한(10240) — manifest host_safety.mem_floor_mib 를 읽는다(D12)",
    },
    // ── plan_26120822_41_18 (sub harness permissions · 4 pairs): write roots have one declaration
    //    (`sub_node/write_roots.tsv`, not offered: `.tsv`), Codex models one table (provider adapter), and the
    //    sub Codex config is guarded by content, not by profile presence.
    Shape {
        id: "P-R1-codex-sub-roots-hand-list",
        path_re: r"^\.claude/skills/terraforming_node/rust-main/src/c22_permissions\.rs$",
        pattern: r#"\bSUB_ROOTS\b|"output/(single|multi)/(configs|envs|build_patches)"#,
        why: "Codex 서브 쓰기 루트 손 목록 — 루트는 sub_node/write_roots.tsv 한 곳에 선언한다(R1)",
    },
    Shape {
        id: "P-R1-claude-sub-edit-hand-rows",
        path_re: r"^\.claude/skills/terraforming_node/sub_node/settings\.local\.template\.json$",
        pattern: r"Edit\(/\{\{ WORKSPACE_PATH \}\}/(configs|envs|campaigns|hints/\.drafts|docs/(plan|devlog|testlog|simlog|benchmark)|output/\*\*/(configs|envs|build_patches))",
        why: "Claude 서브 쓰기 루트 손 행 — @SUB_WRITE_ROOTS@ 자리에 write_roots.tsv 가 렌더한다(R1)",
    },
    Shape {
        id: "P-R3-codex-profile-presence-stop",
        path_re: r"^\.claude/skills/upstream-version-watch/scripts/sync_to_sub\.sh$",
        pattern: r"\bdeliver_c22\b|C22_SUB_CONFIG_REPLACEMENT",
        why: "프로필 존재만으로 멈추고 2파일 별도 경로로만 배달하던 교착 — 설치본/렌더본 내용 대조 + HITL ②(R3·R4)",
    },
    Shape {
        id: "P-R5-c22-model-literal",
        path_re: r"^\.claude/skills/terraforming_node/rust-main/src/c22_permissions\.rs$",
        pattern: r#"\bconst MODEL\s*:\s*&str\s*=\s*"gpt-"#,
        why: "C22 Codex 모델 손 고정 — 모델은 provider 러너 표(declared_model)가 단일 소유한다(R5)",
    },
    Shape {
        id: "P-R5-codex-cli-version-literal",
        path_re: r"^\.claude/skills/terraforming_node/rust-main/src/provider_codex_cli/c22_remote\.rs$",
        pattern: r"==\s*'codex-cli\s",
        why: "Codex CLI 버전 손 고정 — 형식만 확인하고 관측 버전은 rollout cli_version 이 기록한다(R5)",
    },
    Shape {
        id: "P-R5-canary-model-mirror",
        path_re: r"^\.claude/skills/terraforming_node/rust-main/src/bootstrap_canary\.rs$",
        pattern: r#""codex_cli"\s*=>\s*&\[\("openai""#,
        why: "카나리의 provider 기본 모델 사본 — provider 어댑터의 BACKEND_DEFAULT_MODEL 을 읽는다(R5)",
    },
    // plan_26120905 X2: the sub delivery set is derived from the delivered crates' `RepoInput` declarations and includes.
    Shape {
        id: "X2-sub-delivery-hand-lists",
        path_re: r"^\.claude/skills/terraforming_node/rust-main/src/render_sub_env(/[a-z_]+)?\.rs$",
        pattern: r"\b(HINT_ENGINE_DEPENDENCIES|SUB_RUST_BUILD_INPUTS|SUB_B_CHECK_INPUTS|sub_b_evidence_deps|SUB_BENCH_FOUNDATION_RUNTIME|HINT_ENGINE_TOLERATED_ABSENT|NATIVE_RUNTIME_DELIVERY|native_runtime_delivery)\b",
        why: "서브 배달 손 목록 — 배달 집합은 배달 크레이트의 RepoInput 선언·include 에서 파생한다(X2)",
    },
    // ── plan_26120914 F3: the main-issued sub manifest is retired in every topology; the sub assembles its own
    //    (`scan_node --assemble-sub-manifest` → `render_sub_env --verify-sub-assembly` → `--confirm-sub-manifest`).
    Shape {
        id: "F3-scan-node-emit-sub-manifest",
        path_re: r"^\.claude/skills/adversarial-benchmark/rust/src/(scan_node_[a-z_]+|help_layouts_scan_node)\.rs$",
        pattern: r#""--emit-sub-manifest"|\[--emit-sub-manifest PATH\]|\bemit_sub_manifest\b|\bEMIT_SUB_MANIFEST\b"#,
        why: "메인 대리 발급 서브 manifest 옵션 — 서브가 --assemble-sub-manifest 로 자기 manifest 를 조립한다(F3)",
    },
    Shape {
        id: "F3-main-issued-sub-manifest-builder",
        path_re: r"^\.claude/rust/role-contract/src/.*\.rs$",
        pattern: r"\bbuild_sub_manifest(_as)?\b",
        why: "발급자 main 의 서브 manifest 조립 함수 — 조립은 sub_assembly::assemble_sub_manifest(발급자 sub) 하나다(F3)",
    },
    Shape {
        id: "F3-render-sub-manifest-input",
        path_re: r"^\.claude/skills/terraforming_node/rust-main/src/render_sub_env(/[a-z_]+)?\.rs$",
        pattern: r#""--sub-manifest"|\bsub_manifest_path\b|sub_manifest\.yaml"#,
        why: "렌더가 서브 manifest 를 받아 배달하던 입력 — 렌더는 메인 값 파일만 싣고 서브 manifest 는 배달하지 않는다(F3)",
    },
    Shape {
        id: "F3-sync-sub-manifest-render-input",
        path_re: r"^\.claude/skills/upstream-version-watch/scripts/sync_to_sub\.sh$",
        pattern: r"sub_manifest\.yaml",
        why: "트랜잭션 소스의 서브 manifest 렌더 입력 — 서브 manifest 는 서브가 자기 노드에서 조립한다(F3)",
    },
    Shape {
        id: "F3-library-access-sub-manifest",
        path_re: r"^\.claude/skills/terraforming_node/rust-main/src/library_access\.rs$",
        pattern: r"sub_manifest_updated|sub_manifest\.yaml",
        why: "메인이 서브 발급본의 library 블록을 고쳐 쓰던 분기 — 서브 블록은 서브 조립이 access_points 에서 파생한다(F3)",
    },
];

struct Rx {
    shapes: Vec<(Regex, Regex)>,
    hard: Vec<(Regex, &'static str)>,
    hard_ascii: Vec<regex_automata::meta::Regex>,
    sh_default: Regex,
    exempt: Regex,
    surf_ref: Regex,
    surf_join: Regex,
    surf_token: Regex,
    quoted: Regex,
}

fn rx() -> &'static Rx {
    static R: OnceLock<Rx> = OnceLock::new();
    R.get_or_init(|| Rx {
        shapes: REMOVED_SHAPES.iter().map(|s| (pytext::re_match(s.path_re), pytext::re(s.pattern))).collect(),
        hard: vec![
            (pytext::re(r"(?<![\w.])\d+\.\d+\.\d+(?![\w.])"), "version"),
            (pytext::re(r"(?i)(easy-vllm:|nvcr\.io|ghcr\.io|docker\.io|guidellm)"), "image"),
            (pytext::re(r"(?i)\b(GB10|sm_?121a?|aarch64|dgx-spark|x86_64|cu13\d|cu12\d)\b"), "hw"),
            (pytext::re(r"(?i)\b(sonnet|opus|haiku|claude-[a-z0-9.-]+)\b"), "model"),
            (pytext::re(r"(?i)(\bmock\b|dry.?run|\bfake\b|\bstub\b|TEST_OVERRIDE|_OVERRIDE\b|DELEGATED=1)"), "mock"),
            (pytext::re(r"(?i)(hashlib|sha256|sha1\b|md5|\bdigest\b|blake2)"), "hash"),
            (pytext::re(r"(?i)(max_turns|MIN_TURNS|turn_budget|timeout_seconds|grade)"), "turn"),
        ],
        // the same patterns for pure-ASCII lines: there Unicode and ASCII word boundaries/digits coincide, and the
        // ASCII form runs on the DFA instead of the Unicode-boundary fallback engine
        hard_ascii: [
            r"[0-9]+\.[0-9]+\.[0-9]+", // unused: the version pattern is version_search()
            r"(?i)(easy-vllm:|nvcr\.io|ghcr\.io|docker\.io|guidellm)",
            r"(?i)\b(GB10|sm_?121a?|aarch64|dgx-spark|x86_64|cu13\d|cu12\d)\b",
            r"(?i)\b(sonnet|opus|haiku|claude-[a-z0-9.-]+)\b",
            r"(?i)(\bmock\b|dry.?run|\bfake\b|\bstub\b|TEST_OVERRIDE|_OVERRIDE\b|DELEGATED=1)",
            r"(?i)(hashlib|sha256|sha1\b|md5|\bdigest\b|blake2)",
            r"(?i)(max_turns|MIN_TURNS|turn_budget|timeout_seconds|grade)",
        ]
        .iter()
        .map(|p| regex_automata::meta::Regex::new(&p.replace(r"\b", r"(?-u:\b)").replace(r"\d", "[0-9]")).expect("ascii pattern"))
        .collect(),
        sh_default: pytext::re(r":-\s*([0-9]+)\}"),
        exempt: pytext::re(r"antipattern-ok:\s*([A-Za-z0-9-]+)\s*[—:-]\s*(\S.*)"),
        surf_ref: pytext::re(r"terraforming_node/scripts/([\w./\-]+)"),
        surf_join: pytext::re(r#"["']terraforming_node["']\s*[,/]\s*["']scripts["']((?:\s*[,/]\s*["'][\w.\-]+["'])+)"#),
        surf_token: pytext::re(r"`([^`]+)`"),
        quoted: pytext::re(r#"["']([\w.\-]+)["']"#),
    })
}

/// The trivial shell defaults the inventory does not list (the decimal digits of `${X:-N}`).
fn trivial(digits: &str) -> bool {
    const INTS: [u64; 14] = [0, 1, 2, 3, 4, 8, 10, 16, 32, 60, 64, 100, 1000, 1024];
    digits.parse::<u64>().is_ok_and(|v| INTS.contains(&v))
}

/// One field of a hit (an inventory row).
#[derive(Clone, Debug)]
pub enum HitValue {
    Json(Value),
    /// JSON text of an integer `Value` cannot hold (beyond u64): written as it is.
    Raw(String),
}

pub type Hit = Vec<(&'static str, HitValue)>;

fn s(v: &str) -> HitValue {
    HitValue::Json(Value::String(v.to_string()))
}

fn n(v: i64) -> HitValue {
    HitValue::Json(Value::from(v))
}

fn get<'a>(hit: &'a Hit, key: &str) -> Option<&'a HitValue> {
    hit.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
}

fn get_str(hit: &Hit, key: &str) -> String {
    match get(hit, key) {
        Some(HitValue::Json(Value::String(t))) => t.clone(),
        _ => String::new(),
    }
}

/// The decimal digits of a shell default as a row value: a number when it fits u64, else its digits as written
/// (leading zeros dropped).
fn int_value(digits: &str) -> HitValue {
    match digits.parse::<u64>() {
        Ok(u) => HitValue::Json(Value::from(u)),
        Err(_) => {
            let t = digits.trim_start_matches('0');
            HitValue::Raw(if t.is_empty() { "0" } else { t }.to_string())
        }
    }
}

pub fn harness_files(root: &str) -> Result<Vec<String>, String> {
    let out = gitx::git(root, &["ls-files", "--", ".claude", "CLAUDE.md"]);
    if out.code != 0 {
        return Err(format!(
            "[antipattern_scan] FAIL: git ls-files 실패 — {}",
            take_chars(py_strip(&out.err_text()), 200)
        ));
    }
    Ok(py_splitlines(&out.text())
        .into_iter()
        .filter(|p| {
            p.ends_with(".py")
                || p.ends_with(".sh")
                || p.ends_with(".rs")
                || p.ends_with("/pre-commit")
        })
        .map(String::from)
        .collect())
}

fn basename(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

pub fn disposition(hit: &Hit) -> &'static str {
    let path = get_str(hit, "file");
    let src = get_str(hit, "src").to_lowercase();
    if path.contains("/fixtures/") || basename(&path).to_lowercase().contains("test") {
        return "fixture";
    }
    if [
        "self_test",
        "_self_test",
        "selftest",
        "self-test",
        "fixture",
        "픽스처",
    ]
    .iter()
    .any(|t| src.contains(t))
    {
        return "fixture";
    }
    const LOUD: [&str; 14] = [
        "print", "log", "warn", "error", "fail", "die", "exit", "diag", "raise", "abort", "stderr",
        "write", "emit", "report",
    ];
    if LOUD.iter().any(|n| src.contains(n)) {
        return "diagnostic";
    }
    "review"
}

/// `VERSION_RE.search(line)` for `(?<![\w.])\d+\.\d+\.\d+(?![\w.])` without a backtracking engine: a match can only
/// start at the first digit of a digit run (the char before a digit inside a run is `\w`) and every `\d+` must be
/// maximal (a shorter run is followed by a digit, which is neither `.` nor allowed by the lookahead).
pub fn version_search(line: &str) -> bool {
    // `\d` is read as an ASCII digit and `\w` as an alphanumeric or `_` (std); the original's Unicode Nd/word tables are not copied.
    fn is_decimal_digit(v: u32) -> bool {
        char::from_u32(v).is_some_and(|c| c.is_ascii_digit())
    }
    fn is_python_word(v: u32) -> bool {
        char::from_u32(v).is_some_and(|c| c.is_alphanumeric() || c == '_')
    }
    let c: Vec<u32> = line.chars().map(|x| x as u32).collect();
    let dot = '.' as u32;
    let word_or_dot = |v: u32| v == dot || is_python_word(v);
    let mut i = 0;
    while i < c.len() {
        if is_decimal_digit(c[i]) && (i == 0 || !word_or_dot(c[i - 1])) {
            let mut j = i;
            let mut ok = true;
            for part in 0..3 {
                let st = j;
                while j < c.len() && is_decimal_digit(c[j]) {
                    j += 1;
                }
                if j == st {
                    ok = false;
                    break;
                }
                if part < 2 {
                    if j < c.len() && c[j] == dot {
                        j += 1;
                    } else {
                        ok = false;
                        break;
                    }
                }
            }
            if ok && (j >= c.len() || !word_or_dot(c[j])) {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// `rx.search(line)` for one of the seven HARDCODE_STR patterns.
fn hard_search(r: &Regex, sub: &str, line: &str) -> bool {
    if sub == "version" {
        return version_search(line);
    }
    if line.is_ascii() {
        let k = rx().hard.iter().position(|(_, s)| *s == sub).unwrap();
        return rx().hard_ascii[k].is_match(line.as_bytes());
    }
    pytext::search(r, line)
}

pub fn scan_sh(rel: &str, text: &str) -> Vec<Hit> {
    let mut hits = Vec::new();
    for (i, line) in py_splitlines(text).iter().enumerate() {
        for (r, sub) in &rx().hard {
            if hard_search(r, sub, line) {
                hits.push(vec![
                    ("file", s(rel)),
                    ("line", n(i as i64 + 1)),
                    ("cat", s("HARDCODE_STR")),
                    ("sub", s(sub)),
                    ("src", s(&take_chars(py_strip(line), 200))),
                ]);
            }
        }
        if let Ok(Some(m)) = rx().sh_default.captures(line) {
            let digits = m.get(1).unwrap().as_str();
            if !trivial(digits) {
                hits.push(vec![
                    ("file", s(rel)),
                    ("line", n(i as i64 + 1)),
                    ("cat", s("DEFAULT_FALLBACK")),
                    ("sub", s("shell-default")),
                    ("value", int_value(digits)),
                    ("src", s(&take_chars(py_strip(line), 200))),
                ]);
            }
        }
    }
    hits
}

fn read_replace(path: &Path) -> Option<String> {
    std::fs::read(path)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

pub fn inventory(root: &str, files: Option<Vec<String>>) -> Result<Vec<Hit>, String> {
    let files = match files {
        Some(f) if !f.is_empty() => f,
        _ => harness_files(root)?,
    };
    let mut hits = Vec::new();
    for rel in &files {
        let full = Path::new(root).join(rel);
        if !full.is_file() {
            continue;
        }
        // A `.py` (none is tracked; py_boundary_guard admits none) has no inventory scan.
        if rel.ends_with(".py") {
            continue;
        }
        let Some(text) = read_replace(&full) else {
            continue;
        };
        hits.extend(scan_sh(rel, &text));
    }
    for h in hits.iter_mut() {
        let d = disposition(h);
        h.push(("disposition", s(d)));
    }
    Ok(hits)
}

pub fn staged_files(root: &str) -> Vec<String> {
    let out = gitx::git(
        root,
        &["diff", "--cached", "--name-only", "--diff-filter=ACMR"],
    );
    if out.code != 0 {
        return Vec::new();
    }
    py_splitlines(&out.text())
        .into_iter()
        .filter(|p| tripwire_target(p))
        .map(String::from)
        .collect()
}

/// Code lines without comments and docstrings (the original's line heuristic).
pub fn code_lines(text: &str, is_py: bool) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut in_doc: Option<&str> = None;
    for (i, line) in py_splitlines(text).iter().enumerate() {
        let stripped = py_strip(line);
        if is_py {
            if let Some(q) = in_doc {
                if line.contains(q) {
                    in_doc = None;
                }
                continue;
            }
            if !stripped.starts_with('#') {
                let mut opened = None;
                for q in ["\"\"\"", "'''"] {
                    let cnt = line.matches(q).count();
                    if cnt > 0 && cnt % 2 == 1 {
                        opened = Some(q);
                        break;
                    }
                }
                if opened.is_some() {
                    in_doc = opened;
                    continue;
                }
            }
        }
        // a `#` line (shell, YAML, Dockerfile, Python) or a `//` line (Rust) is a comment: the removal is told there
        if stripped.starts_with('#') || stripped.starts_with("//") {
            continue;
        }
        out.push((i + 1, line.to_string()));
    }
    out
}

pub struct Violation {
    pub shape: &'static str,
    pub file: String,
    pub line: usize,
    pub why: &'static str,
    pub src: String,
}

/// A path the removal tripwire reads: harness code (`.py` `.sh` `.rs` `pre-commit`) and, since plan_26120817 stage 5, the
/// render sources and records the removed shapes lived in (`*.template`, `*.template.yaml`, `Dockerfile*`, `*.json`).
/// Each shape's own path scope still decides whether a file is looked at; this only widens what is offered.
pub fn tripwire_target(p: &str) -> bool {
    let base = basename(p);
    p.ends_with(".py")
        || p.ends_with(".sh")
        || p.ends_with(".rs")
        || p.ends_with("/pre-commit")
        || p.ends_with(".json")
        || base.ends_with(".template")
        || base.ends_with(".template.yaml")
        || base.starts_with("Dockerfile")
}

/// The tracked files the removal tripwire reads: `.claude/**`, `CLAUDE.md` and the root render templates, filtered by
/// [`tripwire_target`] (the rendered `output/` trees are products, not sources, and are not offered).
pub fn tripwire_files(root: &str) -> Result<Vec<String>, String> {
    let out = gitx::git(
        root,
        &[
            "ls-files",
            "--",
            ".claude",
            "CLAUDE.md",
            ":(glob)*.template",
            ":(glob)*.template.yaml",
        ],
    );
    if out.code != 0 {
        return Err(format!(
            "[antipattern_scan] FAIL: git ls-files 실패 — {}",
            take_chars(py_strip(&out.err_text()), 200)
        ));
    }
    Ok(py_splitlines(&out.text())
        .into_iter()
        .filter(|p| tripwire_target(p))
        .map(String::from)
        .collect())
}

pub fn tripwire(root: &str, files: Option<Vec<String>>) -> Vec<Violation> {
    let files = match files {
        Some(f) => f,
        None => staged_files(root),
    };
    let mut v = Vec::new();
    for rel in &files {
        let norm = pytext::normpath(rel);
        if norm == SELF_REL || norm == SELF_RS {
            continue;
        }
        // only a file some shape scopes is read (the offered set includes large JSON records)
        let scoped: Vec<usize> = (0..REMOVED_SHAPES.len())
            .filter(|k| pytext::search(&rx().shapes[*k].0, rel))
            .collect();
        if scoped.is_empty() {
            continue;
        }
        let full = Path::new(root).join(rel);
        if !full.is_file() {
            continue;
        }
        let Some(text) = read_replace(&full) else {
            continue;
        };
        for k in scoped {
            let shape = &REMOVED_SHAPES[k];
            let pat = &rx().shapes[k].1;
            for (i, line) in code_lines(&text, rel.ends_with(".py")) {
                if !pytext::search(pat, &line) {
                    continue;
                }
                if let Ok(Some(ex)) = rx().exempt.captures(&line) {
                    if ex.get(1).map(|m| m.as_str()) == Some(shape.id) {
                        continue;
                    }
                }
                v.push(Violation {
                    shape: shape.id,
                    file: rel.clone(),
                    line: i,
                    why: shape.why,
                    src: take_chars(py_strip(&line), 160),
                });
            }
        }
    }
    v
}

pub const SURFACE_SKILL: &str = ".claude/skills/terraforming_node/";
pub const SURFACE_HEADING: &str = "## 4. 공개 표면";

pub fn surface_entries(skill_text: &str) -> Option<Vec<String>> {
    if !skill_text.contains(SURFACE_HEADING) {
        return None;
    }
    let after = skill_text
        .split_once(SURFACE_HEADING)
        .map(|x| x.1)
        .unwrap_or("");
    let sect = after.split("\n## ").next().unwrap_or("");
    let mut out: Vec<String> = Vec::new();
    for row in py_splitlines(sect) {
        if !row.starts_with("| ") {
            continue;
        }
        let cell = row.split('|').nth(1).unwrap_or("");
        for tok in pytext::findall(&rx().surf_token, cell) {
            let key = format!("{SURFACE_SKILL}scripts/");
            // `tok.split(KEY, 1)[-1]`: the part after the first occurrence
            let mut tok = match tok.find(&key) {
                Some(p) => tok[p + key.len()..].to_string(),
                None => tok,
            };
            if let Some(rest) = tok.strip_prefix("scripts/") {
                tok = rest.to_string();
            }
            if !tok.is_empty()
                && (tok.contains('/') || tok.ends_with(".py") || tok.ends_with(".sh"))
                && !tok.contains(' ')
                && !out.contains(&tok)
            {
                out.push(tok);
            }
        }
    }
    Some(out)
}

pub fn surface_covered(r: &str, entries: &[String]) -> bool {
    for e in entries {
        if e.ends_with('/') {
            if r == e.trim_end_matches('/') || r.starts_with(e.as_str()) {
                return true;
            }
        } else if r == e || e.starts_with(r) {
            return true;
        }
    }
    false
}

pub fn public_surface_violations(root: &str) -> Vec<String> {
    let skill = Path::new(root).join(SURFACE_SKILL).join("SKILL.md");
    let entries = match std::fs::read(&skill) {
        Ok(b) => match String::from_utf8(b) {
            Ok(t) => surface_entries(&t),
            // UnicodeDecodeError is not an OSError: the original crashes
            Err(_) => panic!("UnicodeDecodeError reading {}", skill.display()),
        },
        Err(_) => {
            return vec![format!(
                "{SURFACE_SKILL}SKILL.md 부재 — 공개 표면 표를 읽을 수 없다"
            )]
        }
    };
    let entries = match entries {
        Some(e) if !e.is_empty() => e,
        _ => return vec![format!("SKILL.md 에 '{SURFACE_HEADING}' 표가 없다(또는 비었다) — 외부 호출의 등재처가 사라졌다")],
    };
    let out = gitx::git(root, &["ls-files", "-z"]);
    let mut bad: BTreeMap<String, String> = BTreeMap::new();
    for rel in gitx::split_z(&out.stdout) {
        if rel.starts_with(SURFACE_SKILL) || rel.starts_with("docs/") || rel.starts_with("seed/") {
            continue;
        }
        if rel == ".claude/policies/branch_layer_ledger.json" {
            continue;
        }
        let Ok(bytes) = std::fs::read(Path::new(root).join(&rel)) else {
            continue;
        };
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        if !text.contains("terraforming_node") {
            continue;
        }
        for line in py_splitlines(&text) {
            if !line.contains("terraforming_node") {
                continue;
            }
            let mut refs: Vec<String> = pytext::findall(&rx().surf_ref, line)
                .into_iter()
                .map(|r| r.trim_end_matches(|c| ".,/:)`'\"".contains(c)).to_string())
                .collect();
            for g in pytext::findall(&rx().surf_join, line) {
                refs.push(pytext::findall(&rx().quoted, &g).join("/"));
            }
            for r in refs {
                if !r.is_empty() && !surface_covered(&r, &entries) {
                    bad.entry(r).or_insert_with(|| rel.clone());
                }
            }
        }
    }
    bad.into_iter()
        .map(|(r, f)| format!("공개 표면 밖 외부 호출: scripts/{r} (첫 호출자 {f}) — SKILL.md §4 표에 등재하거나 호출을 없앤다"))
        .collect()
}

/// One inventory row: `{"k": v, ...}` with Python's default `", "` / `": "` separators and non-ASCII text as UTF-8. A
/// `Raw` field is written as its text.
pub fn dumps_hit(h: &Hit) -> String {
    let fields: Vec<String> = h
        .iter()
        .map(|(k, v)| {
            let text = match v {
                HitValue::Json(x) => json::python_default(x),
                HitValue::Raw(t) => t.clone(),
            };
            format!(
                "{}: {text}",
                json::python_default(&Value::String(k.to_string()))
            )
        })
        .collect();
    format!("{{{}}}", fields.join(", "))
}

pub use crate::tempdir::TempDir;

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    std::fs::write(p, text).expect("write fixture");
}

fn shapes(v: &[Violation]) -> Vec<&'static str> {
    v.iter().map(|x| x.shape).collect()
}

/// `--self-test` (T1..T15 of the original, same names and output).
pub fn self_test(repo: &str) -> i32 {
    let mut failures: Vec<&str> = Vec::new();
    let mut check = |name: &'static str, cond: bool, detail: String| {
        println!(
            "  [{}] {} {}",
            if cond { "PASS" } else { "FAIL" },
            name,
            detail
        );
        if !cond {
            failures.push(name);
        }
    };
    {
        let d = TempDir::new();
        let ds = d.s();
        let rel = ".claude/skills/terraforming_node/scripts/turn_budget.py";
        write(d.path(), rel, "GRADES = {'S': {'max_turns': 10}}\n");
        let v = tripwire(&ds, Some(vec![rel.into()]));
        check(
            "T1 등급표 부활을 잡는다",
            v.len() == 1 && v[0].shape == "G-A2-grade-table",
            String::new(),
        );
        write(
            d.path(),
            rel,
            "# GRADES 표는 2026-09-05 에 삭제됐다(G-A2)\n",
        );
        check(
            "T2 주석의 서술은 잡지 않는다(제거 사실을 적을 수 있어야 한다)",
            tripwire(&ds, Some(vec![rel.into()])).is_empty(),
            String::new(),
        );
        let rel2 = ".claude/skills/terraforming_node/rust-main/src/provider_claude_code.rs";
        write(
            d.path(),
            rel2,
            "if model != \"sonnet\" {\n    return Err(\"REQUESTED_MODEL_NOT_SONNET\");\n}\n",
        );
        check(
            "T3 모델 게이트 부활을 잡는다",
            shapes(&tripwire(&ds, Some(vec![rel2.into()]))) == ["G-A1-sonnet-gate"],
            String::new(),
        );
        let rel3 = ".claude/skills/upstream-version-watch/scripts/multinode_serve_smoke.sh";
        write(d.path(), rel3, "READY_MAX=\"${READY_MAX:-180}\"\n");
        check(
            "T4 READY_MAX 기본값 부활을 잡는다",
            shapes(&tripwire(&ds, Some(vec![rel3.into()]))) == ["G-B6-ready-max-default"],
            String::new(),
        );
        let rel4 = ".claude/policies/runtime/doc_naming.py";
        write(d.path(), rel4, "GRADES = {\"a\": 1}\n");
        check(
            "T5 무관 경로의 같은 문자열은 잡지 않는다",
            tripwire(&ds, Some(vec![rel4.into()])).is_empty(),
            String::new(),
        );
        let rust_rel = ".claude/skills/adversarial-benchmark/rust/src/bench_tool_pin.rs";
        write(d.path(), rust_rel, "pub const RC_DRIFT: i32 = 4;\n");
        check(
            "T13 Rust resolver drift gate revival is rejected",
            shapes(&tripwire(&ds, Some(vec![rust_rel.into()]))) == ["G-C3-bench-drift-gate"],
            String::new(),
        );
        let other_rs = ".claude/skills/adversarial-benchmark/rust/src/unrelated.rs";
        write(d.path(), other_rs, "pub const RC_DRIFT: i32 = 4;\n");
        check(
            "T14 unrelated Rust path is outside the resolver guard",
            tripwire(&ds, Some(vec![other_rs.into()])).is_empty(),
            String::new(),
        );
        let init = gitx::run("git", &["init", "-q", &ds], None, None);
        let add = gitx::git(&ds, &["add", "--", rust_rel, other_rs]);
        if init.code != 0 || add.code != 0 {
            eprintln!("subprocess.CalledProcessError: git init/add failed in self-test fixture");
            return 1;
        }
        let hf = harness_files(&ds).unwrap_or_default();
        check(
            "T15 Git discovery includes the staged Rust resolver",
            staged_files(&ds).iter().any(|x| x == rust_rel) && hf.iter().any(|x| x == rust_rel),
            String::new(),
        );
        let hits = inventory(&ds, Some(vec![rel3.into(), rel4.into()])).unwrap_or_default();
        check(
            "T6 인벤토리 모든 행에 disposition 이 있다",
            !hits.is_empty() && hits.iter().all(|h| !get_str(h, "disposition").is_empty()),
            String::new(),
        );
        check(
            "T7 처분 어휘가 닫혀 있다",
            hits.iter().all(|h| {
                ["fixture", "diagnostic", "local-const", "review"]
                    .contains(&get_str(h, "disposition").as_str())
            }),
            String::new(),
        );
        // plan_26120817 stage 5: every shape the plan removed comes back as a violation where it was removed, and its
        // legitimate homes (ledgers, rendered output, negative tests, history, comments) stay quiet.
        let planted: [(&str, &str, &str); 31] = [
            (".claude/skills/upstream-version-watch/rust/runtime/src/requirements_rules.rs", "pub const EXEMPT_VERSION: &str = \"0.32.0\";\n", "H-D3-exempt-version"),
            (".claude/skills/upstream-version-watch/rust/runtime/src/requirements_rules.rs", "pub const KNOWN_INCOMPAT: [(&str, &str); 1] = [(\"fastapi\", \"<0.137.0\")];\n", "H-D3-known-incompat"),
            (".claude/skills/upstream-version-watch/templates/docker-compose.multi.template.yaml", "      VLLM_VERSION: ${VLLM_VERSION:-0.18.0}\n", "H-D1-vllm-version-default"),
            (".claude/skills/vllm-recipe-explorer/rust/runtime/src/rank_recipes.rs", "            for gmu in [0.85, 0.90, 0.95] {\n", "H-D6-gmu-grid"),
            (".claude/skills/vllm-recipe-explorer/rust/runtime/src/rank_recipes.rs", "        let cap = cap.min(big(131072));\n", "H-D5-context-cap"),
            (".claude/skills/vllm-recipe-explorer/rust/runtime/src/rank_recipes.rs", "        [4096, 8192, 16384, 32768].into_iter().map(big).collect()\n", "H-D5-context-cap"),
            (".claude/skills/upstream-version-watch/rust/runtime/src/business.rs", "pub const SOURCE_BUILD_MIN: (i64, i64) = (2, 11);\n", "H-D4-source-build-min"),
            ("Dockerfile.template", "ARG RAY_VERSION=2.48.0\n", "H-D9-ray-pin"),
            (".claude/skills/upstream-version-watch/templates/Dockerfile.source-build.template", "ARG BUILD_JOBS=16\n", "H-D9-build-jobs-literal"),
            ("Dockerfile.source-build.template", "ARG TORCH_CUDA_ARCH=12.1a\n", "H-D9-torch-cuda-arch-literal"),
            (".claude/skills/terraforming_node/rust/src/hostsafety/mem_watchdog.rs", "        .unwrap_or(target::DEFAULT_THRESH_MIB)\n", "H-D6p-memwatch-default-thresh"),
            (".claude/skills/upstream-version-watch/scripts/multinode_serve_smoke.sh", "  bash \"$W\" \"$F\" \"${WATCHDOG_THRESH_MIB:-10240}\" 2\n", "H-D12-watchdog-thresh-literal"),
            (".claude/skills/adversarial-benchmark/rust/src/native_guidellm_install.rs", "pub(crate) const PIN: &str = include_str!(\"../../native_guidellm_pin.json\");\n", "H-D7-native-guidellm-pin-gate"),
            (".claude/skills/adversarial-benchmark/bench_tool_pin.json", "{\"tools\": {\"guidellm\": {\"default_version\": \"0.7.3\"}}}\n", "H-D7-bench-pin-default-version"),
            (".claude/rust/role-contract/src/build_method.rs", "        let default = default_for(docker_capable != Some(false));\n", "H-D10-build-method-default-for"),
            (".claude/skills/terraforming_node/rust/src/blackbox_eta.rs", "    (\"abs_band_mib\", D::I(10240)),\n", "H-D12-eta-band-default"),
            (".claude/skills/terraforming_node/rust/src/regen_envelope.rs", "                    int(eta::default_int(\"abs_band_mib\")),\n", "H-D12-eta-band-default"),
            (".claude/skills/terraforming_node/rust/src/hostsafety/eta_watchdog.rs", "            abs_band_mib: 10240,\n", "H-D12-eta-watchdog-band-fallback"),
            (".claude/skills/terraforming_node/rust/src/agent_guard.rs", "        get(derived, \"abs_band_mib\")?,\n", "H-D12-agent-guard-band-literal"),
            (".claude/skills/vllm-recipe-explorer/rust/runtime/src/memory.rs", "pub const DEFAULT_FLOOR_MIB: i64 = 10240;\n", "H-D12-recipe-floor-default"),
            (".claude/rust/policy-predicates/src/recipe_boundary.rs", "        mem::DEFAULT_FLOOR_MIB,\n", "H-D12-recipe-floor-default"),
            (".claude/skills/vllm-recipe-explorer/rust/runtime/src/model_config.rs", "pub const DEFAULT_NAS_HOST_ROOT: &str = \"/mnt/models\";\n", "H-D12-nas-root-default"),
            (".claude/skills/vllm-recipe-explorer/rust/runtime/src/model_cli.rs", "        .unwrap_or(\"/mnt/models\")\n", "H-D12-nas-root-default"),
            (".claude/skills/upstream-version-watch/rust/runtime/src/smoke_model.rs", "    let floor = integer(10240);\n", "H-D12-smoke-floor-literal"),
            (".claude/skills/terraforming_node/rust-main/src/c22_permissions.rs", "const SUB_ROOTS: &[&str] = &[\"configs\"];\n", "P-R1-codex-sub-roots-hand-list"),
            (".claude/skills/terraforming_node/sub_node/settings.local.template.json", "      \"MODE:a2a-agent Edit(/{{ WORKSPACE_PATH }}/hints/.drafts/**)\",\n", "P-R1-claude-sub-edit-hand-rows"),
            (".claude/skills/upstream-version-watch/scripts/sync_to_sub.sh", "    deliver_c22\n", "P-R3-codex-profile-presence-stop"),
            (".claude/skills/terraforming_node/rust-main/src/c22_permissions.rs", "pub const MODEL: &str = \"gpt-6.2-sol\";\n", "P-R5-c22-model-literal"),
            (".claude/skills/terraforming_node/rust-main/src/provider_codex_cli/c22_remote.rs", "[[ $(\"$codex\" --version) == 'codex-cli 0.172.0' ]] || block codex_version\n", "P-R5-codex-cli-version-literal"),
            (".claude/skills/terraforming_node/rust-main/src/bootstrap_canary.rs", "        \"codex_cli\" => &[(\"openai\", \"gpt-6.1-sol\")],\n", "P-R5-canary-model-mirror"),
            (".claude/skills/terraforming_node/rust-main/src/render_sub_env.rs", "pub const SUB_BENCH_FOUNDATION_RUNTIME: [&str; 1] = [\"x\"];\n", "X2-sub-delivery-hand-lists"),
        ];
        let mut planted_ok = true;
        for (rel, text, id) in planted {
            write(d.path(), rel, text);
            let got = shapes(&tripwire(&ds, Some(vec![rel.into()])));
            if got != [id] {
                println!("    planted {id} in {rel}: got {got:?}");
                planted_ok = false;
            }
        }
        check(
            "T16 plan_26120817·plan_26120822_41_18 제거 형태가 제거된 자리로 돌아오면 잡는다(30 사례 · 형태마다 정확히 그 id)",
            planted_ok,
            String::new(),
        );
        let legit: [(&str, &str); 18] = [
            (".claude/policies/source_build_ledger.json", "    \"requirement\": \"ray==2.48.0\",\n    \"evidence\": \"BUILD_JOBS=16 is the parallelism\"\n"),
            ("output/single/Dockerfile", "ARG RAY_VERSION=2.48.0\nARG BUILD_JOBS=16\nARG TORCH_CUDA_ARCH=12.1a\n"),
            (".claude/skills/upstream-version-watch/rust/runtime/checks/upstream_checks.rs", "request(13, \"norm_release\", \"[]\", \"{}\", r#\"{\"SOURCE_BUILD_MIN\": 1}\"#),\n"),
            (".claude/rust/policy-predicates/checks/recipe_checks.rs", "(\"C1\", \"target.rs\", \"pub const DEFAULT_THRESH_MIB: i64 = 10240;\"),\n"),
            (".claude/skills/adversarial-benchmark/rust/checks/data/resolve_bench_tool/width_cases.json", "{\"help\": \"--tool-version (기록의 default_version = 없음)\", \"x\": {\"default_version\": \"1\"}}\n"),
            (".claude/skills/vllm-recipe-explorer/rust/runtime/checks/data/api_cases.json", "{\"max_model_len_source\": \"derived(config max_position_embeddings=131072)\"}\n"),
            (".claude/skills/upstream-version-watch/templates/Dockerfile.source-build.template", "#      핀: ray==2.48.0 (옛 검증치 — 이제 원장이 소유) · ARG BUILD_JOBS=16 은 폐기\nARG BUILD_JOBS={{ BUILD_JOBS }}\nARG RAY_REQUIREMENT={{ RAY_REQUIREMENT }}\nARG TORCH_CUDA_ARCH={{ TORCH_CUDA_ARCH }}\n"),
            (".claude/skills/upstream-version-watch/templates/docker-compose.multi.template.yaml", "      VLLM_VERSION: ${VLLM_VERSION:-{{ VLLM_VERSION }}}\n      BUILD_JOBS: ${BUILD_JOBS:-{{ BUILD_JOBS }}}\n"),
            (".claude/skills/upstream-version-watch/rust/runtime/src/slave_forward/selftest.rs", "      VLLM_VERSION: ${VLLM_VERSION:-0.18.0}\n      BUILD_JOBS: ${BUILD_JOBS:-16}\n"),
            (".claude/skills/vllm-recipe-explorer/rust/runtime/src/memory.rs", "// KNOWN_INCOMPAT · EXEMPT_VERSION · SOURCE_BUILD_MIN 은 2026-12-08 원장으로 옮겼다\nlet cap = derived.min(context);\n"),
            (".claude/skills/terraforming_node/rust/checks/watchdog_contract.rs", "    p.abs_band_mib = Some(10240);\n"),
            (".claude/skills/terraforming_node/rust/src/hostsafety/eta_watchdog.rs", "            abs_band_mib: None,\n            \"\\\"abs_band_mib\\\":{}\",\n"),
            (".claude/skills/terraforming_node/rust/src/blackbox_eta.rs", "        p.set(ABS_BAND_KEY, int(fixture_band()));\n    if let Some(src) = a.text(A_BAND_SRC) {}\n"),
            (".claude/skills/terraforming_node/rust/src/agent_guard.rs", "    let (band, band_src) = match get(derived, \"abs_band_mib\")?.filter(|value| !value.is_null()) {\n"),
            (".claude/skills/vllm-recipe-explorer/rust/runtime/checks/model_cases.rs", "    assert!(!text.contains(\"DEFAULT_NAS_HOST_ROOT\"));\n"),
            (".claude/skills/vllm-recipe-explorer/rust/runtime/src/model_cli.rs", "    help: \"/app/models 매핑 호스트 NAS 루트 (manifest nas_model_path, 예 `/mnt/models`)\",\n"),
            (".claude/skills/vllm-recipe-explorer/rust/runtime/src/run_trial.rs", "pub const FIXTURE_FLOOR_MIB: i64 = 10240;\n"),
            (".claude/skills/upstream-version-watch/rust/runtime/src/smoke_model.rs", "    let floor = integer(floor_mib);\n"),
        ];
        let mut quiet = Vec::new();
        for (rel, text) in legit {
            write(d.path(), rel, text);
            let got = shapes(&tripwire(&ds, Some(vec![rel.into()])));
            if !got.is_empty() {
                quiet.push(format!("{rel}: {got:?}"));
            }
        }
        check(
            "T17 정당한 거처(원장·렌더 산출물·음성 시험·골든·주석·렌더 변수·fixture)는 잡지 않는다",
            quiet.is_empty(),
            pytext::py_repr_list(&quiet),
        );
        check(
            "T18 tripwire 는 렌더 원천·기록을 받고 산출물(output/)은 받지 않는다",
            tripwire_target("Dockerfile.template")
                && tripwire_target(".claude/skills/upstream-version-watch/templates/docker-compose.multi.template.yaml")
                && tripwire_target(".claude/skills/upstream-version-watch/assets/build_plane/Dockerfile.source-build-upstage")
                && tripwire_target(".claude/skills/adversarial-benchmark/bench_tool_pin.json")
                && tripwire(&ds, Some(vec!["output/single/Dockerfile".into()])).is_empty(),
            String::new(),
        );
    }
    check(
        "T7b 스캐너 자신은 대상에서 빠진다(형태의 정의 ≠ 형태의 사례)",
        tripwire(repo, Some(vec![SELF_REL.into(), SELF_RS.into()])).is_empty(),
        String::new(),
    );
    let live = match tripwire_files(repo) {
        Ok(f) => tripwire(repo, Some(f)),
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let live_shapes: Vec<String> = live.iter().take(5).map(|v| v.shape.to_string()).collect();
    check(
        "T8 저장소 현재 상태가 제거 tripwire 를 통과한다",
        live.is_empty(),
        format!("(위반 {})", pytext::py_repr_list(&live_shapes)),
    );
    let tbl = "x\n## 4. 공개 표면 — 전수\n\n| 진입점 | 소유 |\n|---|---|\n| `scripts/a.py` | §1 |\n| `scripts/sub/` | §2 |\n\n## 5. 금지\n";
    let ents = surface_entries(tbl).unwrap_or_default();
    let mut sorted = ents.clone();
    sorted.sort();
    // a Python set repr: element order is hash-seed dependent in the original; written sorted here
    let set_repr = format!(
        "{{{}}}",
        sorted
            .iter()
            .map(|x| pytext::py_repr_str(x))
            .collect::<Vec<_>>()
            .join(", ")
    );
    check(
        "T9 공개 표면 표를 읽는다(파일·디렉터리 항목)",
        sorted == ["a.py", "sub/"],
        set_repr,
    );
    check(
        "T10 표 안 호출은 통과 · 디렉터리 항목은 하위를 덮는다 · 정규식 리터럴 접두도 덮는다",
        surface_covered("a.py", &ents)
            && surface_covered("sub/x.sh", &ents)
            && surface_covered("a", &ents),
        String::new(),
    );
    check(
        "T11 표 밖 호출은 잡는다",
        !surface_covered("b.py", &ents),
        String::new(),
    );
    let live_surf = public_surface_violations(repo);
    let first3: Vec<String> = live_surf.iter().take(3).cloned().collect();
    check(
        "T12 저장소 현재 상태가 공개 표면 tripwire 를 통과한다",
        live_surf.is_empty(),
        pytext::py_repr_list(&first3),
    );
    if failures.is_empty() {
        println!("[antipattern_scan --self-test] OK — T1~T18 전부 통과");
        0
    } else {
        let f: Vec<String> = failures.iter().map(|s| s.to_string()).collect();
        println!(
            "[antipattern_scan --self-test] FAIL {}",
            pytext::py_repr_list(&f)
        );
        1
    }
}

/// The command line: one of `--self-test`, `--tripwire`, `--inventory OUT` (in that order of precedence), with
/// `--root` (default `.`) and `--files [FILES ...]` (absent = the staged or harness files; present without a value =
/// an empty list).
fn command() -> clap::Command {
    use clap::{Arg, ArgAction, Command};
    Command::new("antipattern_scan.sh")
        .about("하네스 안티패턴 인벤토리 + 제거 tripwire")
        .args_override_self(true)
        .arg(Arg::new("root").long("root").value_name("ROOT"))
        .arg(
            Arg::new("inventory")
                .long("inventory")
                .value_name("OUT.jsonl"),
        )
        .arg(
            Arg::new("tripwire")
                .long("tripwire")
                .action(ArgAction::SetTrue),
        )
        .arg(
            Arg::new("files")
                .long("files")
                .value_name("FILES")
                .num_args(0..),
        )
        .arg(
            Arg::new("self_test")
                .long("self-test")
                .action(ArgAction::SetTrue),
        )
}

/// The `--tripwire` branch of `main()`: (exit code, stderr text).
pub fn tripwire_run(root: &str, files: Option<Vec<String>>) -> (i32, String) {
    let mut err = String::new();
    let surf = public_surface_violations(root);
    for m in &surf {
        err.push_str(&format!("[antipattern_scan] SURFACE {m}\n"));
    }
    if !surf.is_empty() {
        return (RC_REVIVED, err);
    }
    // `--files` with no values is `[]` (scan nothing), absent is None (staged files)
    let v = tripwire(root, files);
    for x in &v {
        err.push_str(&format!(
            "[antipattern_scan] REVIVED {} — {}:{}\n    {}\n    사유: {}\n",
            x.shape, x.file, x.line, x.src, x.why
        ));
    }
    if !v.is_empty() {
        err.push_str(&format!(
            "[antipattern_scan] ③ 에서 제거한 형태가 {}건 되돌아왔다 — 우회하지 말고 고쳐라(D3).\n",
            v.len()
        ));
        return (RC_REVIVED, err);
    }
    (RC_OK, err)
}

/// `antipattern_scan.py --root <root> --tripwire` as tripwire ⑥ runs it.
pub fn tripwire_cli(root: &str) -> (i32, String) {
    tripwire_run(root, None)
}

/// `main()` of the original; returns the exit code.
pub fn main(argv: &[String], repo: &str) -> i32 {
    let mut cmd = command();
    let a = match crate::parse(cmd.clone(), argv) {
        Ok(a) => a,
        Err(code) => return code,
    };
    let root = a
        .get_one::<String>("root")
        .map_or(".", String::as_str)
        .to_string();
    let files: Option<Vec<String>> = a.get_many::<String>("files").map(|v| v.cloned().collect());
    if a.get_flag("self_test") {
        return self_test(repo);
    }
    if a.get_flag("tripwire") {
        let (rc, err) = tripwire_run(&root, files);
        eprint!("{err}");
        return rc;
    }
    if let Some(out_path) = a.get_one::<String>("inventory") {
        let hits = match inventory(&root, files) {
            Ok(h) => h,
            Err(e) => {
                eprintln!("{e}");
                return 1;
            }
        };
        let mut body = String::new();
        for h in &hits {
            body.push_str(&dumps_hit(h));
            body.push('\n');
        }
        if let Err(e) = std::fs::write(out_path, body) {
            eprintln!("OSError: {e}: '{out_path}'");
            return 1;
        }
        let mut c: BTreeMap<String, usize> = BTreeMap::new();
        let mut byfile: Vec<String> = Vec::new();
        for h in &hits {
            *c.entry(get_str(h, "disposition")).or_default() += 1;
            let f = get_str(h, "file");
            if !byfile.contains(&f) {
                byfile.push(f);
            }
        }
        println!("hits={} files={} → {}", hits.len(), byfile.len(), out_path);
        for (k, n) in &c {
            println!("  {n:>6}  {k}");
        }
        return RC_OK;
    }
    print!("{}", cmd.render_help());
    RC_ARGS
}
