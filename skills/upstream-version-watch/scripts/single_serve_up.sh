#!/bin/bash
# single_serve_up.sh — **단일노드 정규 기동 진입점** (plan_26090419 P1 · 2026-09-04)
#
# 왜 있나: single 에는 teardown(`single_serve_down.sh`)만 있고 **기동 경로가 없었다.** 현행은
#   README §B-3 의 `docker compose up` 을 사람이 직접 치는 것인데, 그러면 **예산 선언과 워치독
#   무장이 통째로 빠진다** — 즉 무보호 기동이다. 그 상태로 58 GiB 급 로드를 하면 ETA 워치독이
#   정상 로드를 사살한 계보(2026-08-01 3/3 · 2026-08-14 2회)로 곧장 돌아간다.
#   `workflow.md` §막힘 3분류로는 **침묵 누락**(가드가 막은 것이 아니라 배선이 없었다)이며,
#   처방은 우회가 아니라 **경로를 만드는 것**이다(D3).
#
# ★ 순서가 곧 판정 기준이다: 예산 선언 → **그 다음** 컨테이너 up.
#   사후 선언은 무의미하다 — 로드 골짜기는 이미 지나갔다(multinode_serve_smoke 와 같은 규약).
#
# ★ 입력은 전부 **파생**한다(손저작 ✗). weights/kv/tp 는 `check_smoke_model.py --emit-gate-params`
#   가 내는 BUDGET_PARAMS 한 곳에서 온다. 같은 값을 두 곳에서 읽으면 반드시 갈린다.
#
# ★ **침묵 skip 금지.** 각 단계는 DONE / SKIPPED(사유) / FAIL 중 하나를 반드시 출력한다.
#   그리고 **부분 상태를 남기지 않는다** — 어느 단계든 실패하면 teardown 으로 되돌린다.
#   반쯤 올라간 서빙은 다음 기동의 차단 사유가 되고, 남은 예산 선언은 다음 로드를 *남의 바닥*으로
#   무장시킨다(그것이 down 이 5단계를 갖는 이유와 같다).
#
# 7단계:
#   1) 통로·전제        — compose · envfile · 루트 .env · config yaml
#      (그라운딩 백스톱 — 캠페인 안에서만 · 어떤 상태도 만들기 전 · 2026-10-01 이동)
#   2) 모델 + RAM 게이트 — check_smoke_model(로드-전 게이트) · BUDGET_PARAMS 파생
#   3) 예산 선언        — declare-budget (**로드 개시 전**) + 모델 몫 share declare(워치독 귀속 · plan_26120919 B2)
#   4) 블랙박스 세션    — serve_start 이벤트
#   5) compose up       — 두 env-file(루트 .env 는 마운트 변수 · config env 는 서빙 변수)
#   6) 예산 갱신 루프   — TTL 만료로 선언이 사라지는 것을 막는다
#   7) health 대기      — READY_MAX 내 200
#
# 사용:
#   bash single_serve_up.sh <config_name> [--dry-run] [--node-id <slug>] [--session-id <id>]
#        [--ready-max <초>] [--ttl-s <초>] [--expected-load-s <초>] [--no-renew-loop]
#        [--overhead-mib <n>] [--label <text>] [--build-method docker|native]
#        [--concurrent-cell <cell>]   # 동시 셀 모델: gmu 를 셀 몫에서 파생해 serve-time 으로 얹는다(3c · Docker 전용)
#        [--campaign-cell <cell>]     # 캠페인 셀 안의 기동: 입력 영수증(campaign_init --identity-op receipt)을 로드 전에
#                                     #   건다 — 같은 입력이 이미 FAIL 했으면 exit 4 로 멈춘다(plan_26120919 §5 · Docker 전용)
#   bash single_serve_up.sh <config_name> --build-method native --prepared-venv <prep/venv> --overhead-mib <n>
#        [--replace-native-run <old-id> --resource-request-id <approved-request>]
#   bash single_serve_up.sh <config_name> --prepare-venv <empty-owned-dir>
#        --staged-wheelhouse <dir> --uv <path> --expected-image-node <main|sub>
# 종료코드의 의미는 rules/codes.tsv의 single_serve_up.sh 행을 참조한다.
set -uo pipefail

TAG="[single-up]"
NOW_ISO(){ date -u +%FT%TZ; }
# Supply the protected keeper with the current blackbox record timestamp.
if [[ "${1:-}" == --native-recorded-utc && "$#" == 1 ]]; then
  NOW_ISO || exit 1
  exit 0
fi
CONFIG="${1:-}"
[ -n "$CONFIG" ] || { echo "$TAG FAIL: 사용: single_serve_up.sh <config_name> [--dry-run] …" >&2; exit 3; }
shift

DRY=0; EXPLICIT_NODE_ID=""; SESSION_ID=""; RENEW=1; LABEL=""; BUILD_METHOD=""
# READY_MAX 기본 600 = 2026-08-15 실측(대형 MoE 로드가 그 안에 든다). 넘기면 타임아웃이 정직한
# 판정이며, 더 큰 모델은 호출부가 **명시**해서 늘린다(조용히 무한 대기하지 않는다).
READY_MAX=600
TTL_S=""            # 미지정이면 blackbox_session(단일 소유자)의 기본값을 쓴다(G-B2)
EXPECTED_LOAD_S=""
OVERHEAD_MIB=""
HOST_RESIDENT_MIB=""; HOST_RESIDENT_SOURCE=""
VRAM_GUARD_MIB=""; VRAM_GUARD_SOURCE=""
SERVE_OPTION=""
PREPARED_VENV=""; REPLACE_NATIVE_RUN=""; RESOURCE_REQUEST_ID=""
CONCURRENT_CELL=""
CAMPAIGN_CELL=""
while [ $# -gt 0 ]; do
  case "$1" in
    --build-method)
      if [[ -n "$BUILD_METHOD" || -z "${2:-}" || "$2" == --* ]]; then
        echo "$TAG FAIL: --build-method requires one value, docker or native" >&2
        exit 2
      fi
      BUILD_METHOD="$2"; shift 2; continue ;;
    --prepare-venv)
      if [ -n "$SERVE_OPTION" ] || [[ -n "$BUILD_METHOD" && "$BUILD_METHOD" != native ]]; then
        echo "$TAG FAIL: --prepare-venv is a separate Native operation" >&2
        exit 2
      fi
      BUILD_METHOD=native
      break ;;
    --prepared-venv|--replace-native-run|--resource-request-id)
      [[ -n "${2:-}" && "$2" != --* ]] || { echo "$TAG FAIL: $1 requires a value" >&2; exit 2; }
      case "$1" in
        --prepared-venv) [ -z "$PREPARED_VENV" ] || exit 2; PREPARED_VENV="$2" ;;
        --replace-native-run) [ -z "$REPLACE_NATIVE_RUN" ] || exit 2; REPLACE_NATIVE_RUN="$2" ;;
        --resource-request-id) [ -z "$RESOURCE_REQUEST_ID" ] || exit 2; RESOURCE_REQUEST_ID="$2" ;;
      esac
      shift 2 ;;
    --dry-run)          DRY=1; shift ;;
    --node-id)          EXPLICIT_NODE_ID="${2:-}"; shift 2 ;;
    --session-id)       SESSION_ID="${2:-}"; shift 2 ;;
    --ready-max)        READY_MAX="${2:-}"; shift 2 ;;
    --ttl-s)            TTL_S="${2:-}"; shift 2 ;;
    --expected-load-s)  EXPECTED_LOAD_S="${2:-}"; shift 2 ;;
    --overhead-mib)     OVERHEAD_MIB="${2:-}"; shift 2 ;;
    --host-resident-mib) HOST_RESIDENT_MIB="${2:-}"; shift 2 ;;
    --host-resident-source) HOST_RESIDENT_SOURCE="${2:-}"; shift 2 ;;
    --vram-guard-mib) VRAM_GUARD_MIB="${2:-}"; shift 2 ;;
    --vram-guard-source) VRAM_GUARD_SOURCE="${2:-}"; shift 2 ;;
    --no-renew-loop)    RENEW=0; shift ;;
    --label)            LABEL="${2:-}"; shift 2 ;;
    --concurrent-cell)
      [[ -z "$CONCURRENT_CELL" && -n "${2:-}" && "$2" != --* ]] || { echo "$TAG FAIL: --concurrent-cell requires one cell id" >&2; exit 2; }
      CONCURRENT_CELL="$2"; shift 2 ;;
    --campaign-cell)
      [[ -z "$CAMPAIGN_CELL" && -n "${2:-}" && "$2" != --* ]] || { echo "$TAG FAIL: --campaign-cell requires one cell id" >&2; exit 2; }
      CAMPAIGN_CELL="$2"; shift 2 ;;
    *) echo "$TAG FAIL: 알 수 없는 인자: $1" >&2; exit 3 ;;
  esac
  SERVE_OPTION=1
