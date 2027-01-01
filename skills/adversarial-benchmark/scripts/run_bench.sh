#!/usr/bin/env bash
# run_bench.sh — 실행 중인 vLLM serve 에 `vllm bench serve` 실행 → 결과 JSON + engine-log 캡처 (adversarial-benchmark §7)
#
# 이 스킬은 *돌고 있는* serve 를 검증한다(기동은 recipe-explorer/serve compose 담당 — §10 경계).
# 측정만: 컨테이너 내부 vllm bench serve(client-side 토크나이저 = 마운트된 모델 경로, airgap-safe) →
#   --num-warmups 로 콜드 JIT 폐기 → --save-result JSON → 호스트로 회수 + docker logs 교차캡처.
# 사용: run_bench.sh <config_name> [--topology single|multi] [--serve-plane docker|native] [--host-endpoint URL]
#                    [--concurrency N] [--input-len N] [--output-len N] [--num-prompts N] [--warmups N] [--out-dir DIR]
# Native measurement requires --native-run-id ID. Attachment details are checked against the live producer.
# Native GuideLLM uses the managed checkout installation. Optional tool paths must match it.
# native는 이미 실행 중인 host endpoint/proof만 소비한다. 측정 client lifecycle만 이 스크립트가 소유하며 Docker inspect/log는 하지 않는다.
set -euo pipefail

CONFIG="${1:?config_name 필요}"; shift || true
# ★ 2026-09-01 신설 — backend 노브(기본값 openai-chat = 종전 동작, 후방호환).
#   왜: 정본 디코드 지표는 `1000/median_tpot_ms` 인데 **harmony 계열(gpt-oss)은 chat 엔드포인트에서
#   `--ignore-eos` 가 무력**하다 — harmony 의 assistant-action stop 토큰이 EOS 와 별개로 턴을 끝낸다.
#   그러면 요청당 생성이 목표보다 훨씬 짧아지고(실측: out-len 256 요청에 평균 41 토큰)
#   TPOT=(duration-TTFT)/(n-1) 의 분모가 작아져 **디코드가 3.3배 느린 것처럼** 측정된다
#   (client 10.33 t/s vs engine-log 34.1 t/s — parse_bench 의 client_engine_agreement 가 검출).
#   완결 엔드포인트(/v1/completions)에서는 같은 요청이 400/400 토큰을 낸다(finish_reason=length).
#   ∴ 측정 무효를 우회하지 않고 **경로를 고친다**(workflow.md §막힘 3분류 — 배선 부재는 배선을 만든다).
# ★ 2026-09-07(plan_26090715 §5 ⑤-① · 유예 결함 ①): 기본값을 **없앤다**. 종전 기본값
#   `openai-chat` 은 호출자가 아무 말도 안 하면 이기는 값이었고, 그래서 캠페인 ⑦ 은 선언이
#   "완결 엔드포인트" 인데 실제 측정은 chat 이었다(/v1/chat/completions 158 vs /v1/completions 14).
#   측정 조건은 요청 포맷이 TPOT 을 바꾸는 **1급 축**이다 — 기본값이 이기면 그 축이 침묵한다.
BACKEND=""
# ★ 2026-09-04 신설(CP4 · plan_26090415 §3.1) — 측정 도구 선택.
#   기본은 `vllm`(현행 경로 · 후방호환). lite 는 이 기본에 남고 full 만 guidellm 으로 간다
#   (도구 구성 `full = lite ∪ GuideLLM` · 반복 축을 포함한 정의 `lite ∪ GuideLLM × 반복 ≥3` 은 SKILL.md
#   **full bench 의 정의** — 이 스크립트는 한 번의 측정이고 반복은 sweep_bench 가 돈다). 두 경로를
#   **이질적으로 유지**하는 것이 설계다 — 통합하면 같은 버그가 양쪽에 균일하게 먹어 "일치해 보이면서
#   둘 다 틀리는" 상태가 된다(실결함 2건이 이질성 덕에 잡혔다: 2026-09-01·09-03).
TOOL="vllm"
TOOL_VERSION=""      # 사람 선언. 미선언이면 벤치 직전에 최신 릴리즈를 조회한다(기본 버전 없음 · plan_26120817 D7)
BENCH_BUDGET_MIB=""
TOPO=""; SERVE_PLANE_REQUEST=""; HOST_ENDPOINT=""; CLIENT_VLLM=""; NATIVE_ELOG=""; CONC=1; OUTDIR=""
NATIVE_RUN_ID=""; NATIVE_CAMPAIGN_ID=""; NATIVE_PROCESS_ID=""
CLIENT_GUIDELLM=""; NATIVE_GUIDELLM_RUNNER=""
# 측정 형상은 빈 값으로 출발한다(2026-10-10 · plan_26101011). full-bench(--tool guidellm)의 형상은 프리셋이 정하고
#   sweep_bench 가 해소값을 넘긴다 — 여기서 기본값으로 떨어지면 프리셋을 우회한 측정이 된다(아래 guidellm 가지가 거부).
ILEN=""; OLEN=""; NPROMPTS=""; WARMUPS=""
# 데이터셋 축(2026-10-16 · plan_26101614): bench_preset resolve 가 낸 해소값(JSON)을 그대로 받는다 — 플래그를
#   knob 마다 늘리면 누락 자리가 knob 수만큼 생긴다. 캐시 폴더 = 스윕 단위(전처리 1회) · 런 번호 = 겹치지 않는 행 선택.
DATASET_SPEC=""; DATASET_CACHE=""; DATASET_RUN_INDEX=""; DATASET_SWEEP_SALT=""
while [ $# -gt 0 ]; do case "$1" in
  --tool) TOOL="$2"; shift 2;;
  --tool-version) TOOL_VERSION="$2"; shift 2;;
  --bench-budget-mib) BENCH_BUDGET_MIB="$2"; shift 2;;
  --topology) TOPO="$2"; shift 2;;
  --serve-plane)
    case "$SERVE_PLANE_REQUEST:${2:-}" in
      :docker|:native) SERVE_PLANE_REQUEST="$2"; shift 2 ;;
      *) echo "[run_bench] --serve-plane requires one value, docker or native." >&2; exit 2 ;;
    esac ;;
  --native-run-id|--native-campaign-id|--native-process-id)
    [ -n "${2:-}" ] || { echo "[run_bench] $1 requires a value" >&2; exit 2; }
    case "$1" in
      --native-run-id) NATIVE_RUN_ID="$2";;
      --native-campaign-id) NATIVE_CAMPAIGN_ID="$2";;
      --native-process-id) NATIVE_PROCESS_ID="$2";;
    esac
    shift 2;;
  --host-endpoint) HOST_ENDPOINT="$2"; shift 2;;
  --client-vllm) CLIENT_VLLM="$2"; shift 2;;
  --engine-log) NATIVE_ELOG="$2"; shift 2;;
  --client-guidellm) CLIENT_GUIDELLM="$2"; shift 2;;
  --native-guidellm-runner) NATIVE_GUIDELLM_RUNNER="$2"; shift 2;;
  --concurrency) CONC="$2"; shift 2;;
  --input-len) ILEN="$2"; shift 2;;
  --output-len) OLEN="$2"; shift 2;;
  --num-prompts) NPROMPTS="$2"; shift 2;;
  --warmups) WARMUPS="$2"; shift 2;;
  --out-dir) OUTDIR="$2"; shift 2;;
  --backend) BACKEND="$2"; shift 2;;
  --dataset-spec) DATASET_SPEC="$2"; shift 2;;
  --dataset-cache) DATASET_CACHE="$2"; shift 2;;
  --dataset-run-index) DATASET_RUN_INDEX="$2"; shift 2;;
  --dataset-sweep-salt) DATASET_SWEEP_SALT="$2"; shift 2;;   # 스윕 시작 UTC — 행 시작 오프셋(plan_26101622 F2 후속)
  *) echo "[run_bench] 알 수 없는 인자: $1" >&2; exit 2;;
esac; done

