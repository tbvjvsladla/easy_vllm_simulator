#!/bin/bash
# 브랜치 동기화 — 공유 빌딩블럭을 정본(main) → multi-node 로 복사.
#
# 빌딩블럭(헌법·rules·스킬·docs 스켈레톤·생성 스크립트·매니페스트 템플릿)은 git-tracked 라서
# 브랜치 전환에 persist 되지 않는다(working-dir 가 브랜치 콘텐츠로 바뀜). 두 브랜치(main·multi-node)는
# 이 공유 콘텐츠가 항상 동일해야 하므로, 정본 = main 에서 multi-node 로 명시적으로 복사한다.
# 구현 스켈레톤 중 토폴로지 분기분(멀티 compose/serve)·사용자 실값(config.yaml·*.local.json·manifest.yaml)·
# seed·작업 문서는 동기화하지 않는다(allowlist only).
#
# 방식(SAFE): git 워크트리 인지 복사. 대상 브랜치 체크아웃 상태에서 `git checkout <출발> -- <경로>` 로
#   정본 콘텐츠를 working-dir 에 가져온다. 커밋은 사람이 한다(자동 커밋 안 함 — HITL).
#
# HITL 안전장치: 기본은 DRY-RUN(미리보기만). 실제 복사는 명시적으로 --apply 를 줘야 한다.
#
# side-effect 인가 게이트 (Phase 3, plan_26072506 vertical slice 2B): 이 스크립트가 무엇이든 손대기
# 전에(소스 브랜치 검증·경로 열거·git diff·특히 git checkout 이전) constitution completion gate `authorize`
# 를 동기 호출해 --mode experimental(계획+HITL 승인 스코프 manifest) 또는 --mode promotion
# (evidence-complete+PASS 벤치 재실행 검증)을 통과해야 한다. 거부/무효 manifest 는 게이트가 낸 안정
# JSON(또는 그 자체를 못 얻었을 때의 결정론 wrapper)을 그대로 출력하고 비0 종료 — 이 시점까지 git 명령을
# 전혀 실행하지 않았으므로 거부 시 side effect 는 0 이다.
#
# 사용:
#   bash .claude/skills/upstream-version-watch/scripts/sync_branches.sh --mode <experimental|promotion> --manifest <path>
#   bash .claude/skills/upstream-version-watch/scripts/sync_branches.sh --mode <experimental|promotion> --manifest <path> --apply
#   bash .claude/skills/upstream-version-watch/scripts/sync_branches.sh --help
# 환경변수 override: SRC_BRANCH(기본 main) · DST_BRANCH(기본 multi-node).
#
# 트리거 = 수동(사람이 "브랜치 동기화" 지시 / 모든 작업 종료 후 질의). 자동 훅 없음.
set -euo pipefail

# ── 출발/대상 브랜치 (2026-09-12 재정의 · plan_26091210 §3.5) ─────────────────────
#   종전: `SRC_BRANCH` 기본값이 `main` 이었고 **그 브랜치는 실재하지 않았다**. 스크립트는 자기를
#   "정본 main → multi-node 단방향 미러" 라고 선언했지만 실무는 환경변수로 방향을 바꿔 양방향
#   99회를 돌았다 — 선언과 실행이 갈라진 채로.
#
#   지금: **출발 브랜치는 `--from` 으로 명시해야 한다**(기본값 없음). 그 브랜치가 *그 순간의*
#   공통층 정본이고(양방향 허용) 대상은 **현재 체크아웃**이다. `DST_BRANCH` 를 환경변수로 명시하면
#   아래 대상 가드가 그 값으로 검사하고, 생략하면 체크아웃에서 파생한다.
#
#   hint 브랜치 거부 가드는 **인자 파싱 뒤**로 옮겼다 — 여기서는 SRC 가 아직 비어 있어 판정할
#   값이 없다(가드는 확정된 값을 봐야 가드다).
SRC_BRANCH=""
DST_BRANCH="${DST_BRANCH:-}"