done

SDIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$SDIR/../../.." && pwd)"
cd "$REPO" || exit 3

METHOD="$(bash "$REPO/skills/terraforming_node/scripts/scan_node.sh" \
  --resolve-build-method --repo "$REPO" --topology single ${BUILD_METHOD:+--build-method "$BUILD_METHOD"})" || exit 2
prepare_venv() (
  prep_error() { echo "$TAG FAIL: $*" >&2; exit 2; }
  prep_failure() { echo "$TAG FAIL: $*" >&2; exit 1; }
  local scratch="${1:-}" stage="" uv="" image_node="" image generated_utc
  local accept="$SDIR/../references/native_wheelhouse_accept.json"
  local verifier="$SDIR/../rust/runtime/target/release/native_wheelhouse" magic=''
  local usage="use --prepare-venv DIR --staged-wheelhouse DIR --uv PATH --expected-image-node main|sub"
  [ "$#" -gt 0 ] || prep_error "$usage"
  shift
  while [ "$#" -gt 0 ]; do
    [[ -n "${2:-}" && "$2" != --* ]] || prep_error "$usage"
    case "$1" in
      --staged-wheelhouse) [ -z "$stage" ] || prep_error "duplicate $1"; stage="$2" ;;
      --uv) [ -z "$uv" ] || prep_error "duplicate $1"; uv="$2" ;;
      --expected-image-node) [ -z "$image_node" ] || prep_error "duplicate $1"; image_node="$2" ;;
      *) prep_error "$usage" ;;
    esac
    shift 2
  done
  [[ "$CONFIG" =~ ^[A-Za-z0-9_][A-Za-z0-9_.-]*$ && "$image_node" =~ ^(main|sub)$ ]] || prep_error "$usage"
  [[ "$scratch" = /* && -d "$scratch" && -O "$scratch" &&
     "$scratch" = "$(realpath -e -- "$scratch")" ]] ||
    prep_error "provide an existing canonical directory you own"
  [[ "$stage" = /* && -d "$stage/wheelhouse" && -f "$stage/closure.json" &&
     -f "$stage/requirements-closure.txt" ]] || prep_error "an approved local stage is required"
  stage="$(realpath -e -- "$stage")" || prep_error "cannot resolve the stage"
  [[ "$scratch/" != "$stage/"* ]] || prep_error "the preparation directory must be outside the stage"
  [[ "$uv" = /* && -f "$uv" && -x "$uv" ]] || prep_error "provide the provisioner-approved absolute path to uv"
  [[ -f "$accept" && -r "$accept" ]] || prep_failure "approved wheelhouse acceptance is unavailable"
  [[ -f "$verifier" && -x "$verifier" ]] || prep_failure "installed Native wheelhouse verifier is unavailable"
  IFS= read -r -N 4 magic < "$verifier" ||
    prep_failure "cannot read the installed Native wheelhouse verifier"
  [[ "$magic" = $'\177ELF' ]] || prep_failure "installed Native wheelhouse verifier is not an ELF"
  image="$(grep '^IMAGE_TAG=' "output/single/envs/.env.$CONFIG" 2>/dev/null)"
  image="${image#IMAGE_TAG=}"
  [[ "$image" =~ ^[A-Za-z0-9][A-Za-z0-9._:/-]*$ ]] ||
    prep_error "the materialized config must contain one IMAGE_TAG for stage provenance"

  exec 9<"$scratch" || prep_failure "cannot open the preparation directory"
  flock -n 9 || prep_failure "the preparation directory is locked"
  shopt -s nullglob dotglob
  cd -P -- "$scratch" || prep_failure "cannot enter the preparation directory"
  local -a contents=(*)
  [ "${#contents[@]}" -eq 0 ] || prep_error "the preparation directory must be empty"
  umask 077
  generated_utc="$(NOW_ISO)" || prep_failure "cannot capture the verification record time"
  TMPDIR="$scratch" "$verifier" verify \
    --wheelhouse-dir "$stage" --venv "$scratch/venv" --out-json "$scratch/wheelhouse-verify.json" \
    --generated-utc "$generated_utc" --accept-file "$accept" --uv "$uv" \
    --expected-image-tag "$image" --expected-image-node "$image_node" ||
    prep_failure "staged wheelhouse verification failed"
  [[ -f venv/bin/vllm && -x venv/bin/vllm && ! -L venv/bin/vllm &&
     -f wheelhouse-verify.json && -s wheelhouse-verify.json && ! -L wheelhouse-verify.json ]] ||
    prep_failure "a verified vLLM entrypoint and preparation record are required"
  echo "$TAG PREPARED venv=$scratch/venv verify=$scratch/wheelhouse-verify.json"
)

NATIVE_ACTIVE="$REPO/runtime/native-serving/single/active.json"
case "$METHOD" in
  docker)
    if [ "${1:-}" = --prepare-venv ]; then
      echo "$TAG FAIL: --prepare-venv requires Native" >&2
      exit 2
    fi
    if [[ -n "$PREPARED_VENV$REPLACE_NATIVE_RUN$RESOURCE_REQUEST_ID" || -e "$NATIVE_ACTIVE" || -L "$NATIVE_ACTIVE" ]]; then
      echo "$TAG FAIL: Native options or a recorded Native run prevent Docker startup" >&2
      exit 2
    fi ;;
  native)
    if [ ! -x "$REPO/runtime/native/native_runtime" ]; then
      echo "$TAG FAIL: use the absolute Terraforming owner-private Native entrypoint" >&2
      exit 2
    fi
    "$REPO/runtime/native/native_runtime" check || exit 1
    if [ "${1:-}" = --prepare-venv ]; then
      shift
      prepare_venv "$@"
      exit $?
    fi
    if [[ -z "$PREPARED_VENV" || -z "$OVERHEAD_MIB" || -n "$SESSION_ID$LABEL$CONCURRENT_CELL$CAMPAIGN_CELL" || "$RENEW" != 1 || "$DRY" != 0 ]]; then
      echo "$TAG FAIL: Native serving requires --prepared-venv and --overhead-mib and owns its run ID and renewal (--concurrent-cell/--campaign-cell are Docker only)" >&2
      exit 2
    fi
    exec bash "$SDIR/native_single_serve.sh" up "$REPO" "$CONFIG" "$PREPARED_VENV" "$EXPLICIT_NODE_ID" \
      "$TTL_S" "$OVERHEAD_MIB" "$READY_MAX" "$EXPECTED_LOAD_S" "$REPLACE_NATIVE_RUN" "$RESOURCE_REQUEST_ID" ;;
  *) echo "$TAG FAIL: Terraforming resolver did not return docker or native." >&2; exit 2 ;;
esac

# ── 1/7 통로·전제 (single 고정 — 브랜치로 추론하지 않는다) ───────────────────────────
COMPOSE="output/single/docker-compose.yaml"
EF="output/single/envs/.env.${CONFIG}"
EF_ROOT="output/single/.env"
CFGYAML="output/single/configs/${CONFIG}.yaml"
for f in "$COMPOSE" "$EF" "$CFGYAML"; do
  [ -f "$f" ] || { echo "$TAG 1/7 통로·전제      : FAIL — $f 없음" >&2; exit 3; }
done
# 루트 .env 는 compose 의 마운트 변수(${NAS_MODEL_PATH} 등)를 채운다. 없으면 compose 기본값으로
# 조용히 폴백해 **다른 경로를 마운트한 채 뜬다** — 기동에서는 그것이 down 보다 위험하므로 거부한다.
[ -f "$EF_ROOT" ] || { echo "$TAG 1/7 통로·전제      : FAIL — $EF_ROOT 부재. 마운트 변수가 compose 기본값으로 조용히 폴백한다(render_dockerfile.sh --materialize-env 선행)." >&2; exit 3; }

val(){ grep -E "^$1=" "$EF" | head -1 | cut -d= -f2-; }
CNAME="$(val CONTAINER_NAME)"; [ -n "$CNAME" ] || CNAME="vllm-serve-container"
PORT="$(val SERVING_PORT)"
[ -n "$PORT" ] || { echo "$TAG 1/7 통로·전제      : FAIL — $EF 에 SERVING_PORT 없음" >&2; exit 3; }
IMAGE_TAG="$(val IMAGE_TAG)"
ENVFILES=(--env-file "$EF_ROOT" --env-file "$EF")
# ── manifest ↔ materialize 산출물 정합 (2026-09-04 · 실패 1건이 만든 검사) ────────────
#   `output/<topo>/.env` 는 manifest 에서 **파생**되는데, manifest 가 바뀌어도 아무도 재생성을
#   요구하지 않는다. 2026-09-03 에 harmony 토크나이저가 NAS 정본으로 옮겨졌을 때 multi 의 .env 만
#   재생성되고 single 은 옛 로컬 경로를 든 채 남았다 → compose 가 없는 경로를 마운트 소스로 잡고
#   docker 가 **그 자리에 빈 디렉터리를 만들어** 컨테이너는 떴다가 6분 뒤 vocab 부재로 죽었다.
#   침묵 분기다: 권위(manifest)와 파생물이 갈라졌는데 묻는 사람이 없었다.
#   `staleness_gate.py` 는 HW·네트워크·attestation 만 본다 — 이 축은 그 바깥이다.
#   ★ 로드 **전에** 판정한다. 6분 뒤에 아는 것과 6초 만에 아는 것의 차이가 이 검사의 전부다.
#   판정은 .env 를 만드는 렌더러가 한다(파생 규칙 — 빈 값=부재·폴백 — 의 단일 소유). 이 스크립트가 manifest 를 다시
#   읽으면 그 규칙과 갈린다(2026-12-09 camp-26120915 서브: `quant_model_path: ''` 를 두 글자로 읽어 정상 .env 를 막았다).
_drift=0
bash skills/upstream-version-watch/scripts/render_dockerfile.sh --materialize-env --check \
  --topology single --manifest output/single/manifest.yaml >&2 || _drift=1
if [ "$_drift" = "1" ]; then
  echo "$TAG 1/7 통로·전제      : FAIL — $EF_ROOT 가 manifest 파생값과 갈렸다(위 env drift)" >&2
  echo "$TAG     재생성: bash skills/upstream-version-watch/scripts/render_dockerfile.sh \\" >&2
  echo "$TAG               --materialize-env --topology single --manifest output/single/manifest.yaml" >&2
  exit 3
fi
echo "$TAG 1/7 통로·전제      : DONE (container=$CNAME port=$PORT image=${IMAGE_TAG:-<compose 기본값>} · manifest 정합 ✓)"

# 블랙박스 도구 경로 — 메인/서브가 다르다(single_serve_down.sh 와 같은 해소기).
_bb_dir() {
  local c
  for c in "$REPO/runtime/node_blackbox" \
           "$REPO/skills/terraforming_node/scripts/node_blackbox"; do
    [ -d "$c" ] && { printf '%s' "$c"; return 0; }
  done
  return 1
}
BB_DIR="$(_bb_dir)" || { echo "$TAG FAIL: node_blackbox 도구 디렉터리 부재" >&2; exit 3; }
NODE_ID="$(bash "$BB_DIR/node_identity.sh" --resolve --repo "$REPO" ${EXPLICIT_NODE_ID:+--node-id "$EXPLICIT_NODE_ID"})" || {
  echo "$TAG FAIL: node_id 미해소 — 예산·세션 디렉터리를 정할 수 없다(fail-loud)." >&2; exit 2; }
NODE_DIR="$REPO/docs/logs/$NODE_ID"
SESSION_SH="$BB_DIR/blackbox_session.sh"  # Rust 런처
# TTL 기본값은 **단일 소유자**(blackbox_session)에게 묻는다 — 여기에 7200 을 다시 적지 않는다(G-B2).
if [ -z "$TTL_S" ]; then
  TTL_S="$(bash "$SESSION_SH" --node-dir "$NODE_DIR" budget-defaults --field ttl_s 2>/dev/null || echo)"
  case "$TTL_S" in ''|*[!0-9]*)
    echo "$TAG FAIL: 예산 TTL 기본값을 blackbox_session 에서 읽지 못했다 — 숫자를 여기 다시 적지 않는다" >&2
    exit 2;;
  esac
fi
RENEW_SH="$BB_DIR/budget_renew_loop.sh"

# 실패 시 되돌린다 — 반쯤 올라간 상태를 남기지 않는다.
CLEANUP_NEEDED=0
rollback(){
  [ "$CLEANUP_NEEDED" = "1" ] || return 0
  echo "$TAG ↩ 되돌리기: single_serve_down.sh 로 부분 상태를 정리한다" >&2
  ( source "$SDIR/single_serve_down.sh" "$CONFIG" ${EXPLICIT_NODE_ID:+--node-id "$EXPLICIT_NODE_ID"} ) >&2 || true
}

# ── 그라운딩 진입 백스톱 (2026-09-08 · policy:LIBRARY_GROUNDING_FAIL_CLOSED C2) ──────────────
# 왜 있나: 도서관은 구축돼 있었고 **활용이 0** 이었다 — 절차가 권고문뿐이라 실행자도 게이트도
# 없었고, 사용자는 그것을 사고로 판정했다. 벤치 스킬의 "외부검색을 실제로 수행했는가" 불변식과
# 같은 계통으로, 서빙 진입에 백스톱을 둔다. 캠페인 밖(ACTIVE=_bootstrap)이면 writer 가 스스로
# no-op 이므로 평시 서빙은 영향이 없다. 사서가 **못 찾은 것**은 통과다(정직한 공백은 기재 후
# 진행) — 거절만 차단이다.
# ★ 2026-10-01(plan_26100113 F6 · 서브 testlog_26100111 §7-4): 이 검사는 종전 3/7 예산 선언·4/7 세션
#   시작 **뒤**에 있었고 STOP 이 rollback 없이 exit 4 를 냈다 — 선언과 열린 세션이 남아 다음 시도가 세션 2개를
#   만들고, 롤백 down 이 5/5 에서 실패했다(서브 실측). 이 스크립트의 계약("부분 상태를 남기지 않는다")을
#   지키는 가장 단순한 자리는 **아무 상태도 만들기 전**이다. 그래서 2/7 앞으로 옮긴다(이 자리에선 되돌릴 것이 없다).
_CI="$REPO/skills/terraforming_node/scripts/campaign_init.sh"
if [ "$DRY" = 1 ]; then
  echo "$TAG (dry-run) 그라운딩 백스톱은 실기동에만 건다 — 예행은 막지 않는다"
elif [ -f "$_CI" ]; then
  if ! bash "$_CI" --grounding-check; then
    echo "$TAG STOP: 그라운딩 기록 없이 서빙에 진입하지 않는다(policy:LIBRARY_GROUNDING_FAIL_CLOSED)." >&2
    echo "$TAG   → bash $_CI --ground --utc <UTC> 로 사서에게 먼저 물어라." >&2
    echo "$TAG   → 사서가 못 찾으면 그 사실이 기록에 남고 그대로 통과한다(공백은 차단이 아니다)." >&2
    echo "$TAG   (이 검사는 예산 선언·세션 시작 전에 선다 — 남긴 상태 0)" >&2
    exit 4
  fi
else
  echo "$TAG ⚠ campaigns writer 부재($_CI) — 그라운딩 백스톱이 돌지 않았다(침묵 누락 ✗)." >&2
fi

# ── 입력 영수증 게이트 (plan_26120919 §2 입력 영수증 · §5 "같은 영수증 키로 serve 요청 → 거절") ─────────────────
#   셀 문맥(--campaign-cell, 또는 동시 셀 --concurrent-cell)이 있을 때만 건다. 키 파생은 campaign_init 한 자리가
#   소유한다(--receipt-serve 가 이 트리플렛 yaml·env·패치·이미지 digest·이 런처의 git oid·노드에서 같은 튜플을 만든다) —
#   여기서는 묻기만 한다. 같은 입력이 이미 FAIL 했으면 거절이 곧 판정이며, 그라운딩 백스톱처럼 **아무 상태도 만들기 전**
#   이라 되돌릴 것이 없다. 해제는 빠진 입력 선언 + invalidate 또는 사람 승인 재개다(campaign_init 이 사유에 적는다).
#   캠페인 밖(ACTIVE=_bootstrap)이면 writer 가 no-op 이라 평시 서빙은 그대로다.
RECEIPT_CELL="${CAMPAIGN_CELL:-$CONCURRENT_CELL}"
if [ -n "$RECEIPT_CELL" ] && [ "$DRY" != 1 ]; then
  _receipt_out="$(bash "$_CI" --identity "$RECEIPT_CELL" --identity-op receipt --receipt-serve "$CFGYAML" \
    --receipt-harness skills/upstream-version-watch/scripts/single_serve_up.sh --utc "$(NOW_ISO)" 2>&1)"
  _receipt_rc=$?
  printf '%s\n' "$_receipt_out" | sed "s/^/$TAG 영수증: /"
  if [ "$_receipt_rc" != 0 ]; then
    echo "$TAG STOP: 입력 영수증 거절(셀 $RECEIPT_CELL · rc=$_receipt_rc) — 로드 전에 멈춘다(남긴 상태 0)." >&2
    exit 4
  fi
fi

# ── 실패 시 엔진 로그 보존 (2026-10-01 · plan_26100113 F8) ──────────────────────────────────
#   종전 실패 경로는 `docker logs | tail -20` 을 화면에 찍고 곧바로 rollback(= down · 컨테이너 삭제)했다.
#   vLLM 의 마지막 줄은 대개 `Engine core initialization failed. See root cause above.` 이고 **근본원인은 그
#   "above" 에 있다** — 20줄 밖으로 밀린 원인은 down 과 함께 사라져, 재기동으로 재현해야 했다(2026-10-01 Granite
#   KV 거부 실측). 멀티는 같은 결함을 2026-09-06 에 `_save_serve_logs` 로 이미 고쳤다 — 같은 자리(benchlog/
#   serve_fail_<cfg>)·같은 규칙(전량 보존 + 화면엔 넓은 꼬리)으로 맞춘다. rollback **전에** 부른다.
_save_serve_logs() {   # $1=사유 태그
  local dir="$REPO/output/single/benchlog/serve_fail_${CONFIG}"
  local f="$dir/engine_$1_$(date -u +%Y%m%dT%H%M%SZ).log"
  if mkdir -p "$dir" 2>/dev/null && docker logs "$CNAME" > "$f" 2>&1; then
    echo "$TAG     엔진 로그 전량 보존 → $f ($(wc -l < "$f") 줄 · teardown 을 견딘다)" >&2
  else
    echo "$TAG     ⚠ 엔진 로그 보존 실패($f) — 아래 꼬리만 남는다" >&2
  fi
  echo "$TAG     ── 엔진 로그 꼬리 40줄(사인 후보 · 진행 막대 제외) ──" >&2
  docker logs "$CNAME" 2>&1 | grep -vE "Capturing CUDA graphs|it/s\]$" | tail -40 | sed "s/^/$TAG     /" >&2 || true
}

# ── 2/7 모델 + 로드-전 RAM 게이트 + 예산 입력 파생 ──────────────────────────────────
GATE_OUT="$("$SDIR/check_smoke_model.sh" "$CONFIG" --topology single --emit-gate-params 2>&1)"
GATE_RC=$?
printf '%s\n' "$GATE_OUT" | sed "s/^/$TAG     /"
if [ "$GATE_RC" != "0" ]; then
  echo "$TAG 2/7 모델·RAM 게이트 : FAIL — 로드-전 게이트 거부(rc=$GATE_RC). 잔존 컨테이너·페이지캐시 정리 후 재시도." >&2
  exit 4
fi
BP="$(printf '%s\n' "$GATE_OUT" | grep -o 'BUDGET_PARAMS .*' | head -1)"
CKPT_MIB="$(printf '%s' "$BP" | sed -n 's/.*ckpt_mib=\([0-9]*\).*/\1/p')"
TP="$(printf '%s' "$BP" | sed -n 's/.*tp=\([0-9]*\).*/\1/p')"
KV_MIB="$(printf '%s' "$BP" | sed -n 's/.*kv_mib=\([0-9a-z]*\).*/\1/p')"
if [ -z "$CKPT_MIB" ] || [ -z "$TP" ] || [ "$KV_MIB" = "none" ] || [ -z "$KV_MIB" ]; then
  # KV 절대클램프 미선언이면 **예산 선언 자체가 불가**하다(설계 의도 — policy:KV_ABSOLUTE_CLAMP_PORTABILITY).
  echo "$TAG 2/7 모델·RAM 게이트 : FAIL — 예산 입력을 파생하지 못했다(BUDGET_PARAMS='$BP'). config 의 kv-cache-memory-bytes 를 확인하라." >&2
  exit 3
fi
# ── PLE mmap 보정(2026-09-11 · plan_26091108 R2 · 정본 주석은 multinode_serve_smoke.sh) ──
#   weights 는 "이 노드에 **상주할** 바이트" 다. 셀 env 가 mmap 을 선언했고 크기를 파생했을
#   때에만 덜어낸다 — 둘 중 하나라도 없으면 보정 0(= 현행 동작)이고, 그 사실을 침묵시키지 않는다.
PLE_MIB="$(printf '%s' "$BP" | sed -n 's/.*ple_mib=\([0-9]*\).*/\1/p')"
PLE_MODE_ON=0
if [ -f "$EF" ] && grep -qE '^VLLM_PLE_MMAP=1[[:space:]]*$' "$EF" 2>/dev/null; then PLE_MODE_ON=1; fi
RESIDENT_CKPT_MIB="$CKPT_MIB"; PLE_NOTE="ple=resident"
if [ "$PLE_MODE_ON" = "1" ]; then
  if [ -n "$PLE_MIB" ] && [ "$PLE_MIB" -gt 0 ] 2>/dev/null; then
    RESIDENT_CKPT_MIB=$(( CKPT_MIB - PLE_MIB ))
    PLE_NOTE="ple=mmap(−${PLE_MIB}MiB · index 파생)"
  else
    PLE_NOTE="ple=mmap선언·크기미상(보정 0)"
    echo "$TAG     ⚠ VLLM_PLE_MMAP=1 인데 ple_mib 를 파생하지 못했다(값='$PLE_MIB') — 보정 없이 진행한다." >&2
  fi
fi
WEIGHTS_MIB=$(( RESIDENT_CKPT_MIB / TP ))
MEM_TOTAL_MIB="$(awk '/MemTotal/{print int($2/1024)}' /proc/meminfo)"
echo "$TAG 2/7 모델·RAM 게이트 : DONE (상주 ckpt=${RESIDENT_CKPT_MIB}MiB ÷ tp=${TP} → weights=${WEIGHTS_MIB}MiB · ${PLE_NOTE} · kv=${KV_MIB}MiB · mem_total=${MEM_TOTAL_MIB}MiB)"

PROFILE="$(printf '%s\n' "$GATE_OUT" | sed -n 's/^HOST_ENV_PROFILE=//p')"
case "$PROFILE" in
  unified)
    [[ -z "$HOST_RESIDENT_MIB$HOST_RESIDENT_SOURCE$VRAM_GUARD_MIB$VRAM_GUARD_SOURCE" ]] || exit 2 ;;
  linux_discrete|wsl_discrete)
    if [[ ! "$CONFIG" =~ ^[A-Za-z0-9_][A-Za-z0-9_.-]*$ || ! "$VRAM_GUARD_MIB" =~ ^[1-9][0-9]*$ || ! "$VRAM_GUARD_SOURCE" =~ ^[A-Za-z0-9_.-]+$ || -n "$CONCURRENT_CELL" ]]; then
      echo "$TAG STOP: discrete serving needs --vram-guard-mib and --vram-guard-source, without a unified concurrent cell" >&2
      exit 2
    fi ;;
  *) echo "$TAG STOP: missing or ambiguous scan profile" >&2; exit 2 ;;