# 도구 값역은 **어떤 일을 하기 전에** 친다. 게이트 뒤로 미루면 오타가 라이브 서빙 점검을 다 돌고
# 나서야 드러나고, 인자 평면만 시험하려는 가드가 그 오타를 검출할 수 없다.
case "$SERVE_PLANE_REQUEST" in
  ''|docker|native) ;;
  *) echo "[run_bench] 알 수 없는 --serve-plane: $SERVE_PLANE_REQUEST (docker|native)" >&2; exit 2;;
esac

case "$TOOL" in
  vllm)
    # 단발 `vllm bench serve` 경로의 형상 기본값 — full-bench 프리셋 범위 밖(plan_26101011 §2 · lite/단발 후방호환).
    : "${ILEN:=1024}" "${OLEN:=256}" "${NPROMPTS:=16}" "${WARMUPS:=2}"
    ;;
  guidellm)
    # 예산은 **선언에서만** 온다(§3.4·§4.8). 기본값을 두면 부하 생성기가 무제한으로 자라 serve 와
    # 같은 통합메모리를 두고 경쟁하는데 아무도 그것을 승인한 적이 없는 상태가 된다.
    # 이 검사를 **인자 평면**에 두는 이유: 게이트 뒤로 미루면 라이브 서빙 점검을 다 돌고 나서야
    # 드러나고, 인자만 시험하는 음성대조가 불가능해진다(그러면 가드가 다른 이유로 통과한다 —
    # judge_bench.sh 에서 실제로 그렇게 만들었다가 변이 시험에서 잡혔다).
    case "$BENCH_BUDGET_MIB" in
      ''|*[!0-9]*)
        echo "[run_bench] ERROR --tool guidellm 에는 --bench-budget-mib <양의 정수> 가 필수다(기본값 없음)." >&2
        echo "  벤치 컨테이너 몫은 serve 예산과 **나란히** 선언한다 — 합치면 서빙 자체의 점유를 읽을 수 없고" >&2
        echo "  부하 생성기의 순간 버스트가 정상상태 바닥 규칙에 섞여 위양성 트립을 만든다." >&2
        exit 2;;
    esac
    [ "$BENCH_BUDGET_MIB" -gt 0 ] || { echo "[run_bench] ERROR --bench-budget-mib 는 양수여야 한다" >&2; exit 2; }
    # 측정 형상 명시 강제(plan_26101011) — 예산 검사 **뒤**에 둔다(예산 술어 C10 의 판별이 이 검사에 가리지 않게).
    _MISSING=""
    [ -n "$ILEN" ] || _MISSING="$_MISSING --input-len"
    [ -n "$OLEN" ] || _MISSING="$_MISSING --output-len"
    [ -n "$NPROMPTS" ] || _MISSING="$_MISSING --num-prompts"
    [ -n "$WARMUPS" ] || _MISSING="$_MISSING --warmups"
    [ -n "$DATASET_SPEC" ] || _MISSING="$_MISSING --dataset-spec"
    if [ -n "$_MISSING" ]; then
      echo "[run_bench] ERROR --tool guidellm 은 측정 형상을 명시로만 받는다(누락:$_MISSING)." >&2
      echo "  full-bench 형상의 기본값 자리는 프리셋 하나다(config/<바인딩 폴더>/<preset>.yaml) — sweep_bench.sh 로 돌려라." >&2
      exit 2
    fi
    ;;
  *) echo "[run_bench] 알 수 없는 --tool: $TOOL (vllm|guidellm)" >&2; exit 2;;
esac

SDIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$SDIR/../../.." && pwd)"
if [ -z "$TOPO" ]; then
  # ★ 2026-09-14(⑧ 분석 발견 T8 · 헌법 "토폴로지는 manifest 에서 읽고 브랜치로 추론하지 않는다"): 종전 관용구는
  #   브랜치 이름에서 토폴로지를 골랐고 알 수 없는 이름은 조용히 single 로 떨어졌다. 해소는 공용 해소기가 한다 —
  #   카드 노드(unsigned capability Card)는 카드↔자기 manifest, 메인은 4자일치 술어(topology_parity), 둘 다 아니면 fail-loud.
  #   아래 Flag 게이트와 같은 평면이다: manifest 가 없으면(3) 미테라포밍 info-only, 정하지 못하면 fail-closed — 둘 다 exit 4.
  _TOPO_RC=0; TOPO="$(bash "$SDIR/resolve_topology.sh" --repo "$REPO")" || _TOPO_RC=$?
  if [ "$_TOPO_RC" = 3 ]; then
    echo "[run_bench] 토폴로지 사실(manifest) 부재 — 미테라포밍 info-only. terraforming_node 로 HW스캔·검증 먼저." >&2
    exit 4
  elif [ "$_TOPO_RC" != 0 ]; then
    echo "[run_bench] 토폴로지를 정하지 못했다(위 사유) — info-only(fail-closed). --topology single|multi 로 명시할 수 있다." >&2
    exit 4
  fi
fi

# Terraform readiness is manifest/Flag/topology-based. SSH authenticates a provisioned
# endpoint; unsigned Agent Card metadata is not an execution credential.
MC="$REPO/skills/terraforming_node/scripts/manifest_contract.sh"
# Flag 게이트 런타임(Rust manifest_contract)은 게이트 판정 전에 한 번 확인한다. 게이트 호출은 stdout/stderr 와 상태를 버리고
# 비0 을 모두 info-only 4 로 읽으므로(아래), 실행파일 부재가 "Flag 미발급"으로 가려지지 않게 여기서 안내를 보이고 상태를
# 전파한다. 가용성 확인일 뿐 건강 증명이 아니며, 런타임이 있으면 이후 판정·종료는 종전과 같다(owner 부재는 종전대로 4).
if [ -f "$MC" ]; then
  MANIFEST_CONTRACT_VALIDATE_ONLY=1 bash "$MC" || {
    _MC_RC=$?
    echo "[run_bench] ERROR 테라포밍-완수 Flag 게이트 런타임(manifest_contract)을 쓸 수 없다 — Flag 미발급이 아니다(위 안내로 빌드한 뒤 다시)." >&2
    exit "$_MC_RC"
  }
fi
if [ ! -f "$MC" ] || ! bash "$MC" --topology "$TOPO" --repo "$REPO" --require-flag >/dev/null 2>&1; then
  echo "[run_bench] 테라포밍-완수 Flag 미발급 — info-only(fail-closed; topology 준비성 미확인)." >&2
  exit 4
fi
requested="$SERVE_PLANE_REQUEST"
[ -z "$NATIVE_RUN_ID" ] || requested="${requested:-native}"
build_method_args=("$REPO" "$TOPO")
[ -z "$requested" ] || build_method_args+=("$requested")
SERVE_PLANE="$(bash "$SDIR/bench_shell.sh" resolve-build-method "${build_method_args[@]}")" || exit 2
case "$SERVE_PLANE" in
  native)
    source "$SDIR/bench_serve.sh"
    if [ "$TOOL" = guidellm ]; then
      bench_require_native_guidellm || exit 2
    fi
    bench_validate_measurement_serve "$CONFIG" "$NATIVE_CAMPAIGN_ID" || exit 2;;
  docker)
    if [ -n "$NATIVE_RUN_ID$NATIVE_CAMPAIGN_ID$NATIVE_PROCESS_ID$HOST_ENDPOINT$CLIENT_VLLM$NATIVE_ELOG" ]; then
      echo "[run_bench] ERROR Native attachment inputs require Native mode." >&2; exit 2
    fi;;
  *) echo "[run_bench] ERROR build method resolver must return docker or native." >&2; exit 2 ;;
esac

if { [ "$SERVE_PLANE" != native ] || [ "$TOOL" != guidellm ]; } &&
   [ -n "$CLIENT_GUIDELLM$NATIVE_GUIDELLM_RUNNER" ]; then
  echo "[run_bench] ERROR --client-guidellm and --native-guidellm-runner require native GuideLLM." >&2
  exit 2
fi

readonly SERVE_PLANE TOOL