# ── 공유 allowlist (정본 main → multi-node 복사 대상만) ──
#   주의: 토폴로지 분기 구현체·사용자 실값은 여기 넣지 않는다(브랜치별 독립).
ALLOWLIST=(
    CLAUDE.md
    AGENTS.md
    .agents/skills
    .codex
    .claude/rules
    .claude/skills
    .claude/rust
    .claude/schemas
    .claude/policies
    # 추적 git 훅(2026-09-03 추가). `core.hooksPath` 설정은 `.git/config` 라 브랜치마다 갈리지
    #   않지만 **훅 파일 자체는 추적물**이라 갈린다 — 한쪽 브랜치에서만 tripwire 가 도는 상태가
    #   된다. ★ MIRROR_DIRS 에도 함께 넣는다(한쪽만 넣어 침묵 누락된 선례 3건: families.json ·
    #   HINT_ISSUANCE_CONTRACT.md · assets).
    .claude/hooks
    # A2A 위임 호출자 평면(2026-11-02 · plan_26110216). 헌장 공통층 불변식의 설치물이라 양 브랜치가 같아야
    #   한다 — 빠지면 한 브랜치에서만 에이전트가 위임을 직접 실행한다. 단일 파일이므로 MIRROR_DIRS 대상 아님.
    .claude/settings.json
    .gitignore
    manifest.template.yaml
    .gitattributes
    # ── 배포 문서·hint 카탈로그 (2026-08-14 추가) ────────────────────────────────
    # hint 태그는 **git 태그**라 브랜치와 무관하게 저장소 전체에 존재하는데, 그 인덱스
    # (hints/index.json)와 그것으로 자동 재생성되는 카탈로그(HINTS.md)는 **추적 파일**이라
    # 브랜치별로 갈린다. allowlist 에 없어서 single-node 에서 발행한 태그가 multi-node 로
    # 전파되지 않았고, 2026-08-14 실측에서 **실태그 40건 : multi-node 인덱스 35건**으로 벌어져
    # 있었다 — 배포받은 사람이 어느 브랜치를 체크아웃했느냐에 따라 카탈로그가 달라지는 상태.
    #
    # ⚠ **`HINTS.md` 는 2026-09-12 에 이 목록에서 빠졌다**(plan_26091210 §3.5 · Q11). 갈라짐을
    #   고치는 수단이 **복사에서 재파생으로** 바뀌었기 때문이다(아래 §hint 카탈로그 제외). 목표
    #   (브랜치 간 동일)는 그대로이고 방법만 바뀌었다. 여기 남겨 두면 같은 경로가 positive 와
    #   `:(exclude)` 에 **동시에** 놓여 git pathspec 이 0건 매치로 죽는다 — 2026-09-12 종료 시퀀스
    #   첫 실행이 APPLY 직후 `error: pathspec 'HINTS.md' did not match any file(s)` 로 죽었다.
    #
    # README 는 같은 성격(배포 서사)이라 **계속 여기 남아** 브랜치 간 동일성을 보장한다.
    # (docs/report 가 tracked 예외로 승격되며 겪은 것과 같은 계열의 침묵 누락이다.)
    README.md
    # ★ 파일 열거가 아니라 **디렉터리 단위**다(2026-08-20 교정). 개별 열거는 같은 사고를
    #   **세 번** 냈다: ① families.json 신설 커밋에서 곧바로 미배선 ② HINT_ISSUANCE_CONTRACT.md
    #   가 처음부터 빠져 single-node 계약서가 **존재하지 않는 경로**를 가리키고 있었다
    #   ③ legacy_v1_pins.json 은 아직 안 바뀌어 우연히 같았을 뿐인 잠복 결함.
    #   hints/ 아래 추적 파일은 전부 hint 배포 레이어의 빌딩블럭이므로 브랜치 간 동일해야 한다.
    #   비추적 `hints/.central_authority`(중앙권위 마커)는 checkout 대상이 아니라 영향 없다.
    #   ★ MIRROR_DIRS 에도 함께 넣는다 — 안 넣으면 정본에서 지운 파일이 대상 브랜치에 유령으로 남는다.
    hints
    # ── README 삽화 (2026-08-18 추가) ──────────────────────────────────────────
    # README.md 가 `<img src="./assets/...">` 로 참조하므로 **README 와 한 벌**이다. README 만
    # 전파하고 assets 를 빼면 반대 브랜치에서 이미지가 404 로 깨진다 — 위 HINTS.md 주석이 적은
    # "배포받은 사람이 어느 브랜치를 체크아웃했느냐에 따라 달라지는 상태"의 같은 계열이고,
    # 실제로 2026-08-18 시점 single-node 의 assets 파일 수는 0 이었다.
    # ★ MIRROR_DIRS 에도 함께 넣는다 — 여기에만 넣으면 정본에서 지운 삽화가 대상 브랜치에
    #   유령으로 남는다(추가는 전파되고 삭제는 안 되는 비대칭).
    assets
    # Cross-cutting regression tests are tracked building blocks, never runtime artifacts.
    tests
    # ── 캠페인 아티팩트 체인 뼈대 (2026-09-06 추가 · plan_26090616 ②) ──────────────
    # `campaigns/README.md` 와 `campaigns/_template/**` 는 **추적 빌딩블럭**이고 인스턴스
    # `campaigns/<camp-id>/**` 는 gitignore 로 비추적이다. 그래서 디렉터리째 넣어도 휘발
    # 인스턴스는 따라가지 않는다(checkout 은 인덱스만 옮긴다).
    # ★ 이 행이 없어서 첫 싱크가 뼈대를 **조용히 빼먹었다**(2026-09-06 실측) — docs/report ·
    #   families.json · HINT_ISSUANCE_CONTRACT.md · assets 에 이은 같은 계열의 네 번째다.
    #   새 추적 루트를 만들면 여기와 MIRROR_DIRS 두 곳을 함께 갱신해야 한다.
    campaigns
)
# These directory roots are shared control-plane mirrors, not topology-local overlays. A path
# tracked on the destination under one of these roots but absent from the source must be staged for
# deletion; `git checkout <source> -- <dir>` updates existing paths but does not remove such stale
# destination-only files.
MIRROR_DIRS=(
    .agents/skills
    .codex
    .claude/rules
    .claude/skills
    .claude/rust
    .claude/schemas
    .claude/policies
    .claude/hooks
    # ⚠ `docs/report` 는 2026-09-12 에 **이 목록에서 빠졌다**(plan_26091210 Step 0-a).
    #   미러는 "정본에 없으면 대상에서 지운다" 인데, report 는 발행 시점이 고정된 **append-only
    #   공지**라 어느 방향이든 삭제가 곧 손실이다. 실측(2026-09-12): 이 줄이 있는 상태의
    #   single→multi 는 multi 전용 4건을, multi→single 은 single 전용 1건을 지웠다 — 인증서가
    #   같은 이유로 이미 미러에서 빠져 있었는데(아래 §의도적 비대칭) report 만 남아 있었다.
    #   대신 report 는 **합집합으로 수렴**한다(추가만 · 동일하면 skip · 같은 경로 다른 내용은
    #   사고이므로 RED). 그 판정은 아래 PATHS 열거 자리가 갖는다.
    assets
    hints
    # 뼈대에서 지운 틀이 대상 브랜치에 유령으로 남지 않게 한다(추가만 전파되고 삭제는 안 되는
    # 비대칭을 막는 것이 이 목록의 존재 이유다). 인스턴스는 비추적이라 이 판정 밖이다.
    campaigns
    tests
)
# Exact historical root paths removed by the self-contained owner relocation. These paths sit
# outside MIRROR_DIRS, so checkout alone cannot remove them from an older destination branch.
# Never widen this to `scripts/**`: only these reviewed tombstones may be staged for deletion.
ROOT_RELOCATION_TOMBSTONES=(
    scripts/agent_control.py
    scripts/cleanup_docker.py
    scripts/completion_gate.py
    scripts/doc_naming.py
    scripts/engine_liveness_watchdog.sh
    scripts/evidence_publisher.py
    scripts/harness_verify.py
    scripts/hint_tag.py
    scripts/host/vllm-drop-caches.sh
    scripts/install_host_safety.sh
    scripts/mem_watchdog.sh
    scripts/policy_registry.py
    scripts/providers/claude_code.py
    scripts/smoke_clone.sh
    scripts/sync_branches.sh
    scripts/systemd/easy-vllm-memwatch.service
    scripts/templates/hint_recipe.template.md
)
# Since the Rust port (plan_26111615 D4) each replacement is the moved program's Rust launcher (`.sh`) — or, for the
# provider adapter that has no launcher, its Rust source — never a `.py` (the `.py` are deleted; a `.py` replacement
# would make this guard fail "source replacement missing" on every sync).
# One-to-one owner replacements, in the same order as ROOT_RELOCATION_TOMBSTONES.  Apply validates
# canonical Git object -> destination index -> materialized bytes/mode for every entry before the
# first tombstone deletion.  This is deliberately explicit: widening/globbing would weaken review.
ROOT_RELOCATION_REPLACEMENTS=(
    .claude/skills/terraforming_node/scripts/agent_control.sh
    .claude/skills/vllm-recipe-explorer/scripts/cleanup_docker.sh
    .claude/policies/runtime/completion_gate.sh
    .claude/policies/runtime/doc_naming.sh
    .claude/skills/vllm-recipe-explorer/scripts/engine_liveness_watchdog.sh
    .claude/policies/runtime/evidence_publisher.sh
    .claude/policies/runtime/harness_verify.sh
    .claude/skills/hint-publisher/scripts/hint.sh
    .claude/skills/terraforming_node/scripts/host_safety/host/vllm-drop-caches.sh
    .claude/skills/terraforming_node/scripts/host_safety/install_host_safety.sh
    .claude/skills/terraforming_node/scripts/host_safety/mem_watchdog.sh
    .claude/policies/runtime/policy_registry.sh
    .claude/skills/terraforming_node/rust-main/src/provider_claude_code.rs
    .claude/skills/upstream-version-watch/scripts/smoke_clone.sh
    .claude/skills/upstream-version-watch/scripts/sync_branches.sh
    .claude/skills/terraforming_node/scripts/host_safety/systemd/easy-vllm-memwatch.service
    .claude/skills/hint-publisher/templates/00-hint.prompt.md
)
#   2026-09-22(plan_26092119 §4.9 · O5 shim 없이 제거): 두 hint 행의 후계를 바꿨다 — `scripts/hint_tag.py` → 단일 CLI
#   `hint.py`(hint_tag·hint_collect·hint_branch·hint_catalog 가 hint.py + hintlib/ 로 재구성됐다) · 옛 annotation 본문 템플릿
#   `hint_recipe.template.md` → 페이로드 지도 챕터 템플릿 `00-hint.prompt.md`(본문은 태그 zip 안 · D4). tombstone(옛 루트 경로)은
#   그대로다. verify_distribution.py `LOCAL_REPLACEMENTS` 와 **같은 커밋**에서 바꾼다(정확 일치 검사) — 이 표가 바뀐 회차의
#   동기화는 아래 self-overwrite 가드가 스크립트를 먼저 당기게 한다(2026-08-20 선례).
#   hint.py·hintlib/·templates = hint 배포 레이어 엔진(빌딩블럭 · 브랜치 동일 · `.claude/skills` 디렉터리 단위로 옮겨진다).
#   hints/index.json·HINTS.md 카탈로그는 원격 발행 태그에서 파생되는 데이터라 여기 미포함 — 각 브랜치가
#   `hint.py catalog derive` 로 재파생한다(아래 §hint 카탈로그 제외 · 태그는 브랜치 무관 전역이라 재파생 결과 동일). plan_26070222 §4.
#   build_patches/ 는 여기 없다 — output/<topology>/build_patches/ 통로에 격리(산출물 통로 불변식, single/multi 혼재 차단).
#   토폴로지별 독립이라 cross-branch 동기 대상 아님(서브 전달은 sync_to_sub 가 output/<t>/ 로 함). §4.7 · 3+1+1.
#   docs skeletons are each `example.md`; docs/report is shared as a complete subtree. Both source
#   enumeration and destination-only deletion use NUL-delimited Git output below.

usage() {
    cat <<'EOF'
사용법: sync_branches.sh --from <출발 브랜치> --mode <experimental|promotion> --manifest <path> [--apply] [--help]

  --from <브랜치>                  **필수**. 공통층의 출발(정본) 브랜치. 대상은 현재 체크아웃이다.
                                    양방향 허용 — 출발 브랜치가 *그 순간의* 정본이라는 뜻이지
                                    영구 정본이 따로 있다는 뜻이 아니다.

  --mode <experimental|promotion>  completion_gate.sh authorize 인가 모드(필수).
                                    실행 전 반드시 이 side-effect 인가를 통과해야 한다(HITL 게이트).
  --manifest <path>                work-manifest JSON 경로(필수). 절대경로 또는 호출 시점
                                    현재 디렉토리 기준 상대경로.
  --apply                          실제 복사 수행(기본은 DRY-RUN 미리보기만).
  --help, -h                       이 도움말을 출력하고 종료(레포/브랜치 확인을 전혀 하지 않음).

환경변수: DST_BRANCH(생략 시 현재 체크아웃에서 파생 — 명시하면 대상 가드가 그 값으로 검사한다).
          SRC_BRANCH 는 더 이상 읽지 않는다 — 출발 브랜치는 `--from` 으로만 정해진다.

예:
  bash .claude/skills/upstream-version-watch/scripts/sync_branches.sh --from multi-node --mode promotion --manifest manifests/sync.json
  bash .claude/skills/upstream-version-watch/scripts/sync_branches.sh --from multi-node --mode experimental --manifest manifests/sync.json --apply
EOF
}