esac
if [[ "$PROFILE" == linux_discrete ]]; then
  echo "$TAG 3/7 RAM budget N/A (linux_discrete)"
  RENEW=0
  CLEANUP_NEEDED=1
else
# ── 3/7 서빙 예산 선언 (로드 개시 **전**) ───────────────────────────────────────────
DECL_ARGS=(--node-dir "$NODE_DIR" declare-budget --mem-total-mib "$MEM_TOTAL_MIB"
           --ttl-s "$TTL_S" --label "${LABEL:-serve-$CONFIG}" --now "$(NOW_ISO)")
PF_COMPONENTS=(--weights-mib "$WEIGHTS_MIB" --kv-mib "$KV_MIB" --overhead-mib "$OVERHEAD_MIB" --manifest output/single/manifest.yaml)
if [[ "$PROFILE" == wsl_discrete ]]; then
  if [[ ! "$HOST_RESIDENT_MIB" =~ ^[1-9][0-9]*$ || ! "$HOST_RESIDENT_SOURCE" =~ ^[A-Za-z0-9_.-]+$ || -n "$OVERHEAD_MIB" ]]; then
    echo "$TAG STOP: WSL requires --host-resident-mib and --host-resident-source, excluding GPU weights and KV" >&2
    exit 2
  fi
  DECL_ARGS+=(--host-resident-mib "$HOST_RESIDENT_MIB" --host-resident-source "$HOST_RESIDENT_SOURCE" --manifest output/single/manifest.yaml)
  PF_COMPONENTS=(--host-resident-mib "$HOST_RESIDENT_MIB" --host-resident-source "$HOST_RESIDENT_SOURCE" --manifest output/single/manifest.yaml)
  echo "$TAG     discrete host aggregate=${HOST_RESIDENT_MIB}MiB (${HOST_RESIDENT_SOURCE}); GPU weights/KV are not host RAM components"