# 실제 데이터셋 입력은 full-bench(guidellm) 전용이다 — 조용히 random 으로 재지 않는다(plan_26101614 D4).
if [ "$TOOL" = vllm ] && [ -n "$DATASET_SPEC" ]; then
  _DK="$(bash "$SDIR/bench_shell.sh" dataset-kind "$DATASET_SPEC" 2>/dev/null)" \
    || { echo "[run_bench] ERROR --dataset-spec 을 읽지 못했다: $DATASET_SPEC" >&2; exit 2; }
  if [ "$_DK" != "synthetic" ]; then
    echo "[run_bench] ERROR --tool vllm 은 데이터셋 knob 을 받지 않는다(dataset_kind=$_DK) — full-bench(--tool guidellm) 전용" >&2
    exit 2
  fi
fi
EF="$REPO/output/$TOPO/envs/.env.$CONFIG"
[ -f "$EF" ] || { echo "[run_bench] envfile 없음: $EF" >&2; exit 2; }
readonly REPO SDIR TOPO CONFIG SERVE_PLANE
if [ "$SERVE_PLANE" = native ]; then
  readonly BENCH_NATIVE_RECORD NATIVE_RUN_ID NATIVE_CAMPAIGN_ID NATIVE_PROCESS_ID
  readonly HOST_ENDPOINT CLIENT_VLLM NATIVE_ELOG CLIENT_GUIDELLM NATIVE_GUIDELLM_RUNNER
  readonly BENCH_BUDGET_MIB TOOL_VERSION
fi
set -a; . "$EF"; set +a

PORT="${SERVING_PORT:?SERVING_PORT 미정}"
MODEL_NAME="${SERVING_MODEL_NAME:?SERVING_MODEL_NAME 미정}"
CFGFILE="${CONFIG_FILE:-$CONFIG}"
if [ "$SERVE_PLANE" = "docker" ]; then
  if [ "$TOPO" = "multi" ]; then
    CTR="${MASTER_CONTAINER_NAME:?MASTER_CONTAINER_NAME 미정}"; INPORT="$PORT"
  else
    CTR="${CONTAINER_NAME:-vllm-serve-container}"; INPORT=8000
  fi
else
  # The verified producer attachment supplies the Native endpoint.
  if [ "$CFGFILE" != "$CONFIG" ]; then
    echo "[run_bench] Native config must match the producer's cell" >&2
    exit 2
  fi
  CTR=""; INPORT=""
fi
CFGYAML="$REPO/output/$TOPO/configs/$CFGFILE.yaml"
[ -f "$CFGYAML" ] || { echo "[run_bench] config yaml 없음: $CFGYAML" >&2; exit 2; }
MODEL_PATH="$(awk -F': *' '/^model:/{print $2; exit}' "$CFGYAML" | tr -d '[:space:]')"
[ -n "$MODEL_PATH" ] || { echo "[run_bench] config yaml 의 model: 경로 파싱 실패" >&2; exit 2; }

OUTDIR="${OUTDIR:-$REPO/output/$TOPO/benchlog}"
mkdir -p "$OUTDIR"
ELOG="$OUTDIR/engine_${CONFIG}.log"   # BJSON 은 도구 분기가 정한다(스키마가 다르므로 파일명도 다르다)

# --- serve 가동 확인(이 스킬은 기동 안 함) ---
SERVE_CURL_ARGS=()
[ "$SERVE_PLANE" != native ] || SERVE_CURL_ARGS=(--noproxy '*')
if [ "$SERVE_PLANE" = "docker" ]; then
  BASE_URL="http://localhost:$PORT"
  echo "[run_bench] precheck $BASE_URL/health"
  [ "$(curl "${SERVE_CURL_ARGS[@]}" -s -m 5 -o /dev/null -w '%{http_code}' "$BASE_URL/health" 2>/dev/null)" = "200" ] \
    || { echo "[run_bench] serve 미가동(:$PORT/health≠200). recipe/compose 로 먼저 기동하세요." >&2; exit 3; }
  docker ps --filter "name=$CTR" --filter status=running -q | grep -q . \
    || { echo "[run_bench] 컨테이너 $CTR 미실행" >&2; exit 3; }
else
  BASE_URL="${HOST_ENDPOINT%/}"
  echo "[run_bench] native precheck $BASE_URL/health"
  [ "$(curl "${SERVE_CURL_ARGS[@]}" -s -m 5 -o /dev/null -w '%{http_code}' "$BASE_URL/health" 2>/dev/null)" = "200" ] \
    || { echo "[run_bench] native serve 미가동($BASE_URL/health≠200). native producer로 먼저 기동하세요." >&2; exit 3; }
fi

case "$BACKEND" in
  openai-chat) ENDPOINT=/v1/chat/completions ;;
  openai)      ENDPOINT=/v1/completions ;;
  "") echo "[run_bench] ERROR --backend 는 필수다(기본값 없음 · 2026-09-07)." >&2
      echo "  요청 포맷은 TPOT 을 바꾸는 1급 측정 축이다 — 기본값이 이기면 그 축이 침묵한다." >&2
      echo "  harmony 계열(gpt-oss)은 **완결 엔드포인트** --backend openai 로 재라." >&2
      echo "  chat 을 의도했다면 --backend openai-chat 을 **명시**하라." >&2
      exit 2 ;;
  *) echo "[run_bench] 알 수 없는 --backend: $BACKEND (openai-chat|openai)" >&2; exit 2 ;;
esac

# ── 측정 엔드포인트의 **출처 표시**(헌법 §결정론 규율). 값 옆에 어떻게 정해졌는지를 둔다.
BACKEND_SOURCE="declared(--backend)"

# ── harmony 계열 × chat 엔드포인트 = 측정 무효 (2026-09-05 · 주석을 집행으로 승격) ──
#   위 BACKEND 주석(2026-09-01)이 "harmony 는 chat 에서 ignore_eos 가 무력하다"를 이미 적어
#   두었는데 **집행하는 코드가 없었다**. 그 결과 오늘 캠페인 1 A0 가 기본값 openai-chat 으로
#   측정돼 서버 harmony 파서가 16건 중 4건을 깼고(`HarmonyError: Unexpected token 200002 while
#   expecting start token 200006`) error_rate 0.25 로 measurement_void 가 됐다. 주석은 사람이
#   읽어야 작동하고, 사람은 기본값을 그대로 쓴다.
#   신호는 모델 이름이 아니라 **트리플렛 러너가 선언한 reasoning parser** 다 — 이름 매칭은
#   새 harmony 모델을 놓치고, 러너 선언은 그 모델을 실제로 어떻게 서빙 중인지 말한다.
#   부재는 통과다(러너가 없거나 harmony 가 아니면 이 가드는 무동작).
#   ★ 2026-09-07: 신호를 **둘**로 늘린다. 러너 선언만 보면 러너가 그 플래그를 방출하지 않는
#   구성(캠페인 ⑦ 전 셀이 그랬다)에서 가드가 조용히 무동작한다 — "부재는 통과" 가 침묵 폴백이
#   되는 자리다. 두 번째 신호는 **엔진 로그 실측**이다: 실제로 뜬 서버가 harmony 파서를 물고
#   있는지는 그 로그가 말한다(선언이 아니라 관측).
_RUNNER="$REPO/output/$TOPO/configs/$CFGFILE.sh"
_HARMONY=0; _HARMONY_SRC=""
if [ -f "$_RUNNER" ] && grep -qE -- '--reasoning-parser[= ]+openai_gptoss' "$_RUNNER"; then
  _HARMONY=1; _HARMONY_SRC="declared(runner --reasoning-parser openai_gptoss)"
elif [ "$SERVE_PLANE" = "docker" ] && docker logs "$CTR" 2>&1 | tail -2000 \
     | grep -qEi 'reasoning[_-]parser.*(openai_gptoss|gpt.oss)|harmony'; then
  _HARMONY=1; _HARMONY_SRC="measured(engine log)"
fi
[ "$_HARMONY" = 1 ] && BACKEND_SOURCE="$BACKEND_SOURCE · harmony=$_HARMONY_SRC"
if [ "$BACKEND" = "openai-chat" ] && [ "$_HARMONY" = 1 ]; then
  echo "[run_bench] harmony 신호 출처: $_HARMONY_SRC" >&2
  echo "[run_bench] 거부: harmony 계열을 chat 엔드포인트로 재려 한다." >&2
  echo "  chat 에서는 --ignore-eos 가 무력하고(harmony stop 토큰이 EOS 와 별개), 서버 harmony 파서가" >&2
  echo "  스트림 중 깨져 요청이 errored 로 빠진다 → TPOT 왜곡 또는 measurement_void." >&2
  echo "  → --backend openai (완결 엔드포인트 /v1/completions) 로 재라." >&2
  exit 2