# ── 인자 파싱(robust — 배열/따옴표만 사용, eval/문자열 재해석 없음) ──
ORIGINAL_CWD="$(pwd)"
GATE_MODE=""
HAVE_MODE=0
MANIFEST_ARG=""
HAVE_MANIFEST=0
SYNC_ACTION="dryrun"
FROM_BRANCH=""
HAVE_FROM=0

while [ $# -gt 0 ]; do
    case "$1" in
        --help|-h)
            usage
            exit 0
            ;;
        --mode)
            if [ $# -lt 2 ]; then
                echo "[sync-branches] FAIL: --mode 뒤에 값이 필요합니다(experimental|promotion)." >&2
                exit 2
            fi
            GATE_MODE="$2"
            HAVE_MODE=1
            shift 2
            ;;
        --manifest)
            if [ $# -lt 2 ]; then
                echo "[sync-branches] FAIL: --manifest 뒤에 경로가 필요합니다." >&2
                exit 2
            fi
            MANIFEST_ARG="$2"
            HAVE_MANIFEST=1
            shift 2
            ;;
        --from)
            if [ $# -lt 2 ]; then
                echo "[sync-branches] FAIL: --from 뒤에 출발 브랜치 이름이 필요합니다." >&2
                exit 2
            fi
            FROM_BRANCH="$2"
            HAVE_FROM=1
            shift 2
            ;;
        --apply)
            SYNC_ACTION="apply"
            shift
            ;;
        *)
            echo "[sync-branches] FAIL: 알 수 없는 인자: $1 (도움말: --help)" >&2
            exit 2
            ;;
    esac
done

# ── 출발 브랜치 확정 (파싱 뒤에 한다 — 아래 hint 가드가 **확정된 값**을 봐야 한다) ──
if [ "$HAVE_FROM" -ne 1 ] || [ -z "$FROM_BRANCH" ]; then
    echo "[sync-branches] FAIL: --from <출발 브랜치> 는 필수입니다." >&2
    echo "  출발 브랜치가 그 순간의 공통층 정본이고, 대상은 현재 체크아웃입니다." >&2
    echo "  예: bash .../sync_branches.sh --from multi-node --mode promotion --manifest <work.json>" >&2
    exit 2
fi
SRC_BRANCH="$FROM_BRANCH"

# ── hint 브랜치는 sync 대상이 아니다 (plan_26090107 R7 · 2026-09-01) ────────────────
#   hint 는 **빌딩블럭이 아니라 산출물**이다. 그 브랜치의 트리는 `hint.py continue`(`hintlib/branch.py` · 2026-09-22 옛
#   `hint_branch.py` 에서 이관)가 allowlist 로 매번 새로 짓는 페이로드이며, 코드·스킬이 들어가면 그 순간 합격기준 A1(archive 에 `.claude/`
#   엔트리 0)이 깨진다. ALLOWLIST 는 `.claude/skills` 를 통째로 복사하므로 방향을 착각하면
#   **산출물 브랜치를 빌딩블럭으로 덮어쓴다** — 되돌리려면 페이로드를 다시 지어야 한다.
#
#   ★ 2026-09-12: 이 가드를 **인자 파싱 뒤로 옮겼다**(plan_26091210 A10). 종전에는 파일 상단에서
#     env 기본값을 보고 판정했는데, `--from` 도입 후 그 자리에서는 SRC 가 아직 비어 있어
#     `--from hint` 가 그대로 통과했을 것이다. 가드는 **확정된 값**을 봐야 가드다.
for _b in "$SRC_BRANCH" "$DST_BRANCH"; do
    [ -n "$_b" ] || continue
    case "$_b" in
        hint|refs/heads/hint)
            echo "[sync_branches] 거부: hint 브랜치는 sync 대상이 아니다(산출물 · plan R7)." >&2
            echo "  hint 페이로드는 hint.sh continue(hintlib/branch.py) 가 allowlist 로 새로 짓는다." >&2
            exit 2 ;;
    esac
done

# ── 스크립트 자신의 온디스크 위치에서 repo root 를 찾는다(호출자 CWD 의존 금지) ──
SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" >/dev/null 2>&1 && pwd -P)"
if ! REPO_ROOT="$(git -C "$SCRIPT_DIR" rev-parse --show-toplevel 2>/dev/null)"; then
    echo "[sync-branches] FAIL: 스크립트 위치($SCRIPT_DIR)에서 git 레포를 찾을 수 없습니다." >&2
    exit 3
fi
# JSON 소형 판독기(Rust ELF 런처) 찾기 — 대상 루트 결정(위, 스크립트 위치)은 건드리지 않는다. 런처+바이너리 쌍을
#   ① 스크립트 옆 → ② 같은 저장소의 주 작업 트리(정본 체크아웃)의 같은 경로 순으로 찾고, ③ 둘 다 없으면 fail-closed(Python 폴백 없음).
_ij_usable() {  # $1 = 후보 scripts 폴더
    [ -f "$1/inline_json.sh" ] || return 1
    local _rt="${EASY_VLLM_UPSTREAM_RUNTIME_ROOT-$1/../rust/runtime}"
    [ -f "$_rt/target/release/inline_json" ] && [ -x "$_rt/target/release/inline_json" ]
}
IJ=""
if _ij_usable "$SCRIPT_DIR"; then
    IJ="$SCRIPT_DIR/inline_json.sh"
else
    _IJ_COMMON="$(git -C "$SCRIPT_DIR" rev-parse --path-format=absolute --git-common-dir 2>/dev/null || true)"
    if [ -n "$_IJ_COMMON" ]; then
        _IJ_MAIN="$(dirname -- "$_IJ_COMMON")"
        _IJ_ALT="$_IJ_MAIN/${SCRIPT_DIR#"$REPO_ROOT"/}"
        if [ -d "$_IJ_ALT" ] && _ij_usable "$_IJ_ALT"; then
            IJ="$_IJ_ALT/inline_json.sh"
        fi
    fi
fi
if [ -z "$IJ" ]; then
    echo "[sync-branches] FAIL: inline_json 런처/바이너리를 스크립트 옆($SCRIPT_DIR)에서도, 주 작업 트리에서도 찾을 수 없습니다. Python 폴백은 없습니다 — 정본 체크아웃에서 runtime 크레이트를 release 빌드하세요." >&2
    exit 3
fi