else
  if [ -n "$VRAM_GUARD_MIB$VRAM_GUARD_SOURCE" ]; then echo "$TAG FAIL: VRAM guard options require discrete host aggregate" >&2; exit 2; fi
  DECL_ARGS+=(--weights-mib "$WEIGHTS_MIB" --kv-mib "$KV_MIB")
fi
# 2026-09-05(G-B1): overhead 는 **선언 필수**다. 종전에는 안 넘기면 blackbox_session 의 기본값
#   12288 이 조용히 쓰였고, 그 값이 실측(gpt-oss-120b/GB10 17,971)보다 작아 선언 바닥을 높이고
#   정상 서빙을 워치독 무장 밴드에 넣었다. 여기서 죽는 편이 로드 중 사살보다 싸다.
if [ -z "$OVERHEAD_MIB" ] && [ -z "$HOST_RESIDENT_MIB" ]; then
  echo "$TAG 3/7 예산 선언       : FAIL — --overhead-mib 가 선언되지 않았다(기본값 없음)." >&2
  echo "$TAG     왜: 낮은 overhead 는 선언 바닥을 높여 정상 서빙을 사살 대상으로 만든다." >&2
  echo "$TAG     어떻게: --overhead-mib <n>. 모르면 로드 완료 후" >&2
  echo "$TAG     (MemTotal − MemAvailable) − weights − kv 를 재서 그 값을 쓴다." >&2
  exit 2