fi

if [ "$SERVE_PLANE" = native ] && [ "$TOOL" = guidellm ]; then
  bench_native_resource_check
fi

# ── 도구별 실행 ────────────────────────────────────────────────────────────────
#   두 분기는 **같은 게이트를 이미 통과한 뒤** 갈라진다(Flag/A2A · envfile · health · 컨테이너 생존).
#   게이트를 분기 안으로 복제하지 않는 것이 요점이다 — 정책 술어가 위 블록을 **원문 그대로 뽑아
#   실행**하며 검증하므로, 복제본은 검증되지 않는 두 번째 게이트가 된다.
bench_with_vllm(){
  local RFN="ab_bench_${CONFIG}.json"
  if [ "$SERVE_PLANE" = "docker" ]; then
    echo "[run_bench] bench(vllm/docker): ctr=$CTR inport=$INPORT model=$MODEL_NAME conc=$CONC in=$ILEN out=$OLEN n=$NPROMPTS warmup=$WARMUPS backend=$BACKEND endpoint=$ENDPOINT"
    # 컨테이너 **안**에서 도는 클라이언트다 — 호스트 포트($PORT)가 아니라 컨테이너 포트($INPORT)로 붙는다.
    #   (2026-11-16: yaml port 에 호스트 포트를 넣던 생성기 결함 F1 이 컨테이너를 호스트 포트로 리슨시켜 이 경로를 가려 왔다)
    docker exec "$CTR" bash -lc "cd /tmp && vllm bench serve \
    --backend $BACKEND --base-url http://localhost:$INPORT --endpoint $ENDPOINT \
    --model '$MODEL_NAME' --tokenizer '$MODEL_PATH' --trust-remote-code \
    --dataset-name random --random-input-len $ILEN --random-output-len $OLEN --random-range-ratio 0 \
    --num-prompts $NPROMPTS --max-concurrency $CONC --request-rate inf --ignore-eos --num-warmups $WARMUPS --temperature 0 \
    --save-result --result-dir /tmp --result-filename '$RFN'" \
      || { echo "[run_bench] vllm bench serve 실패" >&2; docker exec "$CTR" bash -lc "tail -5 /tmp/$RFN 2>/dev/null" || true; return 4; }
    docker exec "$CTR" cat "/tmp/$RFN" > "$BJSON"
  else
    # Use the host client from the verified producer attachment.
    local tokenizer="$MODEL_PATH"
    if [ "$TOPO" = single ]; then
      tokenizer="$(bench_native_model_path)" || return 3
    else
      bench_verify_native_attachment || return 3
    fi
    echo "[run_bench] bench(vllm/native): endpoint=$BASE_URL model=$MODEL_NAME conc=$CONC in=$ILEN out=$OLEN n=$NPROMPTS warmup=$WARMUPS backend=$BACKEND"
    NO_PROXY=127.0.0.1 no_proxy=127.0.0.1 "$CLIENT_VLLM" bench serve --backend "$BACKEND" --base-url "$BASE_URL" --endpoint "$ENDPOINT" \
      --model "$MODEL_NAME" --tokenizer "$tokenizer" --trust-remote-code \
      --dataset-name random --random-input-len "$ILEN" --random-output-len "$OLEN" --random-range-ratio 0 \
      --num-prompts "$NPROMPTS" --max-concurrency "$CONC" --request-rate inf --ignore-eos --num-warmups "$WARMUPS" --temperature 0 \
      --save-result --result-dir "$OUTDIR" --result-filename "${BJSON##*/}" \
      || { echo "[run_bench] native vllm bench serve 실패" >&2; return 4; }
  fi
}

# GuideLLM runs in its own client environment. 이 스킬의 "기동하지 않는다" 불변식의 목적어는 **추론 서버**이며,
#   측정 도구 컨테이너는 teardown 계약 하에 이 스킬이 소유한다(SKILL.md §8).
#   소유 기준은 기동이 아니라 정리다 — 실질 실패모드는 "누가 띄웠나"가 아니라 "크래시가 컨테이너를
#   흘렸나"이므로 explorer run_trial 의 `finally: docker rm -f` 선례를 그대로 이식한다.
native_guidellm_cleanup() {
  if [ -n "$NATIVE_GUIDELLM_PID" ]; then
    # The phase has a private process group. Cover a signal arriving before setsid.
    if ! kill -TERM -- "-$NATIVE_GUIDELLM_PID" 2>/dev/null; then
      kill -TERM "$NATIVE_GUIDELLM_PID" 2>/dev/null || true
    fi
    wait "$NATIVE_GUIDELLM_PID" 2>/dev/null || true
  fi
  if [ -n "$NATIVE_GUIDELLM_WORK_DIR" ]; then
    if ! rm -rf -- "$NATIVE_GUIDELLM_WORK_DIR"; then
      echo "[run_bench] ERROR could not clean native workspace: $NATIVE_GUIDELLM_WORK_DIR" >&2
      return 4
    fi
  fi
}

native_guidellm_phase() {
  local rc=0
  setsid --wait "$@" < /dev/null 9>&- &
  NATIVE_GUIDELLM_PID=$!
  wait "$NATIVE_GUIDELLM_PID" || rc=$?
  NATIVE_GUIDELLM_PID=""
  return "$rc"
}