# ── manifest 경로는 호출 시점 CWD 기준으로 지금(어떤 cd 도 하기 전) 단 한 번, 결정론적으로 해소한다 ──
RESOLVED_MANIFEST=""
if [ "$HAVE_MANIFEST" -eq 1 ]; then
    case "$MANIFEST_ARG" in
        /*) RESOLVED_MANIFEST="$MANIFEST_ARG" ;;
        *) RESOLVED_MANIFEST="$ORIGINAL_CWD/$MANIFEST_ARG" ;;
    esac
fi

# 게이트 = Rust completion_gate 런처(.claude/rust/policy-gate · 실행파일 부재 = 런처가 exit 127 + 빌드 안내, Python 폴백 없음).
GATE_SCRIPT="$REPO_ROOT/.claude/policies/runtime/completion_gate.sh"
if [ ! -f "$GATE_SCRIPT" ]; then
    echo "[sync-branches] FAIL: completion_gate 런처가 없어 authorize 를 실행할 수 없습니다: $GATE_SCRIPT" >&2
    exit 127
fi
# 게이트 ELF 는 비추적 빌드 산출물이다 — 종료 시퀀스가 만든 반대 브랜치 임시 워크트리에는 target/ 가 없다.
#   layer_ledger·inline_json 과 같은 규칙으로 찾는다: 호출자의 COMPLETION_GATE_BIN → 이 체크아웃의 빌드 →
#   같은 저장소 주 작업 트리(정본 체크아웃)의 빌드. 어디에도 없으면 런처가 exit 127 + 빌드 안내(Python 폴백 ✗).
#   게이트의 pre-side-effect tripwire 가 부르는 runtime_selftest ELF 도 같은 규칙이다(2026-11-17 실측: 워크트리에서
#   게이트 ELF 만 찾아 넘겨 tripwire 가 "Rust 실행파일이 없다" 로 TRIPWIRE_FAILED — 이식이 남긴 이음매).
_GATE_BIN_REL=".claude/rust/policy-gate/target/release/completion_gate"
_GATE_ENV=()
_GB_COMMON="$(git -C "$REPO_ROOT" rev-parse --path-format=absolute --git-common-dir 2>/dev/null || true)"
for _pair in "COMPLETION_GATE_BIN=$_GATE_BIN_REL" \
             "RUNTIME_SELFTEST_BIN=.claude/rust/policy-selftest/target/release/runtime_selftest"; do
    _var="${_pair%%=*}"; _rel="${_pair#*=}"
    if [ -z "${!_var+set}" ] && [ ! -x "$REPO_ROOT/$_rel" ] \
       && [ -n "$_GB_COMMON" ] && [ -x "$(dirname -- "$_GB_COMMON")/$_rel" ]; then
        _GATE_ENV+=("$_var=$(dirname -- "$_GB_COMMON")/$_rel")
    fi
done

cd "$REPO_ROOT"

# ── side-effect 인가 게이트: 소스 브랜치 검증·경로 열거·git diff·git checkout 이전에 동기 호출 ──
gate_cmd=(env "${_GATE_ENV[@]}" bash "$GATE_SCRIPT" authorize --action sync_branches --repo-root "$REPO_ROOT")
if [ "$HAVE_MANIFEST" -eq 1 ]; then
    gate_cmd+=(--manifest "$RESOLVED_MANIFEST")
fi
if [ "$HAVE_MODE" -eq 1 ]; then
    gate_cmd+=(--mode "$GATE_MODE")
fi

gate_stdout="$("${gate_cmd[@]}")" && gate_exit=0 || gate_exit=$?

gate_allowed="false"
if [ -n "$gate_stdout" ]; then
    gate_allowed="$(printf '%s' "$gate_stdout" | "$IJ" allowed 2>/dev/null)"
    [ "$gate_allowed" = "true" ] || gate_allowed="false"
fi

if [ "$gate_exit" -ne 0 ] || [ "$gate_allowed" != "true" ]; then
    if [ -n "$gate_stdout" ]; then
        printf '%s\n' "$gate_stdout"
        if [ "$gate_exit" -ne 0 ]; then
            exit "$gate_exit"
        fi
        exit 1
    fi
    # completion_gate.py 자체를 실행/파싱하지 못한 경우(예: 크래시) — 결정론 wrapper 로 대체.
    "$IJ" gate-unreadable-branches "$GATE_MODE" "$RESOLVED_MANIFEST" "$gate_exit"
    exit 2
fi

# ── 인가됨 — 여기서부터 기존 로직(변경 없음) ──

# ── pre-flight: git 레포 + 현재 브랜치 = DST_BRANCH ──
if ! git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    echo "[sync-branches] FAIL: git 레포 안에서 실행해야 합니다."; exit 3
fi
CUR_BRANCH="$(git rev-parse --abbrev-ref HEAD)"
# 대상은 **현재 체크아웃**이다. 환경변수로 명시했다면 그 값을 그대로 두어 아래 가드가 어긋남을
# 잡게 한다 — 파생이 가드를 삼키면 그 가드는 살아 있는 척하는 죽은 검사가 된다.
DST_BRANCH="${DST_BRANCH:-$CUR_BRANCH}"
if [ "$CUR_BRANCH" != "$DST_BRANCH" ]; then
    echo "[sync-branches] FAIL: 현재 브랜치=$CUR_BRANCH 이지만 대상은 $DST_BRANCH 입니다."
    echo "[sync-branches]   먼저 'git checkout $DST_BRANCH' 후 다시 실행하세요(working-dir 보호)."
    exit 3
fi
if ! git rev-parse --verify "$SRC_BRANCH" >/dev/null 2>&1; then
    echo "[sync-branches] FAIL: 정본 브랜치 '$SRC_BRANCH' 가 없습니다."; exit 3
fi
if [ "$SRC_BRANCH" = "$DST_BRANCH" ]; then
    echo "[sync-branches] FAIL: --from 과 대상이 같은 브랜치입니다($SRC_BRANCH)." >&2
    echo "[sync-branches]   자기 자신에서 동기화할 것은 없습니다 — 반대 브랜치를 체크아웃하세요." >&2
    exit 3
fi

# ── RED ①: 대상 워킹트리에 미커밋 변경이 있으면 멈춘다 (2026-09-12 · plan_26091210 §3.5) ──
#
# 아래 `git checkout <SRC> -- PATHS` 는 **머지가 아니라 덮어쓰기**다. 미커밋 편집이 그 경로에 있으면
# 경고 없이 사라진다(감사 등급 ⑥ — 이 스크립트 전체에 dirty 검사가 0건이었다).
#
# **자동 stash 는 하지 않는다.** stash 는 되돌릴 수 있는 것처럼 보이지만 그 순간 작업물이 사람이
# 모르는 자리로 옮겨 가고, 다음 사람에게는 "누가 언제 왜" 가 없는 상태로 보인다. 끝내지 못한 작업은
# 커밋하거나 되돌리는 것이 헌법의 요구(§완료 조건: 작업 단위가 끝나면 미커밋 0)이고, 그 선택은
# 사람의 것이다.
#
# 예외는 **하나**뿐이고 무손실 증명이 있다: 워킹트리 바이트가 이미 `$SRC_BRANCH` 와 동일한 경로.
# checkout 이 쓸 바이트 == 지금 있는 바이트이므로 덮어써도 잃을 것이 0 이다.
#
# 이 예외가 없으면 바로 아래 **자기 일관성 가드가 출력하는 처방**
# (`git checkout <SRC> -- <이 스크립트>`)을 그대로 따른 사람이 여기서 막힌다. 안내대로 했는데
# 막히는 것은 안전장치가 아니라 **교착**이다(헌법 노드제어 ③ — 실행자 없는 처방). 2026-09-12
# 종료 시퀀스 첫 실행이 정확히 그렇게 죽었다: 시퀀스가 가드를 만족시키려 스크립트를 당겨오자
# 그 행위가 이 게이트를 발화시켰다.
#
# 예외에 들지 **않는** 것: 미추적(정본에 비교할 바이트가 없고 `git add -A` 가 쓸어 담는다) ·
# 삭제 · 정본에 없는 경로. 이것들은 종전대로 RED 다.
_DIRTY="$(git -c core.quotePath=false status --porcelain)"
_RISK=""
while IFS= read -r _line; do
    [ -n "$_line" ] || continue
    _p="${_line:3}"
    case "$_p" in *" -> "*) _p="${_p##* -> }" ;; esac          # rename/copy 는 목적지를 본다
    case "$_p" in \"*\") _p="${_p#\"}"; _p="${_p%\"}" ;; esac      # 특수문자 경로의 인용 해제
    if [ -f "$_p" ] && git cat-file -e "$SRC_BRANCH:$_p" 2>/dev/null \
       && [ "$(git hash-object -- "$_p")" = "$(git rev-parse "$SRC_BRANCH:$_p")" ]; then
        continue
    fi
    _RISK="${_RISK}${_line}"$'\n'
done <<< "$_DIRTY"
if [ -n "$_RISK" ]; then
    echo "[sync-branches] FAIL(DIRTY_WORKTREE): 대상 브랜치 $DST_BRANCH 에 미커밋 변경이 있습니다." >&2
    printf '%s' "$_RISK" | head -40 >&2
    echo "[sync-branches]   동기화는 덮어쓰기이므로 이 변경들은 경고 없이 사라집니다." >&2
    echo "[sync-branches]   커밋하거나 되돌린 뒤 다시 실행하세요(자동 보관하지 않습니다)." >&2
    echo "[sync-branches]   (내용이 이미 $SRC_BRANCH 와 바이트 동일한 경로는 위 목록에서 빠집니다 — 잃을 것이 없습니다.)" >&2
    exit 8
fi

# ── RED ②: 대상 브랜치의 공통층이 출발 브랜치에 없는 변경을 들고 있는가 ──────────────
#
# 이 동기화는 머지가 아니라 덮어쓰기다. 대상에만 있는 더 새로운 공통층 변경이 있으면 그대로
# 사라진다 -- 그래서 실무에 "cherry-pick 선행" 관행이 자랐고, 그 관행은 사람이 기억해야만 도는
# 절차였다. 이제 기계가 판정한다. 판정 기준은 **원장이 기록한 동기 지점 이후의 공통층 diff** 다.
#
# ★ 2026-09-14(⑧-pre D2 S1·S2): 이 검사는 **구조적으로 울릴 수 없었다**. 셋이 겹쳐 있었다:
#   ⓐ 원장은 동기화 제외라 대상 워크트리(multi→single 이면 single-node)에 **없다** → 늘 empty-ledger.
#   ⓑ 종료 시퀀스는 ④ 에서 이번 항목을 먼저 적은 뒤 여기로 오는데, 판정기는 **마지막 항목만** 봐서
#      아직 착지하지 않은 항목을 보고 늘 판정 불가였다. 재실행 회차의 착지도 원장 기록 커밋과 달라 못 찾았다.
#   ⓒ 판정 불가는 안내 한 줄 뒤 **그대로 진행**했다 -- 자동 시퀀스 안에서는 아무도 그 줄을 읽지 않는다.
#   처방: 원장은 출발 브랜치 ref 에서 **읽기만** 한다(`--ledger-ref` · 복제 ✗ · policy:GIT_SINGLE_AUTHORITY) ·
#   동기 지점은 원장 항목을 거꾸로 훑어 **실제로 내려앉은 공통층 트리**로 찾는다 · 동기 지점이 없으면
#   `--counterpart` 로 blob 조상 판정을 한다. 그래서 결과는 clean/diverged 둘 중 하나이고, 그 밖(판정기
#   자체의 실패 · 원장 무결성 결함 · 판정기 부재)은 **멈춘다**(COMMON_LAYER_UNJUDGED) -- 판정하지 못한 덮어쓰기를
#   통과로 두지 않는다.
# ★ 처방을 따르면 풀려야 한다(2026-09-14 ⑧-pre D2 리뷰 교정): 대상 전용 변경을 출발 브랜치로 옮기면(cherry-pick)
#   판정기가 그 파일을 **흡수**(absorbed)로 뺀다 -- 종전 판정은 동기 지점 이후 대상 diff 만 봐서 옮긴 뒤에도 영원히
#   diverged 였다(안내대로 했는데 막히는 교착).
#
# ★ 판정기도 정본 버전이어야 한다 -- 아래 자기 일관성 가드와 **같은 논리**다. 반대 브랜치 워크트리의
#   판정기(Rust 런처 `layer_ledger.sh` + 판정 규칙 소스 `rust/runtime-main/src/layer_ledger.rs`)는 반대 브랜치 판본이라,
#   판정 규칙이 바뀐 회차에는 옛 규칙(또는 모르는 인자로 죽는 판정기)이 판정한다. 그래서 출발 브랜치와 바이트가
#   다르면 판정 전에 멈추고 당겨오라고 말한다(종료 시퀀스는 sync_branches.sh 와 함께 미리 당겨온다 · RED ① 은
#   출발 브랜치와 바이트 동일한 경로를 뺀다). ELF 는 비추적 빌드 산출물이라 inline_json 과 같은 규칙으로 찾는다:
#   호출자의 EASY_VLLM_UPSTREAM_RUNTIME_ROOT → 이 체크아웃의 runtime → 같은 저장소 주 작업 트리의 runtime(정본 체크아웃).
#   어디에도 없으면 판정하지 못한 것이다(COMMON_LAYER_UNJUDGED · Python 폴백 ✗).
_LEDGER_REL=".claude/skills/upstream-version-watch/scripts/layer_ledger.sh"
_LEDGER_SRC_REL=".claude/skills/upstream-version-watch/rust/runtime-main/src/layer_ledger.rs"
_LEDGER_RT_REL=".claude/skills/upstream-version-watch/rust/runtime-main"   # layer_ledger 의 크레이트(plan_26120905 X3) — layer_ledger.sh 가 읽는 변수도 그 크레이트의 것
_LEDGER="$REPO_ROOT/$_LEDGER_REL"
if git cat-file -e "$SRC_BRANCH:$_LEDGER_SRC_REL" 2>/dev/null && git cat-file -e "$SRC_BRANCH:$_LEDGER_REL" 2>/dev/null; then
    _LEDGER_STALE=()
    for _lr in "$_LEDGER_REL" "$_LEDGER_SRC_REL"; do
        if [ ! -f "$REPO_ROOT/$_lr" ] || [ "$(git hash-object -- "$REPO_ROOT/$_lr")" != "$(git rev-parse "$SRC_BRANCH:$_lr")" ]; then
            _LEDGER_STALE+=("$_lr")
        fi
    done
    if [ "${#_LEDGER_STALE[@]}" -gt 0 ]; then
        echo "[sync-branches] FAIL(LEDGER_JUDGE_STALE): 갈라짐 판정기가 정본($SRC_BRANCH)과 다릅니다 — 옛 규칙으로 판정하지 않습니다." >&2
        echo "[sync-branches]   먼저 판정기만 당겨온 뒤 다시 실행하세요(RED ① 은 정본과 바이트 동일한 경로를 막지 않습니다):" >&2
        echo "[sync-branches]     git checkout $SRC_BRANCH -- ${_LEDGER_STALE[*]}" >&2
        exit 3
    fi
    _LEDGER_ENV=()
    if [ "${EASY_VLLM_UPSTREAM_RUNTIME_MAIN_ROOT+set}" != set ] && [ ! -x "$REPO_ROOT/$_LEDGER_RT_REL/target/release/layer_ledger" ]; then
        _LL_COMMON="$(git -C "$REPO_ROOT" rev-parse --path-format=absolute --git-common-dir 2>/dev/null || true)"
        _LL_MAIN_RT="$(dirname -- "${_LL_COMMON:-/nonexistent/.git}")/$_LEDGER_RT_REL"
        if [ -n "$_LL_COMMON" ] && [ -x "$_LL_MAIN_RT/target/release/layer_ledger" ]; then
            _LEDGER_ENV=("EASY_VLLM_UPSTREAM_RUNTIME_MAIN_ROOT=$_LL_MAIN_RT")
        fi
    fi
    _DIV_RC=0
    # stdout 은 JSON 계약이다 -- 진단(stderr)을 섞으면 경고 한 줄이 판정 불가를 만든다. 진단은 따로 받아 멈출 때 보인다.
    _DIV_ERR="$(mktemp)"
    _DIV_JSON="$(env "${_LEDGER_ENV[@]}" bash "$_LEDGER" divergence --repo "$REPO_ROOT" --branch "$DST_BRANCH" \
                     --counterpart "$SRC_BRANCH" --ledger-ref "$SRC_BRANCH" 2>"$_DIV_ERR")" || _DIV_RC=$?
    _DIV_STDERR="$(head -c 4000 "$_DIV_ERR")"; rm -f "$_DIV_ERR"
    _DIV_SUMMARY="$(printf '%s' "$_DIV_JSON" | "$IJ" divergence-summary 2>/dev/null || printf 'unreadable\t-\t-\t-\t0')"
    IFS=$'\t' read -r _DIV_STATUS _DIV_BASIS _DIV_BASE _DIV_SP _DIV_ABSORBED <<< "$_DIV_SUMMARY"
    case "$_DIV_STATUS" in
        diverged)
            echo "[sync-branches] FAIL(COMMON_LAYER_DIVERGED): 대상 $DST_BRANCH 의 공통층이 출발 브랜치에 없는 변경을 들고 있습니다." >&2
            echo "[sync-branches]   판정 근거: basis=$_DIV_BASIS · base=$_DIV_BASE · 동기 지점=$_DIV_SP" >&2
            printf '%s\n' "$_DIV_JSON" >&2
            echo "[sync-branches]   덮어쓰면 그 변경은 사라집니다 — 보존할 변경이면 위 커밋을 먼저 출발 브랜치($SRC_BRANCH)로 옮기세요" >&2
            echo "[sync-branches]   (옮기면 이 검사가 흡수로 인식합니다). 버릴 변경이면 사람이 $DST_BRANCH 에서 되돌린 뒤 다시 실행하세요." >&2
            exit 9 ;;
        clean)
            _DIV_WEAK=""
            [ "$_DIV_BASIS" != "blob-ancestry" ] || _DIV_WEAK=" · ⚠ 약한 판정(동기 지점 없음 — 새 판본을 받은 적 없는 되돌림은 보이지 않는다 · 아래 diff 를 사람이 확인하세요)"
            echo "[sync-branches] 공통층 갈라짐 검사: clean(덮으면 사라질 대상 변경 0 · 흡수 ${_DIV_ABSORBED:-0}건 · basis=$_DIV_BASIS · base=$_DIV_BASE · 동기 지점=$_DIV_SP$_DIV_WEAK)" ;;
        *)
            echo "[sync-branches] FAIL(COMMON_LAYER_UNJUDGED): 공통층 갈라짐을 판정하지 못했습니다(status=$_DIV_STATUS · rc=$_DIV_RC)." >&2
            printf '%s\n' "$_DIV_JSON" | head -40 >&2
            [ -z "$_DIV_STDERR" ] || printf '%s\n' "$_DIV_STDERR" >&2
            echo "[sync-branches]   판정하지 못한 덮어쓰기는 통과로 두지 않습니다 — 판정기 출력의 원인을 고친 뒤 다시 실행하세요." >&2
            exit 10 ;;
    esac
else
    # 판정기 도입(2026-09-12) 이전의 출발 브랜치다. 판정할 규칙이 그 브랜치에 없다 -- 그래도 **멈춘다**(⑧-pre D2 리뷰 교정).
    #   종전에는 경고 한 줄 뒤 판정 없이 덮었다 = 위 COMMON_LAYER_UNJUDGED 가 없앤 바로 그 통과다. 운영 브랜치 둘은
    #   이미 판정기를 들고 있으므로(`--from` 은 hint 외 아무 브랜치나 받는다) 이 자리는 옛 브랜치에서의 동기화뿐이고,
    #   그것은 판정 없는 덮어쓰기를 사람이 따로 정할 일이다. 우회 인자는 두지 않는다.
    echo "[sync-branches] FAIL(COMMON_LAYER_UNJUDGED): 출발 브랜치 $SRC_BRANCH 에 갈라짐 판정기($_LEDGER_REL)가 없습니다 — 판정하지 못한 덮어쓰기는 통과로 두지 않습니다." >&2
    echo "[sync-branches]   판정기 도입(2026-09-12) 이전 브랜치입니다. 운영 브랜치(single-node·multi-node)를 출발로 쓰세요." >&2
    exit 10
fi

# ── pre-flight: 이 스크립트 자신이 정본과 동일 버전인가 (self-overwrite 위험 차단) ──
#
# apply 의 `git checkout <SRC> -- PATHS` 는 **이 파일 자신도 덮는다**(sync_branches.sh 가 PATHS 에
# 있다). 그런데 bash 는 배열·함수를 **시작 시 읽어둔 내용**으로 갖고 있고 본문은 파일에서 이어 읽는다
# — 즉 checkout 이후로는 *메모리는 구버전 · 디스크는 신버전* 이 되어 동작이 정의되지 않는다.
#
# 2026-08-20 실제 발생: hint_tag.py 를 hint-publisher 로 이관해 relocation 표가 바뀐 회차에서,
# checkout 뒤의 replacement 검증이 **메모리에 남은 구경로**를 찾다 죽었다:
#     FAIL: source replacement missing before tombstone scripts/hint_tag.py: <구경로>
# 디스크의 표에는 신경로가 이미 들어와 있었으므로, 사람이 파일을 열어보면 "왜 죽었는지" 알 수 없다.
#
# 처방: **불일치면 아예 시작하지 않는다.** 스크립트만 먼저 당겨오게 해서 메모리와 디스크를 같은
# 버전으로 맞춘 뒤 실행시킨다. 검증 자체를 checkout 앞으로 옮기지 않는 이유는, 그 검증이 의도적으로
# *materialized* 바이트(체크아웃 결과물)를 보기 때문이다 — 앞으로 옮기면 그 보장을 잃는다.
SELF_BASENAME="$(basename -- "${BASH_SOURCE[0]}")"
SELF_REL="${SCRIPT_DIR#"$REPO_ROOT"/}/$SELF_BASENAME"
if [ "$SELF_REL" != "$SCRIPT_DIR/$SELF_BASENAME" ] && git cat-file -e "$SRC_BRANCH:$SELF_REL" 2>/dev/null; then
    SELF_SRC_BLOB="$(git rev-parse "$SRC_BRANCH:$SELF_REL")"
    SELF_DISK_BLOB="$(git hash-object -- "$REPO_ROOT/$SELF_REL")"
    if [ "$SELF_SRC_BLOB" != "$SELF_DISK_BLOB" ]; then
        echo "[sync-branches] FAIL: 이 스크립트가 정본($SRC_BRANCH)과 다릅니다." >&2
        echo "[sync-branches]   disk=${SELF_DISK_BLOB:0:12}  $SRC_BRANCH=${SELF_SRC_BLOB:0:12}" >&2
        echo "[sync-branches]   apply 는 이 파일 자신도 덮으므로, 그대로 진행하면 메모리(구버전)와" >&2
        echo "[sync-branches]   디스크(신버전)가 갈려 relocation 검증이 엉뚱한 경로를 찾다 죽습니다." >&2
        echo "[sync-branches]   먼저 스크립트만 당겨온 뒤 다시 실행하세요:" >&2
        echo "[sync-branches]     git checkout $SRC_BRANCH -- $SELF_REL" >&2
        exit 3
    fi
fi

# ── allowlist 경로를 실제 존재(정본 측) 기준으로 확정 ──
#   git pathspec 으로 main 트리에 실제로 있는 항목만 복사 대상으로 모은다.
PATHS=()
for p in "${ALLOWLIST[@]}"; do
    if git cat-file -e "$SRC_BRANCH:$p" 2>/dev/null \
       || git ls-tree -r --name-only "$SRC_BRANCH" -- "$p" 2>/dev/null | grep -q .; then
        PATHS+=("$p")
    else
        echo "[sync-branches] (skip) 정본 $SRC_BRANCH 에 없음: $p"
    fi
done
# docs skeletons + report artifacts + 재현성 인증서 (canonical tree enumeration, NUL-safe).
#
# ★ `docs/benchmark/benchmark_*.yaml` (2026-08-20 추가 · plan_26082017 W2-b): 인증서가 tracked
#   예외로 승격되면서 이 열거에 빠지면 **같은 침묵 누락이 네 번째**가 된다(선례: families.json ·
#   HINT_ISSUANCE_CONTRACT.md · legacy_v1_pins.json · docs/report). hint 태그는 git **태그**라
#   브랜치와 무관하게 존재하는데, 그 footer 의 `certificate_ref` 가 가리키는 인증서가 한쪽
#   브랜치에만 있으면 **수신자가 어느 브랜치를 체크아웃했느냐에 따라 증거 도달이 갈린다.**
#   (2026-09-03 F-6a: footer 의 digest 3필드는 삭제됐고 참조 경로는 남았다 — 이 열거의 사유는
#   digest 대조가 아니라 참조 대상의 존재 자체다.)
#
# ⚠ 의도적 비대칭: 인증서는 MIRROR_DIRS 에 **넣지 않는다**. hints/·assets/ 와 달리 인증서는
#   측정 시점에 고정되는 **append-only 증거**다. 미러로 만들면 정본에 없는 = 반대 브랜치가
#   자기 환경에서 발행한 인증서가 동기화 때마다 삭제된다. 양방향 동기화를 거치며 두 브랜치가
#   **합집합**으로 수렴하는 것이 옳다(유령 파일이 아니라 보존이다).
#
# ★ `docs/report/*` 는 **전수 복사가 아니라 합집합 수렴**이다(2026-09-12 · plan_26091210 Step 0-a).
#   위 인증서 문단이 편 논리를 report 에도 그대로 적용한 것이다 — 둘 다 발행 시점이 고정된
#   append-only 산출물이고, 어느 브랜치에서 발행했는지는 수신자에게 아무 의미가 없다.
#     ⓐ 대상에 없다        → 복사한다(PATHS 에 추가)
#     ⓑ 대상에 있고 동일    → 건너뛴다(할 일이 없다)
#     ⓒ 대상에 있고 다르다  → **사고다**. 같은 경로를 두 번 발행했다는 뜻이므로 덮어쓰지 않고 멈춘다.
#   비교는 git-대-git(`git rev-parse <ref>:<path>`)으로 한다. 워킹트리 해시(`git hash-object`)로
#   잡으면 `.gitattributes` 의 eol 변환이 끼어들어 판정이 흔들린다. 열거는 `-z` NUL 이어야 한다 —
#   `--name-only` 의 기본 quotePath 가 한글 경로를 이스케이프해 거짓 drift 를 만든 선례가 있다.
REPORT_ADD=()
REPORT_CONFLICT=()
REPORT_SKIP=0
while IFS= read -r -d '' f; do
    case "$f" in
        docs/report/*)
            _src_blob="$(git rev-parse --verify --quiet "$SRC_BRANCH:$f" || true)"
            _dst_blob="$(git rev-parse --verify --quiet "HEAD:$f" || true)"
            if [ -z "$_dst_blob" ]; then
                PATHS+=("$f"); REPORT_ADD+=("$f")
            elif [ "$_src_blob" = "$_dst_blob" ]; then
                REPORT_SKIP=$((REPORT_SKIP + 1))
            else
                REPORT_CONFLICT+=("$f")
            fi
            ;;
        docs/*/example.md|docs/benchmark/benchmark_*.yaml) PATHS+=("$f") ;;
    esac