fi
[ -n "$HOST_RESIDENT_MIB" ] || DECL_ARGS+=(--overhead-mib "$OVERHEAD_MIB")
[ -n "$EXPECTED_LOAD_S" ] && DECL_ARGS+=(--expected-load-s "$EXPECTED_LOAD_S")

# ── 예산 선판정(2026-09-11 신설 · plan_26091108 R1) ─────────────────────────────────
#   ★ 이 자리에는 **선판정이 아예 없었다** — 노드 비대칭이다. 멀티는 arm 상한을 미리 계산해
#     "왜 막히는지"를 숫자로 말하고 로드를 0초도 시작하지 않는데, 싱글은 선언을 쓰고 워치독이
#     15초 뒤 거절하면 그때서야 알았다. 산술의 단일 소유는 budget_preflight.py 이고 여기는 호출부다.
#   ★ 2026-09-14(plan_26091407 §4.3 · ⑧ 분석 발견 T3): 멀티 스모크와 같은 **기재 입력 한 줄**(`--declared-gmu-yaml`) —
#     서빙 yaml 의 gpu-memory-utilization 으로 예상 vLLM 몫·잔차를 기재만 받는다(arm 산식·종료코드 불변 · 게이트 ✗ ·
#     yaml 에 수치가 없으면 기재 행 없음 · 실패 경로 신설 ✗). 추출 규칙은 budget_preflight.py 가 단일 소유한다.
#     경로는 위 존재 검사(`CFGYAML`)의 값을 그대로 쓴다 — 같은 경로를 두 번 손으로 적지 않는다(파일 부재는 거기서 이미 멈춘다).
PF_OUT="$("$SDIR/budget_preflight.sh" --json --declared-gmu-yaml "$CFGYAML" \
          --mem-total-mib "$MEM_TOTAL_MIB" \
          "${PF_COMPONENTS[@]}" 2>&1)"
PF_RC=$?
if [ "$PF_RC" != "0" ] && [ "$PF_RC" != "4" ]; then
  echo "$TAG 3/7 예산 선판정     : FAIL — 선판정을 수행하지 못했다(rc=$PF_RC) — $PF_OUT" >&2
  exit 2
fi
printf '%s' "$PF_OUT" | "$SDIR/budget_preflight.sh" --render summary 2>/dev/null | sed "s/^/$TAG     /"
if [ "$PF_RC" = "4" ]; then
  echo "$TAG 3/7 예산 선판정     : STOP — 워치독이 이 선언을 거부한다. 로드는 **0초도 시작하지 않았다**." >&2
  exit 4
fi
if [ "$DRY" = "1" ]; then
  echo "$TAG 3/7 예산 선언       : (dry-run) bash $SESSION_SH ${DECL_ARGS[*]}"