bench_with_guidellm(){
  # 예산 유효성은 **인자 평면**이 이미 쳤다(위 case). 여기서 다시 적으면 두 벌이 갈라진다.
  local PINJSON IMAGE PRC GL_VERSION
  # 버전은 **선언**이면 그것을, 아니면 **벤치 직전**에 상류 최신 릴리즈를 조회해 쓴다(2026-12-08 · plan_26120817 D7).
  #   종전 기본(기록의 default_version = 마지막 스테이징분)은 상류가 v0.8.1 인데 0.7.3 으로 재게 했다 — 걷어냈다.
  #   조회 실패 = fail-closed(기억한 버전으로 떨어지지 않는다). 스윕은 진입에서 한 번 정해 레벨마다 같은 값을 넘긴다.
  local BENCH_TOOL_VERSION=""
  declare -F bench_resolve_tool_version >/dev/null || source "$SDIR/bench_serve.sh"
  bench_resolve_tool_version || return 2
  local VERARG=(--tool-version "$BENCH_TOOL_VERSION")
  local BENCH_TOOL_JSON="$OUTDIR/bench_tool_${CONFIG}.json"
  local ABS_OUTDIR TOKSTAGE TOK_ARG OUTPUT_ARG DATA_ROWS
  ABS_OUTDIR="$(cd "$OUTDIR" && pwd)" || return 2
  if [ "$SERVE_PLANE" = "native" ]; then
    NATIVE_GUIDELLM_PID=""; NATIVE_GUIDELLM_WORK_DIR=""
    trap native_guidellm_cleanup EXIT
    trap 'exit 129' HUP
    trap 'exit 130' INT
    trap 'exit 143' TERM
    set +m
    NATIVE_GUIDELLM_WORK_DIR="$(mktemp -d "$ABS_OUTDIR/.guidellm.XXXXXXXX")" || return 2
    export NATIVE_GUIDELLM_WORK_DIR
    export NATIVE_GUIDELLM_CLIENT="$CLIENT_GUIDELLM"
    export NATIVE_GUIDELLM_RUNNER
    export NATIVE_GUIDELLM_BUDGET_MIB="$BENCH_BUDGET_MIB"
    native_guidellm_phase bash "$SDIR/bench_shell.sh" native-tool-version "$BENCH_TOOL_VERSION" \
      > "$NATIVE_GUIDELLM_WORK_DIR/version" || return 2
    read -r GL_VERSION < "$NATIVE_GUIDELLM_WORK_DIR/version" || return 2
    TOKSTAGE="$NATIVE_GUIDELLM_WORK_DIR/tok"
    DATA_ROWS="$ABS_OUTDIR/dataset_rows.jsonl"
    local tok_json output_json
    tok_json="$(printf '%s' "$TOKSTAGE" | bash "$SDIR/bench_shell.sh" json-escape-stdin)" || return 2
    output_json="$(printf '%s' "$NATIVE_GUIDELLM_WORK_DIR/report.json" | bash "$SDIR/bench_shell.sh" json-escape-stdin)" || return 2
    TOK_ARG="{\"kind\":\"huggingface_auto\",\"model\":$tok_json}"
    OUTPUT_ARG="{\"kind\":\"json\",\"path\":$output_json}"
  else
  PINJSON="$(bash "$SDIR/resolve_bench_tool.sh" --tool guidellm "${VERARG[@]}" --json 2>/dev/null)"; PRC=$?
  if [ "$PRC" != "0" ]; then
    bash "$SDIR/resolve_bench_tool.sh" --tool guidellm "${VERARG[@]}" >/dev/null  # 사유는 stderr 로
    echo "[run_bench] 측정 도구 해소 실패(rc=$PRC) — 실행하지 않는다" >&2
    return "$PRC"
  fi
  IMAGE="$(printf '%s' "$PINJSON" | bash "$SDIR/bench_shell.sh" image-ref)"
  # ★ 런별 기록(2026-09-05 · 축 A): 무엇으로 쟀는지를 산출물에 남긴다. digest 게이트를 걷어낸
  #   대신 **실제로 돈 이미지의 digest** 가 vault 에 남아 리포트·인증서가 그것을 인용한다.
  printf '%s' "$PINJSON" | GL_ENDPOINT="$ENDPOINT" GL_BACKEND_SOURCE="$BACKEND_SOURCE" \
    GL_OUT="$BENCH_TOOL_JSON" bash "$SDIR/bench_shell.sh" tool-sidecar
  TOKSTAGE="$ABS_OUTDIR/.tokstage"
  DATA_ROWS=/out/dataset_rows.jsonl
  TOK_ARG="kind=huggingface_auto,model=/tok"
  OUTPUT_ARG="kind=json,path=/out/$(basename "$BJSON")"
  fi

  # 토크나이저는 **호스트 경로**가 필요하다. serve 컨테이너 안의 /app/models/... 를 manifest 의
  # 모델 루트로 되돌린다. 되돌리지 못하면 추측하지 않고 멈춘다.
  local NAS HOSTTOK
  if [ "$SERVE_PLANE" = native ] && [ "$TOPO" = single ]; then
    HOSTTOK="$(bench_native_model_path)" || return 3
  else
  NAS="$(sed -n 's/^[[:space:]]*nas_model_path:[[:space:]]*"\{0,1\}\([^"#]*\)"\{0,1\}.*/\1/p' \
          "$REPO/output/$TOPO/manifest.yaml" 2>/dev/null | head -1 | sed 's/[[:space:]]*$//')"
  # /app/quant_models/* 도 되돌린다(2026-09-10 · camp-26090918): NVFP4/FP4 계열은 별도 NAS
  #   루트(manifest.quant_model_path)라 /app/models 매핑만 있으면 호스트 경로가 어긋나
  #   "토크나이저 부재" 로 죽는다 — 침묵 누락 배선. 미선언 manifest 에서 quant 경로가 오면
  #   추측하지 않고 멈춘다(nas 폐백 금지 — 경로가 틀리면 벤치가 아니라 배선이 틀린 것).
  local QUANT
  QUANT="$(sed -n 's/^[[:space:]]*quant_model_path:[[:space:]]*"\{0,1\}\([^"#]*\)"\{0,1\}.*/\1/p'           "$REPO/output/$TOPO/manifest.yaml" 2>/dev/null | head -1 | sed 's/[[:space:]]*$//')"
  local CUSTOM_ROOT=""
  # CUSTOM roots come from the shared ledger, including offline verdicts.
  if [[ -f "$REPO/output/$TOPO/manifest.yaml" ]] && grep -Eq "^model_source:[[:space:]]*['\"]?custom" "$REPO/output/$TOPO/manifest.yaml"; then
    CUSTOM_ROOT="$(bash "$REPO/skills/upstream-version-watch/scripts/check_smoke_model.sh" --custom-mount-root "$REPO/output/$TOPO")" || return 2
    [[ "$CUSTOM_ROOT" == /* ]] || return 2
    NAS="$CUSTOM_ROOT"
  fi
  # The running single-node container is authoritative for CUSTOM mounts too.
  # Require exactly one bind mount for each destination; never guess a root.
  if [ "$SERVE_PLANE" = docker ] && [ "$TOPO" = single ]; then
    local _mounts _root
    _mounts="$(docker inspect --format '{{range .Mounts}}{{if eq .Type "bind"}}{{.Destination}}{{"\t"}}{{.Source}}{{"\n"}}{{end}}{{end}}' "$CTR")" || return 2
    _root="$(printf '%s\n' "$_mounts" | awk -F '\t' '$1 == "/app/models" {n++; v=$2} END {if (n == 1) print v}')"
    [ -n "$_root" ] || { echo '[run_bench] ERROR /app/models bind mount missing or ambiguous' >&2; return 2; }
    [[ -z "$CUSTOM_ROOT" || "$_root" == "$CUSTOM_ROOT" ]] || { echo "CUSTOM mount differs from ledger" >&2; return 2; }
    NAS="$_root"
    _root="$(printf '%s\n' "$_mounts" | awk -F '\t' '$1 == "/app/quant_models" {n++; v=$2} END {if (n == 1) print v}')"
    QUANT="$_root"
  fi
  case "$MODEL_PATH" in
    /app/models/*) HOSTTOK="${NAS%/}/${MODEL_PATH#/app/models/}" ;;
    /app/quant_models/*)
      [ -n "$QUANT" ] || { echo "[run_bench] ERROR manifest 의 quant_model_path 부재 — /app/quant_models 매핑 불가" >&2; return 2; }
      HOSTTOK="${QUANT%/}/${MODEL_PATH#/app/quant_models/}" ;;
    *)             HOSTTOK="$MODEL_PATH" ;;
  esac
  if [ "$SERVE_PLANE" = "docker" ] || [[ "$MODEL_PATH" = /app/models/* ]]; then
    [ -n "$NAS" ] || { echo "[run_bench] ERROR manifest 의 nas_model_path 를 읽지 못했다 — 토크나이저 호스트 경로를 추측하지 않는다" >&2; return 2; }
  fi
  fi
  [ -d "$HOSTTOK" ] || { echo "[run_bench] ERROR 토크나이저 호스트 경로 부재: $HOSTTOK" >&2; return 2; }

  # ★ 토크나이저 전용 스테이징(2026-09-09 · 침묵 누락 배선): 모델 디렉터리를 통째로 /tok 에 마운트하면
  #   GuideLLM 의 번들 transformers 가 config.json 의 커스텀 model_type(예: deepseek_v4)을 파싱하다
  #   KeyError→AttributeError 로 죽는다(토큰화엔 config 가 불필요한데 죽는, 측정 아닌 도구 결함).
  #   토큰화 파일만 복사해 마운트한다 — config.json 은 **의도적으로 제외**(모델 설정 위조가 아니라
  #   클라이언트 토크나이저의 필요집합이다). 전 모델 공통 경로라 기성 모델 동작도 불변이다.
  if [ "$SERVE_PLANE" = "docker" ]; then rm -rf "$TOKSTAGE"; fi
  mkdir -p "$TOKSTAGE" || return 2
  local _tf _copied=0
  for _tf in tokenizer.json tokenizer_config.json vocab.json merges.txt \
             special_tokens_map.json added_tokens.json chat_template.jinja; do
    [ -f "$HOSTTOK/$_tf" ] && { cp "$HOSTTOK/$_tf" "$TOKSTAGE/" || return 2; _copied=$((_copied+1)); }
  done
  [ "$_copied" -ge 2 ] || { echo "[run_bench] ERROR 토크나이저 파일 스테이징 실패(${_copied}개): $HOSTTOK" >&2; return 2; }
  # ★ 원격 코드 토크나이저(2027-01-01 · camp-26123121 MiniCPM-o-5_5 `MiniCPMOTokenizerFast`): tokenizer_config 의
  #   auto_map.AutoTokenizer 가 체크포인트 모듈을 가리키면 그 모듈 파일**만** 스테이징하고 trust_remote_code 로 읽는다.
  #   종전에는 모듈도 플래그도 없어 GuideLLM 이 "contains custom code … trust_remote_code=True" 로 죽었다(측정 0).
  #   신뢰 범위는 늘지 않는다 — 서빙 yaml 이 trust-remote-code 를 선언한 모델에서만 연다(선언 없으면 멈춘다).
  local _remote_mods _m
  _remote_mods="$(bash "$SDIR/bench_shell.sh" tokenizer-remote-modules "$TOKSTAGE/tokenizer_config.json")" || return 2
  if [ -n "$_remote_mods" ]; then
    grep -Eq '^trust-remote-code:[[:space:]]*true[[:space:]]*$' "$CFGYAML" || {
      echo "[run_bench] ERROR 토크나이저가 원격 코드($(echo $_remote_mods))를 요구하지만 서빙 yaml 이 trust-remote-code 를 선언하지 않았다: $CFGYAML" >&2; return 2; }
    for _m in $_remote_mods; do
      [ -f "$HOSTTOK/$_m.py" ] || { echo "[run_bench] ERROR auto_map 모듈 파일 부재: $HOSTTOK/$_m.py" >&2; return 2; }
      cp "$HOSTTOK/$_m.py" "$TOKSTAGE/" || return 2
      _copied=$((_copied+1))
    done
    if [ "$SERVE_PLANE" = "native" ]; then
      TOK_ARG="{\"kind\":\"huggingface_auto\",\"model\":$tok_json,\"load_kwargs\":{\"trust_remote_code\":true}}"
    else
      TOK_ARG='{"kind":"huggingface_auto","model":"/tok","load_kwargs":{"trust_remote_code":true}}'
    fi
    echo "[run_bench] 토크나이저 원격 코드(auto_map): $(echo $_remote_mods) → 스테이징 + load_kwargs.trust_remote_code (서빙 yaml trust-remote-code 와 같은 신뢰)"
  fi

  # warmup 단위 변환. vLLM 은 **요청 수**로, GuideLLM 은 **비율/시간**으로 warmup 을 센다.
  # 같은 숫자를 그대로 넘기면 "2 요청"이 "2 초"가 되어 조용히 다른 것을 잰다 — 비율로 옮기고
  # 총 요청을 warmup 만큼 늘려 **집계 대상 수를 보존**한다(근사이며, 실제 집계 수는 산출물이 밝힌다).
  local TOTAL_REQ WARM_FRAC
  TOTAL_REQ=$(( NPROMPTS + WARMUPS ))
  WARM_FRAC="$(bash "$SDIR/bench_shell.sh" warm-fraction "$WARMUPS" "$TOTAL_REQ")" || return 2

  # ── 벤치 진입 예산 게이트(2026-09-11 신설 · plan_26091108 R3) ─────────────────────────
  #   ★ 종전에는 **끊겨 있었다**: 이 컨테이너는 `--memory ${BENCH_BUDGET_MIB}m` 하드 제한을
  #     갖는데, 서빙 예산 선언은 `weights+kv+overhead` 만 파생하고 벤치 몫을 잇는 코드가 0 건이었다.
  #     그 결과 camp-26090918 의 `fp8-bf-262k-mmp` 은 **서빙에 성공하고 벤치에서 죽었다**
  #     (바닥 15,280 − 8,192 = 7,088 < 절대밴드 10,240).
  #   ★ 위상: serve overhead 에 **더하지 않는다.** 이 컨테이너는 로드 시점에 상주하지 않으므로
  #     로드 게이트에 상주분으로 넣으면 그만큼 과보수적으로 틀려 뜰 수 있는 셀을 죽인다.
  #     묻는 자리는 **여기**(벤치 진입)이고, 묻는 것은 "지금 선언된 바닥에서 이 몫을 빼도
  #     절대밴드가 남는가" 다.
  #   ★ 노드: GuideLLM 은 `--network host` 로 `localhost:$PORT` 에 붙으므로 **API 서버가 뜬
  #     노드에만** 존재한다(multi 에서는 메인). 그래서 이 노드의 선언만 본다 — 양 노드에
  #     같은 몫을 반영하면 서브 예산이 없는 비용을 계상한다.
  if [ "$SERVE_PLANE" = "docker" ]; then
  # 메인 = terraforming_node 정본 자리 · 서브 = render_sub_env 배달 자리(runtime/node_blackbox) — 세션 런처가 있는 쪽.
  local _BB_DIR="$REPO/skills/terraforming_node/scripts/node_blackbox" _bb_c
  for _bb_c in "$REPO/runtime/node_blackbox" "$REPO/skills/terraforming_node/scripts/node_blackbox"; do
    if [ -f "$_bb_c/blackbox_session.sh" ]; then _BB_DIR="$_bb_c"; break; fi
  done
  local _SESSION_SH="$_BB_DIR/blackbox_session.sh"
  local _PREFLIGHT="$REPO/skills/upstream-version-watch/scripts/budget_preflight.sh"
  if [ -f "$_BB_DIR/node_identity.sh" ] && [ -f "$_SESSION_SH" ] && [ -f "$_PREFLIGHT" ]; then
    local _NID _NDIR _BSTAT _BRC _FLOOR
    if _NID="$(bash "$_BB_DIR/node_identity.sh" --resolve --repo "$REPO" 2>/dev/null)" && [ -n "$_NID" ]; then
      _NDIR="$REPO/docs/logs/$_NID"
      _BSTAT="$(bash "$_SESSION_SH" --node-dir "$_NDIR" budget-status --now "$(date -u +%FT%TZ)" 2>/dev/null)"; _BRC=$?
      if [ "$_BRC" = "0" ]; then
        _FLOOR="$(printf '%s' "$_BSTAT" | bash "$SDIR/bench_shell.sh" floor-mib 2>/dev/null)"
        if [ -n "$_FLOOR" ]; then
          if ! "$_PREFLIGHT" --floor-mib "$_FLOOR" --bench-budget-mib "$BENCH_BUDGET_MIB" --manifest "$REPO/output/$TOPO/manifest.yaml"; then
            echo "[run_bench] STOP(벤치 예산 게이트): 이 몫으로 벤치를 띄우면 서빙이 사정거리에 든다." >&2
            echo "[run_bench]   벤치를 **시작하지 않았다**. --bench-budget-mib 를 위 상한 이하로 낮추거나" >&2
            echo "[run_bench]   KV 절대클램프를 낮춰 바닥을 올려라(그래야 둘 다 산다)." >&2
            return 5
          fi
          # 선언이 벤치 도중 만료되면 워치독은 옛 규칙(무제한 arm)으로 돌아간다. 시계만 민다
          #   — 바닥은 건드리지 않는다(원 산출 provenance 보존).
          bash "$_SESSION_SH" --node-dir "$_NDIR" renew-budget --now "$(date -u +%FT%TZ)" \
            >/dev/null 2>&1 || echo "[run_bench] ⚠ 예산 TTL 갱신 실패 — 벤치 도중 만료 위험" >&2
        fi
      else
        # 부재는 침묵이 아니다 — 선언 없이 뜬 서빙 위에서 재고 있다는 사실을 남긴다.
        echo "[run_bench] ⚠ 이 노드($_NID)에 서빙 예산 선언이 없다 — 벤치 진입 게이트를 적용할 수 없다." >&2
        echo "[run_bench]   서빙이 무보호로 떴다는 뜻이고, 벤치 컨테이너가 그 위에 얹힌다." >&2
      fi
    fi
  fi
  fi  # docker serve-budget inspection

  # ── 데이터셋 입력(2026-10-16 · plan_26101614) — 벤치 예산 게이트 **뒤**(전처리 컨테이너도 같은 상한 아래에서 돈다) ──
  #   synthetic = 개정 전과 바이트 동일한 --data 인자(회귀 없음 · 합격 A1). 실제 데이터셋은 스윕당 1회 오프라인 전처리
  #   (그 모델 토크나이저 = 위 TOKSTAGE) → 이 런 번호의 겹치지 않는 행을 /out 에 두고 json_file 로 읽는다.
  #   출처 사이드카 dataset_<config>.json 은 synthetic 도 쓴다(신규 발행분 출처 항상 기록 · U10).
  local DKIND DATA_ARG
  local DATA_EXTRA=()
  DKIND="$(bash "$SDIR/bench_shell.sh" dataset-kind "$DATASET_SPEC")" \
    || { echo "[run_bench] ERROR --dataset-spec 을 읽지 못했다: $DATASET_SPEC" >&2; return 2; }
  if [ "$DKIND" = "synthetic" ]; then
    DATA_ARG="kind=synthetic_text,prompt_tokens=$ILEN,output_tokens=$OLEN"
    local sidecar="$OUTDIR/dataset_${CONFIG}.json"
    if [ "$SERVE_PLANE" = "native" ]; then sidecar="$NATIVE_GUIDELLM_WORK_DIR/dataset.json"; fi
    bash "$SDIR/dataset_prep.sh" synthetic-sidecar --input-len "$ILEN" --output-len "$OLEN" \
      --sidecar "$sidecar" || return 2
    if [ "$SERVE_PLANE" = "native" ]; then
      mv -fT -- "$sidecar" "$OUTDIR/dataset_${CONFIG}.json" || return 4
    fi
  else
    [ -n "$DATASET_CACHE" ] && [ -n "$DATASET_RUN_INDEX" ] || {
      echo "[run_bench] ERROR 실제 데이터셋(dataset_kind=$DKIND)에는 --dataset-cache 와 --dataset-run-index 가 필수다(sweep_bench 가 넘긴다)" >&2
      return 2; }
    local cache="$DATASET_CACHE" label="$MODEL_PATH"
    local prep=(bash "$SDIR/dataset_prep.sh" prepare --image "${IMAGE:-}")
    local slice_out="$ABS_OUTDIR/dataset_rows.jsonl" slice_sidecar="$OUTDIR/dataset_${CONFIG}.json"
    if [ "$SERVE_PLANE" = "native" ]; then
      cache="$DATASET_CACHE/native-guidellm"
      mkdir -p "$cache" || return 4
      exec 9>"$cache/.lock" || return 4
      # Hold the lock through slicing, with no lock FD in the GuideLLM child.
      native_guidellm_phase flock -x 3 3<&9 || return 4
      prep=(native_guidellm_phase bash "$SDIR/dataset_prep.sh" prepare-native --version "$GL_VERSION")
      label="$MODEL_NAME"
      slice_out="$NATIVE_GUIDELLM_WORK_DIR/dataset_rows.jsonl"
      slice_sidecar="$NATIVE_GUIDELLM_WORK_DIR/dataset.json"
    fi
    "${prep[@]}" --spec "$DATASET_SPEC" --tokstage "$TOKSTAGE" --cache "$cache" \
      --budget-mib "$BENCH_BUDGET_MIB" --input-len "$ILEN" --output-len "$OLEN" \
      || { echo "[run_bench] 데이터셋 전처리 실패 — 측정하지 않는다(합성으로 대체 ✗)" >&2; return 4; }
    bash "$SDIR/dataset_prep.sh" slice --spec "$DATASET_SPEC" --cache "$cache" \
      --run-index "$DATASET_RUN_INDEX" --sweep-salt "$DATASET_SWEEP_SALT" --count "$TOTAL_REQ" --input-len "$ILEN" --output-len "$OLEN" \
      --out "$slice_out" --sidecar "$slice_sidecar" \
      --tokenizer-label "$label" || return 4   # 배포용 출처에는 호스트 경로를 싣지 않는다.
    if [ "$SERVE_PLANE" = "native" ]; then
      exec 9>&-
      mv -fT -- "$slice_out" "$DATA_ROWS" &&
        mv -fT -- "$slice_sidecar" "$OUTDIR/dataset_${CONFIG}.json" || return 4
    fi
    DATA_ARG="$(bash "$SDIR/bench_shell.sh" data-arg json_file "$DATA_ROWS")" || return 4
    local mapper
    mapper="$(bash "$SDIR/bench_shell.sh" column-mapper "$DATASET_SPEC")" || return 4
    DATA_EXTRA=(--data-column-mapper "$mapper")
  fi

  local guide_args=(run
    --backend "kind=openai_http,target=$BASE_URL,model=$MODEL_NAME,request_format=$ENDPOINT,extras={\"ignore_eos\":true}"
    --profile "kind=concurrent,streams=$CONC,warmup=$WARM_FRAC"
    --data "$DATA_ARG" "${DATA_EXTRA[@]}"
    --tokenizer "$TOK_ARG"
    --constraint "kind=max_requests,count=$TOTAL_REQ"
    --output "$OUTPUT_ARG"
    --disable-progress)
  if [ "$SERVE_PLANE" = "native" ]; then
    bench_verify_native_attachment || return 3
    echo "[run_bench] bench(guidellm/native): version=$GL_VERSION supervisor=$NATIVE_GUIDELLM_RUNNER budget=${BENCH_BUDGET_MIB}MiB conc=$CONC in=$ILEN out=$OLEN n=$NPROMPTS(+warm $WARMUPS) endpoint=$ENDPOINT tokstage=${_copied}files"
    local guide_rc=0
    native_guidellm_phase bash "$SDIR/bench_shell.sh" native-tool-run "$REPO" "$TOPO" "$CONFIG" \
      "$NATIVE_RUN_ID" "$NATIVE_CAMPAIGN_ID" "$BENCH_NATIVE_RECORD" -- "${guide_args[@]}" || guide_rc=$?
    if [ "$guide_rc" = "$BENCH_RESOURCE_DECISION_RC" ]; then
      return 8
    elif [ "$guide_rc" != 0 ]; then
      echo "[run_bench] native GuideLLM run failed" >&2
      return 4
    fi
    bench_verify_native_attachment || return 3
    GL_ENDPOINT="$ENDPOINT" GL_BACKEND_SOURCE="$BACKEND_SOURCE" GL_OUT="$NATIVE_GUIDELLM_WORK_DIR/tool.json" \
      bash "$SDIR/bench_shell.sh" native-tool-sidecar "$NATIVE_GUIDELLM_WORK_DIR/report.json" "$GL_VERSION" \
        "$NATIVE_RUN_ID" "$NATIVE_CAMPAIGN_ID" "$NATIVE_PROCESS_ID" || return 4
    mv -fT -- "$NATIVE_GUIDELLM_WORK_DIR/report.json" "$BJSON" &&
      mv -fT -- "$NATIVE_GUIDELLM_WORK_DIR/tool.json" "$BENCH_TOOL_JSON" || return 4
    return 0
  fi

  local GLNAME="guidellm-bench-${CONFIG}-c${CONC}"
  # teardown 계약: 정상·비정상·시그널 어느 경로로 나가도 컨테이너를 남기지 않는다.
  trap 'docker rm -f "$GLNAME" >/dev/null 2>&1 || true' RETURN
  docker rm -f "$GLNAME" >/dev/null 2>&1 || true

  echo "[run_bench] bench(guidellm): image=$IMAGE budget=${BENCH_BUDGET_MIB}MiB conc=$CONC in=$ILEN out=$OLEN n=$NPROMPTS(+warm $WARMUPS) endpoint=$ENDPOINT tokstage=${_copied}files"
  # ★ 호스트 사용자로 돌린다. 이미지 기본 UID(1001)로 두면 산출물 디렉터리에 **쓰지 못해**
  #   벤치를 다 돌고 마지막 저장에서 죽는다(2026-09-04 실측: PermissionError /out/…json —
  #   측정은 성립했는데 기록이 사라지는, 가장 비싼 형태의 실패다).
  #   `chmod 777` 로 여는 대신 UID 를 맞춘다 — 산출물 소유가 호스트 사용자로 남아야
  #   teardown 의 "캐시 소유권 정렬" 단계와도 어긋나지 않는다.
  docker run --rm --name "$GLNAME" --network host \
    --user "$(id -u):$(id -g)" \
    --memory "${BENCH_BUDGET_MIB}m" --memory-swap "${BENCH_BUDGET_MIB}m" \
    -v "$TOKSTAGE:/tok:ro" -v "$ABS_OUTDIR:/out" \
    -e HOME=/tmp -e XDG_CACHE_HOME=/tmp/.cache \
    -e HF_HUB_OFFLINE=1 -e TRANSFORMERS_OFFLINE=1 \
    --entrypoint guidellm "$IMAGE" "${guide_args[@]}" \
    || { echo "[run_bench] guidellm run 실패" >&2; return 4; }
}

# ── 실행 범위 관측 (2026-10-16 · plan_26101622 F2) ────────────────────────────────────
#   ① 엔진 로그는 이 실행이 시작한 시각부터만 담는다(`docker logs --since`). 종전 `tail -800` 은 상주
#      서버에서 **전날·다른 클라이언트 트래픽**까지 덮어(실측: granite level 01 POST 61건 중 이 실행분 18),
#      엔진 로그 파서(engine_gen_throughput_max)와 hint 발췌가 다른 실행의 줄을 이 실행에 귀속했다.
#   ② prefix cache 적중은 엔진 로그의 "Prefix cache hit rate"(최근 요청 창 통계 · 이전 트래픽 포함)가 아니라
#      `/metrics` 카운터의 **실행 전후 차분**으로 잰다 — 같은 프롬프트 반복(중복 샘플링 결함 E2) 같은 측정
#      오염을 기계가 볼 수 있게 한다. 서버 전체 카운터이므로 이 창의 다른 요청도 섞인다 → requests_delta 를
#      함께 적어 섞였는지 읽게 한다. 판정 규칙은 이 값을 쓰지 않는다(기록 전용).
BENCH_SINCE="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
PCJSON="$OUTDIR/prefix_cache_${CONFIG}.json"
_pc_snapshot() {   # stdout: "<queries> <hits> <requests>" · 수집 실패 = 빈 출력(호출부가 unobserved 로 기재)
  curl "${SERVE_CURL_ARGS[@]}" -s -m 5 "$BASE_URL/metrics" 2>/dev/null | bash "$SDIR/bench_shell.sh" prefix-snapshot 2>/dev/null
}
PC_BEFORE="$(_pc_snapshot)"

BENCH_TOOL_RC=0
case "$TOOL" in
  vllm)     BJSON="$OUTDIR/bench_${CONFIG}.json";    bench_with_vllm     || BENCH_TOOL_RC=$? ;;
  guidellm) BJSON="$OUTDIR/guidellm_${CONFIG}.json"; bench_with_guidellm || BENCH_TOOL_RC=$? ;;
  *) echo "[run_bench] 내부오류: --tool 값역 검사를 통과한 미지의 값 '$TOOL'" >&2; exit 2 ;;
esac
[ "$BENCH_TOOL_RC" = "0" ] || exit "$BENCH_TOOL_RC"

PC_AFTER="$(_pc_snapshot)"
bash "$SDIR/bench_shell.sh" prefix-record "$PCJSON" "$CONFIG" "$PC_BEFORE" "$PC_AFTER" "$BENCH_SINCE"


if [ "$SERVE_PLANE" = "docker" ]; then
  docker logs --since "$BENCH_SINCE" "$CTR" > "$ELOG" 2>&1 || true
else
  : > "$ELOG"  # native server logs are producer evidence; benchmark does not read host process logs.
fi

# ── 벤치 종료 시 서버 생존 관측 (2026-09-07 · plan_26090715 §5 ⑤-② · 유예 결함 ②) ──────────
#   `RemoteProtocolError` 는 두 원인이 같은 모양으로 나온다: ⓐ 도구가 스트림을 먼저 끊었다
#   (도구 경계 · 면제 대상) ⓑ 엔진이 죽어 스트림이 잘렸다(서버 오류 · 면제 불가).
#   둘을 가르는 절단선은 **벤치가 끝난 시점에 서버가 살아 있었는가** 인데 그 관측이 어디에도
#   기록되지 않았다 — 그래서 엔진 사망 중 잘린 SSE 가 tool_boundary 로 면제되는 역방향
#   fail-open 이 열려 있었다. 관측은 여기서만 할 수 있다(벤치 직후 · 아직 teardown 전).
POST_HEALTH="$OUTDIR/post_health_${CONFIG}.json"
NATIVE_ATTACHMENT_OK=1
_PH_CODE="$(curl "${SERVE_CURL_ARGS[@]}" -s -m 5 -o /dev/null -w '%{http_code}' "$BASE_URL/health" 2>/dev/null || echo 000)"
if [ "$SERVE_PLANE" = "docker" ]; then
  _PH_RUNNING="$(docker inspect -f '{{.State.Running}}' "$CTR" 2>/dev/null || echo unknown)"
  _PH_OOM="$(docker inspect -f '{{.State.OOMKilled}}' "$CTR" 2>/dev/null || echo unknown)"
  _PH_EXIT="$(docker inspect -f '{{.State.ExitCode}}' "$CTR" 2>/dev/null || echo unknown)"
  _PH_ALIVE=false
  [ "$_PH_CODE" = "200" ] && [ "$_PH_RUNNING" = "true" ] && _PH_ALIVE=true
else
  # Native proof is the lifecycle authority. We deliberately do not Docker inspect a host process.
  _PH_RUNNING="not-applicable(native)"; _PH_OOM="not-applicable(native)"; _PH_EXIT="not-applicable(native)"
  bench_verify_native_attachment || NATIVE_ATTACHMENT_OK=0
  _PH_ALIVE=false
  [ "$_PH_CODE" = "200" ] && [ "$NATIVE_ATTACHMENT_OK" = 1 ] && _PH_ALIVE=true
fi
NATIVE_PROVENANCE=""
if [ "$SERVE_PLANE" = native ]; then
  NATIVE_PROVENANCE="  \"native_run_id\": \"$NATIVE_RUN_ID\", \"native_campaign_id\": \"$NATIVE_CAMPAIGN_ID\","
fi
cat > "$POST_HEALTH" <<JSON
{
  "schema_version": 1,
  "provenance": "measured",
  "config": "$CONFIG",
  "checked_after": "bench",
  "serve_plane": "$SERVE_PLANE",
  "host_endpoint": "$BASE_URL",${NATIVE_PROVENANCE:+
$NATIVE_PROVENANCE}
  "server_alive_at_bench_end": $_PH_ALIVE,
  "health_http_code": "$_PH_CODE",
  "container_running": "$_PH_RUNNING",
  "container_oom_killed": "$_PH_OOM",
  "container_exit_code": "$_PH_EXIT",
  "_note": "이 값이 false 면 errored 를 tool_boundary 로 면제할 수 없다 — 엔진이 죽어 잘린 스트림과 도구가 끊은 스트림은 같은 예외로 나온다."
}
JSON
echo "[run_bench] post-bench health: alive=$_PH_ALIVE (http=$_PH_CODE running=$_PH_RUNNING oom=$_PH_OOM exit=$_PH_EXIT)"

[ "$NATIVE_ATTACHMENT_OK" = 1 ] || exit 3
if [ "$SERVE_PLANE" = "native" ] && [ "$TOOL" = "guidellm" ]; then
  native_guidellm_cleanup || exit 4
  trap - EXIT HUP INT TERM
fi

echo "[run_bench] DONE"
echo "BENCH_TOOL=$TOOL"
echo "BENCH_SERVE_PLANE=$SERVE_PLANE"
echo "BENCH_HOST_ENDPOINT=$BASE_URL"
echo "BENCH_ENDPOINT=$ENDPOINT"
echo "BENCH_BACKEND_SOURCE=$BACKEND_SOURCE"
echo "BENCH_JSON=$BJSON"
echo "BENCH_PREFIX_CACHE_JSON=$PCJSON"
echo "ENGINE_LOG=$ELOG"
echo "POST_HEALTH=$POST_HEALTH"