done < <(git ls-tree -r -z --name-only "$SRC_BRANCH" -- docs/ 2>/dev/null)

# 합집합 수렴의 유일한 RED. 여기서 멈추는 편이 싸다 — 덮어쓰면 한쪽 발행본이 이력에만 남는다.
if [ "${#REPORT_CONFLICT[@]}" -gt 0 ]; then
    echo "[sync-branches] FAIL(REPORT_CONFLICT): 같은 경로가 두 브랜치에 **다른 내용**으로 있습니다." >&2
    echo "[sync-branches]   report 는 append-only 공지라 같은 경로를 두 번 발행한 것 자체가 사고입니다." >&2
    for f in "${REPORT_CONFLICT[@]}"; do
        echo "[sync-branches]   - $f" >&2
        echo "[sync-branches]       $SRC_BRANCH=$(git rev-parse --short "$SRC_BRANCH:$f")  HEAD=$(git rev-parse --short "HEAD:$f")" >&2
    done
    echo "[sync-branches]   해소: 둘 중 하나를 새 발행 시각의 파일명으로 다시 내거나, 한쪽 커밋을" >&2
    echo "[sync-branches]         cherry-pick 으로 상대 브랜치에 먼저 실어 두 자리를 같게 만드세요." >&2
    echo "[sync-branches]   덮어쓰기는 하지 않습니다." >&2
    exit 7