elif out="$(bash "$SESSION_SH" "${DECL_ARGS[@]}" 2>&1)"; then
  printf '%s\n' "$out" | sed "s/^/$TAG     /"
  echo "$TAG 3/7 예산 선언       : DONE"
  CLEANUP_NEEDED=1
else
  printf '%s\n' "$out" | sed "s/^/$TAG     /" >&2
  echo "$TAG 3/7 예산 선언       : FAIL — 선언 없이 로드하지 않는다(무방비 기동 금지)." >&2
  exit 2
fi

# ── 3b/7 모델 몫 선언 (plan_26120919 B2 · 로드 개시 **전**) ─────────────────────────────
#   노드 선언(serve_budget.env)은 노드 하나에 바닥 하나다 — 한 노드에 모델이 여럿이면 워치독은 트립을 어느
#   모델에 귀속할지 모르고 전부 사살한다(attribution=unresolved). 모델마다 몫(weights + kv + host_side)을
#   선언해야 원인 모델만 내린다. label = config 이름(셀 선언 `share declare-cell` 과 같은 이름 — 귀속 단위).
#   ★ 동시 셀이 이미 이 label 의 몫을 선언했고(측정 weights 가 들었을 수 있다) KV 가 이 기동의 렌더값과 같으면
#     그 선언을 **그대로 쓴다** — 다시 쓰면 셀의 결정론 분할을 공식 추정으로 덮는다. KV 가 다르면 다시 선언한다.
#   ★ host_side 는 단일 소유자(serve_shares::HOST_SIDE_MIB · 출처 포함)에게 묻는다 — 숫자를 여기 다시 적지 않는다.
#   ★ 분할이 서지 않으면(Σ 몫 + mem_floor > MemTotal) 로드는 0초도 시작하지 않는다(exit 4 · vram_infeasible).
SHARE_LABEL="$CONFIG"
MANIFEST_SINGLE="output/single/manifest.yaml"
if [ "$DRY" = "1" ]; then
  if [ -n "$HOST_RESIDENT_MIB" ]; then
    echo "$TAG 3b/7 모델 몫 선언   : (dry-run) host aggregate $HOST_RESIDENT_MIB MiB, source $HOST_RESIDENT_SOURCE; GPU VRAM excluded"
  else
    echo "$TAG 3b/7 모델 몫 선언   : (dry-run) bash $SESSION_SH share declare --node-dir $NODE_DIR --label $SHARE_LABEL --container $CNAME --weights-mib $WEIGHTS_MIB --kv-mib $KV_MIB --host-side-mib <share defaults> --manifest $MANIFEST_SINGLE --port $PORT"
  fi
else
  _cur_share="$(bash "$SESSION_SH" share status --node-dir "$NODE_DIR" --label "$SHARE_LABEL" --now "$(NOW_ISO)" 2>/dev/null)"
  _cur_kv="$(printf '%s' "$_cur_share" | sed -n 's/.*"kv_mib": *\([0-9][0-9]*\).*/\1/p' | head -1)"
  _cur_ct_ok=0
  printf '%s' "$_cur_share" | grep -qF "\"container\": \"$CNAME\"" && _cur_ct_ok=1
  if [ -z "$HOST_RESIDENT_MIB" ] && [ -n "$_cur_kv" ] && [ "$_cur_kv" = "$KV_MIB" ] && [ "$_cur_ct_ok" = 1 ]; then
    echo "$TAG 3b/7 모델 몫 선언   : DONE — 셀 선언된 몫 유지(label=$SHARE_LABEL · kv=${KV_MIB}MiB 일치 · container=$CNAME)"
  else
    if [ -n "$HOST_RESIDENT_MIB" ]; then
      HOST_SIDE_MIB="$HOST_RESIDENT_MIB"
      HOST_SIDE_SRC="declared:host-aggregate-$HOST_RESIDENT_SOURCE"
      SHARE_WEIGHTS_MIB=0; SHARE_KV_MIB=0; SHARE_WEIGHT_SOURCE="declared:host-aggregate-includes-host-weights"
    else
    HOST_SIDE_MIB="$(bash "$SESSION_SH" share defaults --field host_side_mib 2>/dev/null || echo)"
    HOST_SIDE_SRC="$(bash "$SESSION_SH" share defaults --field host_side_source 2>/dev/null || echo)"
      SHARE_WEIGHTS_MIB="$WEIGHTS_MIB"; SHARE_KV_MIB="$KV_MIB"; SHARE_WEIGHT_SOURCE="formula:check_smoke_model.ckpt_mib/tp"
    fi
    case "$HOST_SIDE_MIB" in ''|*[!0-9]*)
      echo "$TAG 3b/7 모델 몫 선언   : FAIL — host_side 선언값을 blackbox_session 에서 읽지 못했다(숫자를 여기 다시 적지 않는다)." >&2
      rollback; exit 2;;
    esac
    if out="$(bash "$SESSION_SH" share declare --node-dir "$NODE_DIR" --label "$SHARE_LABEL" --container "$CNAME" \
                --weights-mib "$SHARE_WEIGHTS_MIB" --weights-source "$SHARE_WEIGHT_SOURCE" \
                --kv-mib "$SHARE_KV_MIB" --host-side-mib "$HOST_SIDE_MIB" --host-side-source "$HOST_SIDE_SRC" \
                --mem-total-mib "$MEM_TOTAL_MIB" --manifest "$MANIFEST_SINGLE" --ttl-s "$TTL_S" \
                --port "$PORT" --now "$(NOW_ISO)" 2>&1)"; then
      printf '%s\n' "$out" | sed "s/^/$TAG     /"
      echo "$TAG 3b/7 모델 몫 선언   : DONE"
    else
      printf '%s\n' "$out" | sed "s/^/$TAG     /" >&2
      echo "$TAG 3b/7 모델 몫 선언   : STOP — 몫 분할 불성립(vram_infeasible) 또는 선언 거부. 로드는 **0초도 시작하지 않았다**." >&2
      echo "$TAG     공존 몫: bash $SESSION_SH share status --node-dir $NODE_DIR --now <ISO> · 분할 재선언은 사람." >&2
      rollback; exit 4
    fi
  fi
fi

fi # host RAM budget

# ── 3c/7 serve-time gmu (plan_26120919 S5 · --concurrent-cell 일 때만 · 로드 개시 **전**) ─────────────────
#   kv-cache-memory-bytes 가 있으면 vLLM 0.35 의 gpu-memory-utilization 은 **기동 게이트에만** 쓰인다
#   (v1/worker/utils.py request_memory: free < ceil(total×gmu) 이면 ValueError · 런타임 상한 아님). 트리플렛의 셀 고정
#   0.90 은 다른 모델이 상주한 노드에서 "노드의 90% 가 비어 있어야 한다"를 요구해 둘째 모델을 기동에서 죽였다
#   (2026-12-09 cc-single-3 gpt-oss: free 95.09 < 109.52 GiB). 셀 모델의 gmu 는 셀 몫(weights + kv + host_side)에서
#   파생하고(`share derive-gmu` 단일 소유 · gmu_source=derived:concurrent_cell/<cell>), 지금 free 로 같은 게이트를
#   먼저 계산해 넘지 못하면 로드를 0초도 시작하지 않는다(exit 4). 트리플렛 yaml(Band3)은 고치지 않는다 — 값은 5/7 에서
#   compose 의 serve-time 오버라이드(BASH_ENV=/serve_time_gmu.sh)로 CLI 에 얹힌다.
#   free 는 호스트 MemAvailable(통합메모리 GB10 의 cudaMemGetInfo free 와 같은 풀)이며 출처를 함께 적는다.
#   ★ --concurrent-cell 이 없으면 이 단계는 SKIPPED 이고 5/7 은 오버라이드 변수를 **지운 채** compose 를 부른다 —
#     단일 서빙은 이전과 같은 명령·같은 env 다.
COMPOSE_ENV=(env -u BASH_ENV -u SERVE_TIME_GMU -u SERVE_TIME_GMU_SOURCE)
# 이미지 자신의 BASH_ENV 를 이미지에서 읽어 넘긴다(경로를 여기 적지 않는다). compose 의 값 없는 `BASH_ENV:` 는 호출 셸에
#   값이 없으면 컨테이너에서 **이미지 ENV 값까지 지운다** — NGC 의 BASH_ENV(/etc/bash.bashrc → CUDA forward-compat
#   libcuda 를 호스트 드라이버 앞에 둔다)가 빠지면 cu13.4 PTX 가 13.2 드라이버에서 JIT 거부된다
#   (camp-26123121 · cudaErrorUnsupportedPtxVersion · FA2 sm_80-only 빌드). 동시 셀이면 아래가 BASH_ENV 를 shim 으로
#   바꾸고, shim 은 IMAGE_BASH_ENV 를 먼저 잇는다.
IMAGE_BASH_ENV=""
if [ -n "$IMAGE_TAG" ]; then
  IMAGE_BASH_ENV="$(docker image inspect "$IMAGE_TAG" --format '{{range .Config.Env}}{{println .}}{{end}}' 2>/dev/null | sed -n 's/^BASH_ENV=//p' | head -1)"