fi

if [ "${#PATHS[@]}" -eq 0 ]; then
    echo "[sync-branches] FAIL: 복사할 allowlist 경로가 정본에 하나도 없습니다."; exit 2
fi

# ── 특화헌법 제외 (2026-09-12 · plan_26091210 §3.5 · policy BRANCH_CONSTITUTION_LAYERING C1·C3) ──
#
# 특화층은 **같은 경로에 브랜치별로 다른 내용**을 드는 파일이다. 동기화가 이것을 옮기면 두 브랜치가
# 다시 같아지고, 이 개편이 없애려던 상태로 돌아간다. 그래서 방향과 무관하게 절대 전파하지 않는다.
#
# ★ 제외를 **배열 원소로** 넣는 이유(둘 다 실측):
#   ① 아래 apply 의 `git checkout … -- "${PATHS[@]}"` 줄은 정책 술어와 배포검증이 **문자 그대로**
#      단언하는 앵커다. 그 줄에 인자를 덧붙이면 두 검사가 동시에 깨진다.
#   ② 위 열거는 `git ls-tree` 인데 ls-tree 는 exclude 매직을 fatal 로 거부한다. 반면
#      `git checkout` 과 `git diff` 는 받는다 — 그래서 제외는 소비자(checkout/diff) 쪽에서만 성립한다.
#
# ★ 선행 `**/` 를 쓰지 않는 이유: git pathspec 의 선행 `**/` 는 디렉터리 0개를 매치하지 않아
#   루트 파일이 빠져나간다(실측). 이 문자열의 단일 권위는
#   `.claude/policies/runtime/topology_parity.py` 의 `LAYER_EXCLUDE_PATHSPEC` 이고,
#   여기 리터럴과의 일치는 runtime_selftest 의 tripwire 가 교차검증한다(정적 파일끼리는 한쪽이
#   다른 쪽을 생성할 수 없으므로 교차검증이 차선이다).
PATHS+=(':(exclude)*.topology.md')

# ── hint 카탈로그 제외 (2026-09-12 · plan_26091210 §3.5) ──────────────────────────
#   `hints/index.json` 과 `HINTS.md` 는 **원격 발행 태그에서 파생되는 데이터**다(진실원천 =
#   `git ls-remote --tags`). 복사로 옮기면 한쪽 브랜치의 *로컬 상태 스냅샷* 이 정본 행세를 하게
#   된다 — 손저작 카탈로그 평면이 폐쇄된 이유가 그것이다. 양 브랜치가 각자
#   `hint.py catalog derive --remote <원격>`(2026-09-22 옛 `hint_catalog.py derive` 의 후계)으로 재파생하면 같은
#   결과에 수렴한다(태그는 브랜치 무관 전역이므로). `hints/` 의 나머지 추적 파일(vocab.json·계약서 — 2026-09-22
#   families.json 폐기 · O3)은 빌딩블럭이므로 **계속 동기화한다** — 디렉터리째 빼면 그것들이 다시 갈라진다(2026-08-20 선례 3건).
PATHS+=(':(exclude)hints/index.json' ':(exclude)HINTS.md')

# ── 분류표 원장 제외 ───────────────────────────────────────────────────────────────
#   원장은 append-only 이고 **양 브랜치가 각자 항목을 쌓는다**. 덮어쓰면 반대 브랜치가 승인한
#   분류 이력이 사라지고, 그러면 "이 교정이 어느 판정을 거쳤는가" 를 다음 사람이 알 수 없다.
#   수렴은 복사가 아니라 `layer_ledger.py merge`(entry_id 합집합)가 한다.
PATHS+=(':(exclude).claude/policies/branch_layer_ledger.json')

# ── 구조 검사: allowlist 와 제외 목록이 같은 경로를 가리키는가 ──────────────────────
#   git pathspec 은 positive 와 `:(exclude)` 가 같은 경로를 가리키면 **0건 매치**가 되어
#   `error: pathspec '<경로>' did not match any file(s) known to git` 로 죽는다. 그 메시지는
#   "파일이 없다"고 말하지만 실제 원인은 **두 목록이 싸운 것**이라, 사람이 파일을 열어봐도
#   왜 죽었는지 알 수 없다(2026-09-12 `HINTS.md` 실측 — 8월 allowlist 와 9월 제외가 충돌).
#   어느 쪽이 옳은지는 **사람이 정한다** — 도구가 한쪽을 고르면 의도가 조용히 뒤집힌다.
_CONTRADICT=""
for _p in "${PATHS[@]}"; do
    [ "${_p#:(exclude)}" = "$_p" ] || continue          # 제외 항목 자신은 건너뛴다
    for _q in "${PATHS[@]}"; do
        [ "$_q" = ":(exclude)${_p}" ] && _CONTRADICT="${_CONTRADICT}  ${_p}"$'\n'
    done
done
if [ -n "$_CONTRADICT" ]; then
    echo "[sync-branches] FAIL(PATHSPEC_CONTRADICTION): 같은 경로가 allowlist 와 제외 목록에 동시에 있습니다." >&2
    printf '%s' "$_CONTRADICT" >&2
    echo "[sync-branches]   git 은 이것을 '파일 없음'으로 보고하지만 원인은 두 목록의 충돌입니다." >&2
    echo "[sync-branches]   한쪽을 지우세요 — 동기화할 것이면 제외에서, 아니면 allowlist 에서." >&2
    exit 3
fi

# Resolve every destination-only tracked path before the first mutation. This is an exact mirror
# only for MIRROR_DIRS; topology outputs/configs and ignored work documents are intentionally not
# included. Source object lookup prevents a stale local file from laundering itself as authority.
#
# ★ 삭제 판정도 PATHS 의 :(exclude) 를 존중한다(2026-09-15 · plan_26091523 후속). 제외는 복사
#   소비자(checkout/diff)쪽에만 적용되고 이 루프는 미적용이었다 — 그래서 source 에 없는
#   branch_layer_ledger.json 을 single→multi 방향에서 삭제 staging 에 올렸다(실측). 제외된
#   경로는 브랜치별 내용을 각자 쌓는 자리라, 동기화가 지우면 반대 브랜치의 이력이 사라진다.
_EXCLUDE_GLOBS=()
for _p in "${PATHS[@]}"; do
    [ "${_p#:(exclude)}" != "$_p" ] && _EXCLUDE_GLOBS+=("${_p#:(exclude)}")
done
_is_sync_excluded() {
    local _path="$1" _g
    for _g in "${_EXCLUDE_GLOBS[@]}"; do
        case "$_path" in
            $_g|*/$_g) return 0 ;;   # '*.topology.md' 같은 basename 글롭은 임의 깊이에 적용
        esac
    done
    return 1
}
DELETE_PATHS=()
for mirror_dir in "${MIRROR_DIRS[@]}"; do
    while IFS= read -r -d '' dest_path; do
        [ -n "$dest_path" ] || continue
        _is_sync_excluded "$dest_path" && continue
        if ! git cat-file -e "$SRC_BRANCH:$dest_path" 2>/dev/null; then
            DELETE_PATHS+=("$dest_path")
        fi
    done < <(git ls-files -z -- "$mirror_dir")
done
# `docs/report/*` 는 삭제 판정에서 **영구히 빠진다**(2026-09-12 · plan_26091210 Step 0-a). 종전 주석은
# "이미 위에서 다룬다" 였는데, 그 '위'는 MIRROR_DIRS 였고 거기서 report 가 빠지면서 아래 빈 arm 이
# **유일한 삭제 차단막**이 됐다 — 이 arm 을 지우면 report 가 곧바로 DELETE_PATHS 로 들어간다.
# Mirror only skeleton names elsewhere under docs/; active plans and other generated documentation
# remain branch-local and cannot enter DELETE_PATHS.
while IFS= read -r -d '' dest_path; do
    case "$dest_path" in
        docs/report/*) ;;
        docs/*/example.md)
            if ! git cat-file -e "$SRC_BRANCH:$dest_path" 2>/dev/null; then
                DELETE_PATHS+=("$dest_path")
            fi
            ;;
    esac
done < <(git ls-files -z -- docs/)