fi
if [ -n "$IMAGE_BASH_ENV" ]; then
  COMPOSE_ENV+=(BASH_ENV="$IMAGE_BASH_ENV" IMAGE_BASH_ENV="$IMAGE_BASH_ENV")
  echo "$TAG     image BASH_ENV=$IMAGE_BASH_ENV (출처 docker image inspect $IMAGE_TAG · 컨테이너에 그대로 잇는다)"
else
  echo "$TAG     image BASH_ENV 없음(이미지가 선언하지 않았거나 IMAGE_TAG 미지정) — BASH_ENV 를 넣지 않는다"
fi
if [ -z "$CONCURRENT_CELL" ]; then
  echo "$TAG 3c/7 serve-time gmu : SKIPPED — 동시 셀 아님(트리플렛 yaml 값 그대로)"
else
  _active="$(head -1 campaigns/ACTIVE 2>/dev/null | tr -d '[:space:]')"
  CAMPAIGN_YAML="campaigns/${_active}/campaign.yaml"
  if [ -z "$_active" ] || [ "$_active" = "_bootstrap" ] || [ ! -f "$CAMPAIGN_YAML" ]; then
    echo "$TAG 3c/7 serve-time gmu : FAIL — 활성 캠페인 선언이 없다(campaigns/ACTIVE='${_active}') — 동시 셀은 campaign.yaml#concurrent_cells 에서만 읽는다." >&2
    rollback; exit 3
  fi
  FREE_MIB="$(awk '/^MemAvailable:/{print int($2/1024)}' /proc/meminfo)"
  GMU_ARGS=(share derive-gmu --campaign "$CAMPAIGN_YAML" --cell "$CONCURRENT_CELL" --label "$CONFIG"
            --configs-dir output/single/configs --envs-dir output/single/envs
            --mem-total-mib "$MEM_TOTAL_MIB" --free-mib "$FREE_MIB" --free-source "measured:proc_meminfo/MemAvailable")
  [ "$DRY" = "1" ] || GMU_ARGS+=(--node-dir "$NODE_DIR" --now "$(NOW_ISO)")
  if out="$(bash "$SESSION_SH" "${GMU_ARGS[@]}" 2>&1)"; then
    printf '%s\n' "$out" | sed "s/^/$TAG     /"
    SERVE_TIME_GMU="$(printf '%s\n' "$out" | sed -n 's/^SERVE_TIME_GMU=\([0-9.]*\)$/\1/p' | head -1)"
    SERVE_TIME_GMU_SOURCE="$(printf '%s\n' "$out" | sed -n 's/^SERVE_TIME_GMU_SOURCE=\(derived:[^ ]*\)$/\1/p' | head -1)"
    if [ -z "$SERVE_TIME_GMU" ] || [ -z "$SERVE_TIME_GMU_SOURCE" ]; then
      echo "$TAG 3c/7 serve-time gmu : FAIL — 파생 출력을 판독하지 못했다(값 없이 0.90 으로 올리지 않는다)." >&2
      rollback; exit 2
    fi
    COMPOSE_ENV+=(BASH_ENV=/serve_time_gmu.sh SERVE_TIME_GMU="$SERVE_TIME_GMU" SERVE_TIME_GMU_SOURCE="$SERVE_TIME_GMU_SOURCE")
    echo "$TAG 3c/7 serve-time gmu : DONE (gpu-memory-utilization=$SERVE_TIME_GMU · gmu_source=$SERVE_TIME_GMU_SOURCE)"
  else
    printf '%s\n' "$out" | sed "s/^/$TAG     /" >&2
    echo "$TAG 3c/7 serve-time gmu : STOP — 셀 몫이 지금 free 로 vLLM 기동 게이트를 넘지 못한다(또는 셀 입력 부재). 로드는 **0초도 시작하지 않았다**." >&2
    rollback; exit 4
  fi
fi

# ── 4/7 블랙박스 세션 ───────────────────────────────────────────────────────────────
MODEL_PATH="$(awk -F': *' '/^model:/{print $2; exit}' "$CFGYAML" | tr -d '[:space:]')"
# `--session-id` 는 blackbox_session 이 **요구**한다(선택 아님 — 2026-09-04 첫 실행에서 드러났다).
# 미지정 시 여기서 만든다: config + UTC 초. 결정론이며 사람이 읽을 수 있고, 같은 config 를 다시
# 올리면 다른 id 가 되어 세션이 겹치지 않는다(시각은 이미 주입점이 셸이다).
[ -n "$SESSION_ID" ] || SESSION_ID="serve-${CONFIG}-$(date -u +%Y%m%dT%H%M%SZ)"
SESS_ARGS=(--node-dir "$NODE_DIR" start --session-id "$SESSION_ID"
           --topology single --tp "$TP"
           --config-file "$CONFIG" --model "$(val SERVING_MODEL_NAME)" --model-path "$MODEL_PATH"
           --now "$(NOW_ISO)")
[ -n "$IMAGE_TAG" ] && SESS_ARGS+=(--image "$IMAGE_TAG")
if [ "$DRY" = "1" ]; then
  echo "$TAG 4/7 세션 start      : (dry-run) bash $SESSION_SH ${SESS_ARGS[*]}"
elif out="$(bash "$SESSION_SH" "${SESS_ARGS[@]}" 2>&1)"; then
  printf '%s\n' "$out" | sed "s/^/$TAG     /"
  echo "$TAG 4/7 세션 start      : DONE"
else
  printf '%s\n' "$out" | sed "s/^/$TAG     /" >&2
  echo "$TAG 4/7 세션 start      : FAIL — 관측 없이 로드하지 않는다." >&2
  rollback; exit 2
fi

# 서브 진행표가 "언제 시작했나"를 갖게 하는 자리(2026-09-08 · plan_26090813 §4.7 P4).
# 착수 시각이 없으면 동시 착수는 검증 대상이 아니라 주장이 된다.
_SERVE_T0="$(NOW_ISO)"

# ── 5/7 compose up ──────────────────────────────────────────────────────────────────
if [ "$DRY" = "1" ]; then
  echo "$TAG 5/7 compose up      : (dry-run) ${COMPOSE_ENV[*]} docker compose -f $COMPOSE ${ENVFILES[*]} --profile serve up -d"
elif out="$("${COMPOSE_ENV[@]}" docker compose -f "$COMPOSE" "${ENVFILES[@]}" --profile serve up -d 2>&1)"; then
  echo "$TAG 5/7 compose up      : DONE"