# Relocation tombstones are source-absent by design. Preview/stage them only when the destination
# still tracks the exact historical path; unrelated destination scripts remain untouched.
for dest_path in "${ROOT_RELOCATION_TOMBSTONES[@]}"; do
    if git ls-files --error-unmatch -- "$dest_path" >/dev/null 2>&1 \
       && ! git cat-file -e "$SRC_BRANCH:$dest_path" 2>/dev/null; then
        DELETE_PATHS+=("$dest_path")
    fi
done

if [ "$SYNC_ACTION" = "dryrun" ]; then
    echo "[sync-branches] DRY-RUN  $SRC_BRANCH → $DST_BRANCH (working-dir 변경 안 함 — --apply 로 실행)"
    echo "[sync-branches] 동기화 대상(allowlist · 마지막 :(exclude) 항목들이 특화층·카탈로그·원장을 뺀다):"
    printf '  - %s\n' "${PATHS[@]}"
    echo "[sync-branches] 전파하지 않는 것:"
    echo "  ✗ *.topology.md          특화층 — 같은 경로에 브랜치별 내용(옮기면 두 브랜치가 다시 같아진다)"
    echo "  ✗ hints/index.json·HINTS.md  카탈로그 — 원격 태그에서 각 브랜치가 재파생한다"
    echo "  ✗ branch_layer_ledger.json   분류표 원장 — 양쪽이 각자 쌓고 merge 로 수렴한다"
    echo "[sync-branches] 정본과 현재 working-dir 의 차이(없으면 이미 동일):"
    git diff --stat "$SRC_BRANCH" -- "${PATHS[@]}" || true
    if [ "${#DELETE_PATHS[@]}" -gt 0 ]; then
        echo "[sync-branches] source에 없는 destination tracked path (apply 시 삭제 staging):"
        printf '  - %s\n' "${DELETE_PATHS[@]}"
    fi
    echo "[sync-branches] docs/report 합집합 수렴: 추가 ${#REPORT_ADD[@]}건 · 동일 skip ${REPORT_SKIP}건 · 충돌 0건"
    if [ "${#REPORT_ADD[@]}" -gt 0 ]; then
        printf '  + %s\n' "${REPORT_ADD[@]}"
    fi
    echo "[sync-branches]   (대상에만 있는 report 는 삭제 대상이 아닙니다 — MIRROR_DIRS 밖입니다.)"
    echo "[sync-branches] (위는 미리보기. 변경 사항을 사람이 확인 후 --apply)"
    exit 0
fi

# ── apply: 정본 콘텐츠를 working-dir 로 가져온다(커밋은 사람이) ──
#
# ⚠ 이 checkout 은 **이 스크립트 자신도 덮는다**(sync_branches.sh 가 PATHS 에 있다). 그런데 아래
#   relocation 검증은 bash 가 **시작 시 읽어둔 배열**을 쓰므로, 정본에서 relocation 표가 바뀐 회차에는
#   *디스크는 신버전 · 메모리는 구버전* 이 되어 검증이 엉뚱한 경로를 찾다 죽는다.
#   2026-08-20 실제 발생: hint_tag.py 를 hint-publisher 로 이관한 회차에서
#   "source replacement missing before tombstone scripts/hint_tag.py: <구경로>" 로 실패.
#   **처방**: 위 §pre-flight 의 self-consistency 가드가 **불일치면 시작 자체를 막는다**(2026-08-20).
#   그래서 이 지점에 도달했다면 메모리와 디스크는 이미 같은 버전이다.
#   (검증을 checkout 앞으로 옮기지 않는 이유는 그 검증이 *materialized* 바이트를 보기 때문이다 —
#    앞으로 옮기면 "복사가 실제로 제대로 내려앉았는가"라는 보장을 잃는다.)
echo "[sync-branches] APPLY  $SRC_BRANCH → $DST_BRANCH (working-dir 갱신)"
git checkout "$SRC_BRANCH" -- "${PATHS[@]}"
# Git records only the executable bit; shared-repository umasks can materialize 0775.
# Normalize canonical runner assets so production copies and review exports are exactly 0755.
for runner in arm_patch.sh debug-init.sh serve_runner.sh; do
    runner_path=".claude/skills/upstream-version-watch/assets/configs/$runner"
    [ ! -f "$runner_path" ] || chmod 0755 "$runner_path"
done

if [ "${#ROOT_RELOCATION_TOMBSTONES[@]}" -ne "${#ROOT_RELOCATION_REPLACEMENTS[@]}" ]; then
    echo "[sync-branches] FAIL: relocation tombstone/replacement cardinality drift." >&2
    exit 4
fi
# ── 2026-09-03 (F-1f · plan_26090222): git-대-git blob 대조 2건 제거 ──────────────
# 이 루프는 예전에 세 층을 대조했다: ⓐ 정본 tree blob ↔ 인덱스 blob ⓑ 워킹트리 blob ↔ 정본 blob
# ⓒ 파일시스템 모드 ↔ 기대 모드. 그런데 ⓐ·ⓑ 가 비교하는 네 값은 **모두 git 이 방금 스스로 쓴
# 것**이다 — 바로 위 `git checkout "$SRC_BRANCH" -- "${PATHS[@]}"` 가 인덱스와 워킹트리를 정본
# 트리에서 동시에 갱신했고, `set -euo pipefail` 이라 그 checkout 이 실패하면 여기 도달조차 못 한다.
# 즉 ⓐ·ⓑ 는 git 이 이미 든 바이트를 손으로 옮겨적어 자기 자신과 대조하는 **중복 무결성층**이었다.
#
# ★ 그러나 ⓐ 에는 대조와 무관한 **진짜 불변식**이 하나 얹혀 있었다: "checkout 이 이 replacement
#   경로를 정말 덮었는가". 경로가 allowlist 밖이면 인덱스는 옛 blob 을 든 채 남고 ⓐ 가 그것을
#   잡았다. 그 불변식은 해시 대조 없이 **직접** 말하는 편이 정확하고 싸다 — 아래 커버리지 가드가
#   그것이며, 변형 전에 판정하므로 검출 시점도 앞당겨진다.
# KEEP: 존재 검사(정본에 replacement 가 있는가) · 모드 검사(파일시스템 모드는 git 이 exec 비트만
#       들므로 중복이 아니다).
for i in "${!ROOT_RELOCATION_REPLACEMENTS[@]}"; do
    replacement="${ROOT_RELOCATION_REPLACEMENTS[$i]}"
    tombstone="${ROOT_RELOCATION_TOMBSTONES[$i]}"
    # 커버리지: replacement 는 위 checkout 의 pathspec(PATHS) 에 반드시 덮여야 한다.
    #   ALLOWLIST 가 디렉터리 단위라 접두 일치로 판정한다(파일 열거가 아니다).
    covered=0
    for covering_path in "${PATHS[@]}"; do
        case "$replacement" in
            "$covering_path"|"$covering_path"/*) covered=1; break ;;
        esac
    done
    if [ "$covered" != 1 ]; then
        echo "[sync-branches] FAIL: relocation replacement is outside the checkout allowlist — the index would keep its stale blob: $replacement" >&2
        exit 4
    fi
    source_meta="$(git ls-tree "$SRC_BRANCH" -- "$replacement")"
    if [ -z "$source_meta" ]; then
        echo "[sync-branches] FAIL: source replacement missing before tombstone $tombstone: $replacement" >&2
        exit 4
    fi
    source_mode="${source_meta%% *}"
    case "$source_mode" in
        100755) expected_fs_mode=755 ;;
        100644) expected_fs_mode=644 ;;
        *) echo "[sync-branches] FAIL: unsupported replacement mode $source_mode: $replacement" >&2; exit 4 ;;
    esac
    chmod "$expected_fs_mode" "$replacement"
    materialized_mode="$(stat -c '%a' -- "$replacement")"
    if [ "$materialized_mode" != "$expected_fs_mode" ]; then
        echo "[sync-branches] FAIL: materialized replacement mode mismatch before tombstone $tombstone: $replacement (got $materialized_mode, want $expected_fs_mode)" >&2
        exit 4
    fi
done
echo "[sync-branches] relocation replacements verified: allowlist coverage → canonical presence → materialized mode PASS"

# Deletions are deliberately last: no historical fallback disappears until every relocated owner
# replacement above has passed canonical byte and exact-mode validation.
if [ "${#DELETE_PATHS[@]}" -gt 0 ]; then
    git rm --ignore-unmatch -- "${DELETE_PATHS[@]}"
fi
echo "[sync-branches] 완료 — 공유 빌딩블럭을 working-dir 에 반영했습니다(스테이징됨)."
echo "[sync-branches] 다음(사람): 변경 검토 후 직접 커밋하세요. 예:"
echo "[sync-branches]   git status && git diff --cached"
echo "[sync-branches]   git commit -m 'sync: 공유 빌딩블럭 main→$DST_BRANCH'"
echo "[sync-branches] (이 스크립트는 자동 커밋하지 않습니다 — HITL.)"