else
  printf '%s\n' "$out" | sed "s/^/$TAG     /" >&2
  echo "$TAG 5/7 compose up      : FAIL" >&2
  rollback; exit 2
fi

# Keep the caller's Docker groups even if the user service manager predates group membership.
if [[ "$PROFILE" != unified && "$DRY" == 1 ]]; then
  echo "$TAG VRAM guard: (dry-run) exact container ID, budget=${VRAM_GUARD_MIB}MiB source=$VRAM_GUARD_SOURCE"
elif [[ "$PROFILE" != unified ]]; then
  CID="$(docker inspect --format '{{.Id}}' "$CNAME" 2>/dev/null)"
  if [[ ! "$CID" =~ ^[0-9a-f]{64}$ ]]; then
    echo "$TAG STOP: exact container identity missing" >&2; rollback; exit 2
  fi
  VRAM_LOG="$(mktemp "$NODE_DIR/vram-$CID.XXXXXX")" || { rollback; exit 2; }
  setsid nohup bash -c 'for _fd in /proc/$$/fd/*; do _n=${_fd##*/}; [ "$_n" -gt 2 ] 2>/dev/null && eval "exec ${_n}>&-" 2>/dev/null || true; done; exec bash "$@"' _ \
    "$BB_DIR/vram_watchdog.sh" --supervise "$CID" --strict \
    --manifest "$REPO/output/single/manifest.yaml" --budget-mib "$VRAM_GUARD_MIB" \
    --budget-source "$VRAM_GUARD_SOURCE" "$CNAME" >"$VRAM_LOG" 2>&1 </dev/null &
  VRAM_PID=$!
  for _guard_wait in {1..15}; do
    kill -0 "$VRAM_PID" 2>/dev/null || break
    grep -qF '[vram-watchdog] start' "$VRAM_LOG" && break
    sleep 1
  done
  if ! kill -0 "$VRAM_PID" 2>/dev/null || ! grep -qF '[vram-watchdog] start' "$VRAM_LOG"; then
    echo "$TAG STOP: VRAM guard did not arm ($VRAM_LOG)" >&2; rollback; exit 2
  fi
  echo "$TAG VRAM guard: ARMED id=$CID pid=$VRAM_PID log=$VRAM_LOG"
fi

# ── 6/7 예산 갱신 루프 ──────────────────────────────────────────────────────────────
if [ "$RENEW" != "1" ]; then
  echo "$TAG 6/7 갱신 루프       : SKIPPED — --no-renew-loop 로 명시 요청됨(TTL ${TTL_S}s 뒤 선언이 만료된다)"
elif [ "$DRY" = "1" ]; then
  echo "$TAG 6/7 갱신 루프       : (dry-run) bash $RENEW_SH --node-dir $NODE_DIR --container $CNAME --ttl-s $TTL_S --share-label $SHARE_LABEL"
else
  # --share-label: 모델 몫도 같은 TTL 로 민다(몫이 만료되면 워치독 귀속이 unresolved 로 떨어진다).
  # Close inherited FDs (>2) so A2A flock (.a2a-worker.lock) is never leaked to the background daemon.
  setsid nohup bash -c 'for _fd in /proc/$$/fd/*; do _n=${_fd##*/}; [ "$_n" -gt 2 ] 2>/dev/null && eval "exec ${_n}>&-" 2>/dev/null || true; done; exec bash "$@"' _ \
    "$RENEW_SH" --node-dir "$NODE_DIR" --container "$CNAME" --ttl-s "$TTL_S" --share-label "$SHARE_LABEL" \
    >> "$NODE_DIR/budget_renew.log" 2>&1 < /dev/null &
  echo "$TAG 6/7 갱신 루프       : DONE (pid=$! · log=$NODE_DIR/budget_renew.log)"
fi

# ── 7/7 health 대기 ─────────────────────────────────────────────────────────────────
if [ "$DRY" = "1" ]; then
  echo "$TAG 7/7 health 대기     : (dry-run) http://localhost:$PORT/health · 최대 ${READY_MAX}s"
  echo "$TAG DRY-RUN 종료(변경 없음)"
  exit 0
fi
echo "$TAG 7/7 health 대기     : http://localhost:$PORT/health (최대 ${READY_MAX}s)"
_waited=0
while [ "$_waited" -lt "$READY_MAX" ]; do
  if [[ "$PROFILE" != unified ]] && ! kill -0 "$VRAM_PID" 2>/dev/null; then
    echo "$TAG STOP: VRAM guard is no longer active" >&2; rollback; exit 2
  fi
  if [ "$(curl -s -m 5 -o /dev/null -w '%{http_code}' "http://localhost:$PORT/health" 2>/dev/null)" = "200" ]; then
    echo "$TAG 7/7 health 대기     : DONE (${_waited}s)"
    echo "$TAG READY container=$CNAME port=$PORT node_id=$NODE_ID session=$SESSION_ID"
    # ── 채우는 손: serve phase 진행표(2026-09-07 · plan_26090715 §4.1 호출부).
    #    proof 는 **관측**이다 — 여기가 health 200 을 실제로 본 자리이고, 그 사실을 그 자리에서
    #    적는다. 다른 시점에 적으면 선언이 관측을 대체한다. ACTIVE=_bootstrap 이면 writer 가
    #    스스로 no-op 이므로 캠페인 밖 평시 서빙은 영향이 없다.
    #    ★ 2026-09-08(plan_26090813 F5): 이 가드는 **부재를 침묵으로** 처리했다. 서브 오버레이에
    #      writer 가 없던 동안 이 자리는 조용히 아무것도 안 했고, 그래서 서브 진행표가 캠페인이
    #      끝난 뒤 메인 손으로 나타났다. 부재는 이제 소리낸다 — 배선 결함과 정상 no-op 은 다르다.
    _CI="$REPO/skills/terraforming_node/scripts/campaign_init.sh"
    if [ -f "$_CI" ]; then
      bash "$_CI" --phase-set serve --node "$NODE_ID" --state done --cell "$CONFIG" \
        --proof-predicate "health 200" --proof-ok \
        --proof-source "single_serve_up.sh: curl http://localhost:$PORT/health = 200 (container=$CNAME · session=$SESSION_ID)" \
        --started-utc "$_SERVE_T0" --ended-utc "$(NOW_ISO)" --authored-by "$NODE_ID" \
        || echo "$TAG ⚠ campaigns writer 실패 — serve 진행표가 기록되지 않았다" >&2
      bash "$_CI" --write-brief --node "$NODE_ID" --utc "$(NOW_ISO)" \
        || echo "$TAG ⚠ campaign_brief 갱신 실패 — 감독자가 읽을 관측면이 낡았다" >&2
    else
      echo "$TAG ⚠ campaigns writer 부재($_CI) — serve 진행표를 아무도 적지 않았다." >&2
      echo "$TAG   이 노드가 서브라면 오버레이 배달이 캠페인 도구를 빠뜨린 것이다(침묵 누락 ✗)." >&2
    fi
    exit 0
  fi
  # 컨테이너가 죽었으면 더 기다리는 것은 거짓 인내다 — 즉시 실패로 간다.
  if ! docker ps --filter "name=^${CNAME}$" --filter status=running -q | grep -q .; then
    echo "$TAG 7/7 health 대기     : FAIL — 컨테이너가 종료됐다" >&2
    _save_serve_logs exited
    rollback; exit 2
  fi
  sleep 5; _waited=$(( _waited + 5 ))
done
echo "$TAG 7/7 health 대기     : FAIL — ${READY_MAX}s 내 READY 아님(타임아웃). 더 큰 모델이면 --ready-max 로 **명시** 연장하라." >&2
_save_serve_logs timeout
rollback; exit 5
