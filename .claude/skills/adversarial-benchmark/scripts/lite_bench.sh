#!/usr/bin/env bash
# lite_bench.sh — 경량(lite) inform-only 벤치 오케스트레이터 (adversarial-benchmark §5.5 · plan_26071115)
#
# lite = 기본 ON(서빙 성공 시 자동 수행) · inform-only(PASS/FAIL·자동 loop-back ✗ — verdict_rule 미투입).
# 돌고 있는 serve 를 경량 측정한다(기동 안 함 — run_bench.sh 와 동일 경계). full 벤치는 run_bench.sh.
#
# 수집: cold(무-warmup 단일요청 → cold TTFT) + warm burst(N=3·conc=1·warmup 1 → gen t/s) 2회 bench serve
#   + per-node nvidia-smi(통합메모리는 N/A → serve-log 폴백) + /proc/meminfo + master engine-log(KV).
#   multi = 서브 **SSH 읽기전용 probe**(nvidia-smi/proc·meminfo — health 폴링과 동형 관측평면, 재스캔 ✗).
# 산정·표 렌더는 결정론 lite_metrics.py.
#
# ★ 경량 리포트 발행(2026-09-14 · plan_26091407 §4.5 · 사용자 결정 Q4·Q10) — **`--publish-report` 를 줄 때만** 종결부에서
#   `render_report.py --lite-only` 로 `docs/benchmark/bench_report_<YYMMDDHH>[_MM_SS]_<model>_<gpu>_<vllm>.md`(헤더 `mode: lite`
#   · 측정 구성 표 · lite 지표 표)를 발행한다. lite 만 잰 셀의 hint(`hint_map_only`)가 이 문서를 바인딩한다.
#   기본값이 발행하지 않는 이유(자동 경로에 부작용을 만들지 않는다):
#     ① 서빙 성공 직후 자동 lite 핸드오프는 헌법의 **관측·inform-only 한정** 예외다 — 문서 발행이라는 산출을 거기에 얹지 않는다.
#     ② full 스윕(`sweep_bench.sh`)이 이 스크립트를 lite 레그로 부른다. 레그가 리포트를 내면 같은 시간대·같은 조합의 full
#        리포트가 `_MM_SS` 접미로 밀려 인증서와 stem 이 갈라지고, publisher 가 PUBLISH_BENCHMARK_REPORT_CERTIFICATE_STEM_MISMATCH
#        로 거부한다(full 발행 체인이 lite 때문에 깨진다). full 리포트는 lite 표를 이미 품는다(full ⊇ lite).
#     ③ 발행 실패(명명 키 불성립·충돌)가 lite 측정 자체를 실패로 만들지 않게, 요청한 호출에서만 exit 5 로 알린다
#        (측정 산출물 raw/warm/cold/엔진 로그는 그대로 남는다).
#
# ★ lite 판정 = full 의 진입 게이트(2026-09-29 · plan_26092923 · 인터뷰 interview_20260929_132122) — lite ⊂ full.
#   측정 뒤 `lite_metrics --judge` 가 raw 에 `lite_verdict`(PASS | measurement_path_failed | server_failed)를 적고
#   (server_failed 는 `bench_signals server-death` 가 블랙박스 thermal_kill 대조로 thermal_kill 로 세분할 수 있다),
#   이 스크립트의 종료코드는 **그 값에서 파생**한다(0 / 6 / 7 / 9). 단일 권위는 raw 이고 호출부(sweep_bench·인증서 발행기)는
#   raw 부재·어휘 밖 값·모르는 종료코드를 불통과로 읽는다. 종전에는 측정 0건도 rc 0 이었다(D1 · 2026-09-29 실측).
#   행동은 진입 경로가 정한다 — α 서빙 직후 자동 핸드오프는 판정을 **기록·보고만** 한다(인증서 ✗ · 재빌드 ✗ · 헌법 트리거 절).
#   β lite-only 캠페인 셀은 `--publish-report` 로 리포트를, 판정이 PASS 일 때만 lite 등급 인증서를 낸다. γ 강등 셀은 sweep 경로다.
#
# 사용: lite_bench.sh <config_name> [--topology single|multi] [--serve-plane docker|native] [--host-endpoint URL]
#        Native measurement requires --native-run-id ID. Optional attachment paths must match the run.
#        [--client-vllm PATH] [--engine-log PATH] [--burst-n N] [--out-dir DIR] [--no-sub-probe] [--publish-report]
#        [--campaign-cell CELL]
#        다중 엔드포인트: lite_bench.sh <cell> --host-endpoint CFG_A=URL --host-endpoint CFG_B=URL [--simultaneous]
#          [--engine-log CFG=PATH] [--native-run-id CFG=ID] [--native-process-id CFG=ID] (아래 다중 엔드포인트 절)
#   --campaign-cell: 캠페인 셀의 bench phase 를 이 실행이 직접 적는다(측정 진입 = running · 종료 = done/failed · EXIT trap).
#     명시로만 켠다 — broad_search 는 자기 트랜잭션에서 적고 sweep_bench 의 lite 레그는 넘기지 않는다(이중 기록 ✗).
#     2026-10-17(plan_26101722 K5): 끝난 lite 를 phase=running 으로 보고 강제 전환이 버렸다(plan_26101719 E1 관측).
#   --out-dir 미지정 시 raw 자리: α·sweep 레그 = output/<t>/benchlog · β(--publish-report) = output/<t>/benchlog/lite_publish/<config>_<UTC>/
# 종료: 0=lite 통과(요청 시 리포트·lite 인증서 발행 포함) · 2=인자/파일 부재(Native 연결 입력 오류 포함) · 3=serve 미가동 · 4=정체성/Flag 게이트
#       5=리포트·인증서 발행 실패(측정·판정은 남음) · 6=lite 불통과 ① 측정 경로 불성립(하네스) · 7=lite 불통과 ② 서버 응답 실패
#       8=Native 자원 결정 대기 · 9=lite 불통과 ② 중 블랙박스 열벽 사살(thermal_kill · 하네스 PASS · 서빙 FAIL)
set -euo pipefail

CONFIG="${1:?config_name 필요}"; shift || true
TOPO=""; SERVE_PLANE_REQUEST=""; HOST_ENDPOINT=""; CLIENT_VLLM=""; NATIVE_ELOG=""; BURST_N=3; OUTDIR=""; SUB_PROBE=1; BACKEND="openai-chat"; PUBLISH_REPORT=0; CAMPAIGN_CELL=""
NATIVE_RUN_ID=""; NATIVE_CAMPAIGN_ID=""; NATIVE_PROCESS_ID=""
# 다중 엔드포인트(plan_26120919 lane C): `--host-endpoint CONFIG=URL` 반복 = 모델당 엔드포인트 하나. 단일 `--host-endpoint URL` 은 종전 그대로.
MULTI_ENDPOINTS=(); SIMULTANEOUS=0; MULTI_KEYED=()
# ★ 2026-09-01 신설 — run_bench.sh·sweep_bench.sh 와 같은 backend 노브(기본값 동일, 후방호환).
#   왜: harmony 계열(gpt-oss)은 chat 엔드포인트에서 `--ignore-eos` 가 무력해 생성이 조기 종료되고
#   median_tpot 이 크게 부풀려진다. 실측: 같은 서빙에서 lite(chat) 16.43 t/s vs full(completions)
#   34.55 t/s — **같은 인증서 안에서 두 배 넘게 갈렸다**. 세 스크립트 중 여기만 노브가 없으면
#   그 왜곡이 인증서의 lite_* 필드로 그대로 발행된다.
while [ $# -gt 0 ]; do case "$1" in
  --topology) TOPO="$2"; shift 2;;
  --serve-plane)
    case "$SERVE_PLANE_REQUEST:${2:-}" in
      :docker|:native) SERVE_PLANE_REQUEST="$2"; shift 2 ;;
      *) echo "[bench] --serve-plane requires one value, docker or native." >&2; exit 2 ;;
    esac ;;
  --native-run-id|--native-campaign-id|--native-process-id)
    [ -n "${2:-}" ] || { echo "[lite_bench] $1 requires a value" >&2; exit 2; }
    if [ "$1" != --native-campaign-id ] && [[ "$2" =~ ^[A-Za-z0-9._-]+= ]]; then MULTI_KEYED+=("$1" "$2"); shift 2; continue; fi
    case "$1" in
      --native-run-id) NATIVE_RUN_ID="$2";;
      --native-campaign-id) NATIVE_CAMPAIGN_ID="$2";;
      --native-process-id) NATIVE_PROCESS_ID="$2";;
    esac
    shift 2;;
  --host-endpoint)
    if [[ "${2:-}" =~ ^[A-Za-z0-9._-]+=https?:// ]]; then MULTI_ENDPOINTS+=("$2"); else HOST_ENDPOINT="$2"; fi
    shift 2;;
  --simultaneous) SIMULTANEOUS=1; shift;;
  --client-vllm) CLIENT_VLLM="$2"; shift 2;;
  --engine-log)
    if [[ "${2:-}" =~ ^[A-Za-z0-9._-]+= ]] && [ ! -e "${2:-}" ]; then MULTI_KEYED+=("$1" "$2"); else NATIVE_ELOG="$2"; fi
    shift 2;;
  --backend) BACKEND="$2"; shift 2;;
  --burst-n) BURST_N="$2"; shift 2;;
  --out-dir) OUTDIR="$2"; shift 2;;
  --no-sub-probe) SUB_PROBE=0; shift;;
  --publish-report) PUBLISH_REPORT=1; shift;;
  --campaign-cell) CAMPAIGN_CELL="$2"; shift 2;;
  *) echo "[lite_bench] 알 수 없는 인자: $1" >&2; exit 2;;
esac; done
# 측정 출처(결정론 규율 — 출처 표시): 실측이 기본이고, 시험 평면의 shim 은 `LITE_BENCH_PROVENANCE=mock` 으로 스스로 밝힌다(실측인 척 ✗).
LITE_PROVENANCE="${LITE_BENCH_PROVENANCE:-measured}"
case "$LITE_PROVENANCE" in measured|mock|dry-run) ;; *) echo "[lite_bench] LITE_BENCH_PROVENANCE=$LITE_PROVENANCE — measured|mock|dry-run" >&2; exit 2 ;; esac
case "$BACKEND" in
  openai-chat) LITE_ENDPOINT=/v1/chat/completions ;;
  openai)      LITE_ENDPOINT=/v1/completions ;;
  *) echo "[lite_bench] 알 수 없는 --backend: $BACKEND (openai-chat|openai)" >&2; exit 2 ;;
esac

SDIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$SDIR/../../../.." && pwd)"
if [ -z "$TOPO" ]; then
  # resolve_topology checks the local manifest/Card or the main's topology parity.
  _TOPO_RC=0; TOPO="$(bash "$SDIR/resolve_topology.sh" --repo "$REPO")" || _TOPO_RC=$?
  if [ "$_TOPO_RC" = 3 ]; then
    echo "[lite_bench] 토폴로지 사실(manifest) 부재 — 미테라포밍 info-only. terraforming_node 로 HW스캔·검증 먼저." >&2
    exit 4
  elif [ "$_TOPO_RC" != 0 ]; then
    echo "[lite_bench] 토폴로지를 정하지 못했다(위 사유) — info-only(fail-closed). --topology single|multi 로 명시할 수 있다." >&2
    exit 4
  fi
fi
if [ "${#MULTI_ENDPOINTS[@]}" -eq 0 ] && { [ "$SIMULTANEOUS" = 1 ] || [ "${#MULTI_KEYED[@]}" -gt 0 ]; }; then
  echo "[lite_bench] --simultaneous·CONFIG=값 형식 인자는 다중 엔드포인트(--host-endpoint CONFIG=URL 둘 이상)에서만 받는다" >&2; exit 2
fi
# ── 다중 엔드포인트 lite(plan_26120919 lane C · 동시 기동 셀) ─────────────────────────────────────────────────────
#   `--host-endpoint CONFIG=URL` 를 둘 이상 주면 <config_name> 은 **셀 이름**이고 멤버마다 이 스크립트를 단일 모드로 다시 부른다.
#   부하는 엔드포인트마다 단일 lite 와 같다(동시성 1 · in 512 / out 128 · ignore-eos). 기본은 순차(모델별 lite = 2단),
#   `--simultaneous` 는 모든 엔드포인트를 동시에 건다(동시 lite = 3단). 멤버별 raw 가 판정의 단일 권위이고, 집계(최악 판정 ·
#   gen tok/s 합)는 결정론 `bench_signals.sh lite-aggregate` 가 낸다. 종료 = 집계 판정의 lite 종료(0·6·7·9).
#   Native 멤버별 입력은 `--engine-log CONFIG=PATH`·`--native-run-id CONFIG=ID`·`--native-process-id CONFIG=ID` 로 준다.
#   리포트 발행·캠페인 phase 기록은 멤버 단위로 열지 않는다(이름 밀림·이중 기록 ✗) — 셀 기록은 campaign_init identity 가 한다.
if [ "${#MULTI_ENDPOINTS[@]}" -gt 0 ]; then
  if [ "${#MULTI_ENDPOINTS[@]}" -lt 2 ] || [ -n "$HOST_ENDPOINT" ]; then
    echo "[lite_bench] 다중 엔드포인트는 --host-endpoint CONFIG=URL 둘 이상이다(단일 URL 과 섞지 않는다)" >&2; exit 2
  fi
  if [ "$PUBLISH_REPORT" = 1 ] || [ -n "$CAMPAIGN_CELL" ]; then
    echo "[lite_bench] 다중 엔드포인트에서는 --publish-report·--campaign-cell 을 받지 않는다(멤버별 이름 밀림·이중 기록)" >&2; exit 2
  fi
  [ -n "$OUTDIR" ] || OUTDIR="$REPO/output/$TOPO/benchlog/lite_multi/${CONFIG}_$(date -u +%Y%m%dT%H%M%SZ)"
  mkdir -p "$OUTDIR"
  _MODE=sequential; [ "$SIMULTANEOUS" = 1 ] && _MODE=simultaneous
  _keyed() {  # $1=flag $2=config → 그 멤버의 값(없으면 빈 값)
    local i
    for ((i = 0; i < ${#MULTI_KEYED[@]}; i += 2)); do
      if [ "${MULTI_KEYED[i]}" = "$1" ] && [ "${MULTI_KEYED[i+1]%%=*}" = "$2" ]; then printf '%s' "${MULTI_KEYED[i+1]#*=}"; return; fi
    done
  }
  _MCFGS=(); _MPIDS=(); _MRCS=()
  for _spec in "${MULTI_ENDPOINTS[@]}"; do
    _mcfg="${_spec%%=*}"
    for _seen in "${_MCFGS[@]+"${_MCFGS[@]}"}"; do
      [ "$_seen" != "$_mcfg" ] || { echo "[lite_bench] 멤버 '$_mcfg' 가 두 번 선언됐다" >&2; exit 2; }
    done
    _MCFGS+=("$_mcfg")
  done
  _member_args() {  # $1=config $2=url → 전역 _MARGS
    #   URL 은 Native 멤버에게만 넘긴다(docker 평면은 엔드포인트를 그 셀 env 의 SERVING_PORT 에서 파생하고 --host-endpoint 를 거부한다).
    _MARGS=("$1" --topology "$TOPO" --backend "$BACKEND" --burst-n "$BURST_N" --out-dir "$OUTDIR/$1")
    if [ "$SERVE_PLANE_REQUEST" = native ] || [ -n "$(_keyed --native-run-id "$1")" ]; then _MARGS+=(--host-endpoint "$2"); fi
    [ -z "$SERVE_PLANE_REQUEST" ] || _MARGS+=(--serve-plane "$SERVE_PLANE_REQUEST")
    [ "$SUB_PROBE" = 1 ] || _MARGS+=(--no-sub-probe)
    [ -z "$CLIENT_VLLM" ] || _MARGS+=(--client-vllm "$CLIENT_VLLM")
    [ -z "$NATIVE_CAMPAIGN_ID" ] || _MARGS+=(--native-campaign-id "$NATIVE_CAMPAIGN_ID")
    local _f _v
    for _f in --engine-log --native-run-id --native-process-id; do
      _v="$(_keyed "$_f" "$1")"; [ -z "$_v" ] || _MARGS+=("$_f" "$_v")
    done
  }
  echo "[lite_bench] 다중 엔드포인트 ${#MULTI_ENDPOINTS[@]}개 · $_MODE · 엔드포인트당 동시성 1 → $OUTDIR"
  for _spec in "${MULTI_ENDPOINTS[@]}"; do
    _mcfg="${_spec%%=*}"; _member_args "$_mcfg" "${_spec#*=}"; mkdir -p "$OUTDIR/$_mcfg"
    if [ "$_MODE" = simultaneous ]; then
      bash "$SDIR/lite_bench.sh" "${_MARGS[@]}" >"$OUTDIR/$_mcfg/lite_bench.log" 2>&1 &
      _MPIDS+=("$!")
    else
      _rc=0; bash "$SDIR/lite_bench.sh" "${_MARGS[@]}" >"$OUTDIR/$_mcfg/lite_bench.log" 2>&1 || _rc=$?
      _MRCS+=("$_rc")
    fi
  done
  if [ "$_MODE" = simultaneous ]; then
    for _pid in "${_MPIDS[@]}"; do _rc=0; wait "$_pid" || _rc=$?; _MRCS+=("$_rc"); done
  fi
  _AGG_ARGS=(lite-aggregate --cell "$CONFIG" --mode "$_MODE" --out "$OUTDIR/lite_aggregate_${CONFIG}.json")
  for _i in "${!_MCFGS[@]}"; do
    _mcfg="${_MCFGS[_i]}"
    echo "[lite_bench]   멤버 $_mcfg rc=${_MRCS[_i]} · 로그 $OUTDIR/$_mcfg/lite_bench.log"
    tail -2 "$OUTDIR/$_mcfg/lite_bench.log" | sed 's/^/[lite_bench]     /'
    _AGG_ARGS+=(--member "$_mcfg=$OUTDIR/$_mcfg/lite_raw_${_mcfg}.json:${_MRCS[_i]}")
  done
  _AGG_RC=0; _AGG_VERDICT="$(bash "$SDIR/bench_signals.sh" "${_AGG_ARGS[@]}")" || _AGG_RC=$?
  case "$_AGG_RC" in 0|6|7|9) ;; *) echo "[lite_bench] 집계기 실패(rc $_AGG_RC) — 불통과로 읽는다" >&2; _AGG_RC=6 ;; esac
  echo "[lite_bench] DONE  AGG=$OUTDIR/lite_aggregate_${CONFIG}.json  lite_verdict=${_AGG_VERDICT:-부재} (exit $_AGG_RC)"
  case "$_AGG_RC" in 0) exit 0 ;; 7) exit 7 ;; 9) exit 9 ;; *) exit 6 ;; esac
fi
source "$SDIR/bench_serve.sh"
bench_select_serve_plane || exit 2
if [ "$SERVE_PLANE" = docker ]; then
  bench_validate_measurement_serve "${CAMPAIGN_CELL:-$CONFIG}" "$NATIVE_CAMPAIGN_ID" || exit 2
fi
case "$BACKEND" in
  openai-chat) LITE_ENDPOINT=/v1/chat/completions ;;
  openai)      LITE_ENDPOINT=/v1/completions ;;
  *) echo "[lite_bench] 알 수 없는 --backend: $BACKEND (openai-chat|openai)" >&2; exit 2 ;;
esac

# Terraform readiness is manifest/Flag/topology-based. SSH authenticates a provisioned
# endpoint; unsigned Agent Card metadata is not an execution credential.
MC="$REPO/.claude/skills/terraforming_node/scripts/manifest_contract.sh"
# Flag 게이트 런타임(Rust manifest_contract)은 게이트 판정 전에 한 번 확인한다. 게이트 호출은 stdout/stderr 와 상태를 버리고
# 비0 을 모두 info-only 4 로 읽으므로(아래), 실행파일 부재가 "Flag 미발급"으로 가려지지 않게 여기서 안내를 보이고 상태를
# 전파한다. 가용성 확인일 뿐 건강 증명이 아니며, 런타임이 있으면 이후 판정·종료는 종전과 같다(owner 부재는 종전대로 4).
if [ -f "$MC" ]; then
  MANIFEST_CONTRACT_VALIDATE_ONLY=1 bash "$MC" || {
    _MC_RC=$?
    echo "[lite_bench] ERROR 테라포밍-완수 Flag 게이트 런타임(manifest_contract)을 쓸 수 없다 — Flag 미발급이 아니다(위 안내로 빌드한 뒤 다시)." >&2
    exit "$_MC_RC"
  }
fi
if [ ! -f "$MC" ] || ! bash "$MC" --topology "$TOPO" --repo "$REPO" --require-flag >/dev/null 2>&1; then
  echo "[lite_bench] 테라포밍-완수 Flag 또는 topology 준비성 미확인 — info-only(fail-closed)." >&2
  exit 4
fi

if [ "$SERVE_PLANE" = native ]; then
  bench_validate_measurement_serve "${CAMPAIGN_CELL:-$CONFIG}" "$NATIVE_CAMPAIGN_ID" || exit 2
  if [[ ! "$HOST_ENDPOINT" =~ ^https?://[^/[:space:]]+(:[0-9]+)?$ ]] ||
     [ ! -f "$NATIVE_ELOG" ] || [ ! -x "$CLIENT_VLLM" ] || [ -L "$CLIENT_VLLM" ]; then
    echo "[lite_bench] ERROR Native attachment must supply the current endpoint, engine log and host client." >&2
    exit 2
  fi
  bash "$SDIR/bench_shell.sh" native-resource-lite-admit "$REPO" "$TOPO" "$CONFIG" "$NATIVE_RUN_ID" "$NATIVE_CAMPAIGN_ID"
fi

EF="$REPO/output/$TOPO/envs/.env.$CONFIG"
[ -f "$EF" ] || { echo "[lite_bench] envfile 없음: $EF" >&2; exit 2; }
readonly REPO SDIR TOPO CONFIG SERVE_PLANE HOST_ENDPOINT CLIENT_VLLM NATIVE_ELOG
if [ "$SERVE_PLANE" = native ]; then
  readonly BENCH_NATIVE_RECORD NATIVE_RUN_ID NATIVE_CAMPAIGN_ID NATIVE_PROCESS_ID
fi
# shellcheck disable=SC1090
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
  if [ "$CFGFILE" != "$CONFIG" ]; then
    echo "[lite_bench] Native config must match the producer's cell" >&2
    exit 2
  fi
  CTR=""; INPORT=""
fi
CFGYAML="$REPO/output/$TOPO/configs/$CFGFILE.yaml"
[ -f "$CFGYAML" ] || { echo "[lite_bench] config yaml 없음: $CFGYAML" >&2; exit 2; }
MODEL_PATH="$(awk -F': *' '/^model:/{print $2; exit}' "$CFGYAML" | tr -d '[:space:]')"
[ -n "$MODEL_PATH" ] || { echo "[lite_bench] config yaml 의 model: 경로 파싱 실패" >&2; exit 2; }
if [ "$SERVE_PLANE" = native ] && [ "$TOPO" = single ]; then
  MODEL_PATH="$(bench_native_model_path)" || exit 2
fi

# β(--publish-report)의 raw 는 **매 측정 따로** 둔다(2026-09-29 · plan_26092923_58_27). 기본 자리가 α(서빙 직후 자동 핸드오프)와
#   같아 α 가 같은 셀을 다시 재면 β 가 발행한 리포트·인증서의 입력 raw 가 덮였다(testlog_26092923 §4). α·sweep 레그 기본 자리는 그대로다.
if [ -z "$OUTDIR" ] && [ "$PUBLISH_REPORT" = "1" ]; then
  OUTDIR="$REPO/output/$TOPO/benchlog/lite_publish/${CONFIG}_$(date -u +%Y%m%dT%H%M%SZ)"
fi
OUTDIR="${OUTDIR:-$REPO/output/$TOPO/benchlog}"; mkdir -p "$OUTDIR"
WARM="$OUTDIR/lite_warm_${CONFIG}.json"; COLD="$OUTDIR/lite_cold_${CONFIG}.json"
ELOG="$OUTDIR/lite_engine_${CONFIG}.log"; RAW="$OUTDIR/lite_raw_${CONFIG}.json"
# 엔진 로그 **머리** 캡처(2026-10-06 · factcheck F1/F2) — 꼬리(tail -800)는 기동 배너(`Initializing a V1 LLM engine (v…)`)·
#   NCCL env 되읊음(`… set by environment to …`)을 담지 못한다(i5-a-kern 실측: 둘 다 전체 로그 L85~L180 · 꼬리 창 밖).
#   머리 N 줄을 따로 남겨 hint 발행기(evidence._measured_engine_logs_ex)가 이 측정의 배너·env 를 읽게 한다. 머리와 꼬리는 로그가
#   짧으면 겹친다(같은 줄 두 번 — 관측값 dedup 은 소비자 몫) · 머리는 꼬리 창 표지 대상이 아니다. 파일명은 `lite_engine_head_<셀>.log`.
ELOG_HEAD_N=600
ELOG_HEAD="$OUTDIR/lite_engine_head_${CONFIG}.log"
BLOG="$OUTDIR/lite_client_${CONFIG}.log"   # vllm bench serve 출력(판정 입력: 결과 파일 없이 끝났을 때의 사유)
# 이전 측정의 판정 입력이 이번 판정에 섞이지 않게 비운다(부재 = 이번 측정이 쓰지 않았다).
rm -f "$RAW" "$COLD" "$WARM" "$ELOG_HEAD"; : > "$BLOG"

# serve 가동 확인(이 스킬은 기동 안 함).
SERVE_CURL_ARGS=()
[ "$SERVE_PLANE" != native ] || SERVE_CURL_ARGS=(--noproxy '*')
if [ "$SERVE_PLANE" = "docker" ]; then
  BASE_URL="http://localhost:$PORT"
  echo "[lite_bench] precheck $BASE_URL/health"
  [ "$(curl "${SERVE_CURL_ARGS[@]}" -s -m 5 -o /dev/null -w '%{http_code}' "$BASE_URL/health" 2>/dev/null)" = "200" ] \
    || { echo "[lite_bench] serve 미가동(:$PORT/health≠200). recipe/compose 로 먼저 기동." >&2; exit 3; }
  docker ps --filter "name=$CTR" --filter status=running -q | grep -q . \
    || { echo "[lite_bench] 컨테이너 $CTR 미실행" >&2; exit 3; }
else
  BASE_URL="${HOST_ENDPOINT%/}"
  echo "[lite_bench] native precheck $BASE_URL/health"
  [ "$(curl "${SERVE_CURL_ARGS[@]}" -s -m 5 -o /dev/null -w '%{http_code}' "$BASE_URL/health" 2>/dev/null)" = "200" ] \
    || { echo "[lite_bench] native serve 미가동($BASE_URL/health≠200). native producer로 먼저 기동." >&2; exit 3; }
fi

_bench() {  # $1=out.json $2=num-prompts $3=warmups
  if [ "$SERVE_PLANE" = "docker" ]; then
    # 클라이언트는 **서빙 컨테이너 안**에서 돈다 — 주소는 컨테이너 안의 포트(INPORT)다. 호스트 포트($PORT)는
    #   single 의 bridge 포트매핑에서 컨테이너 안에 없다(2026-09-29 plan_26092919 P2 실측: 연결 거부로 측정 0건 ·
    #   232f988 native 평면 도입 때 `localhost:$INPORT` 가 호스트 BASE_URL 로 바뀐 회귀). multi 는 host 네트워크라
    #   INPORT=PORT 로 같은 값이다.
    docker exec "$CTR" bash -lc "cd /tmp && vllm bench serve \
      --backend $BACKEND --base-url http://localhost:$INPORT --endpoint $LITE_ENDPOINT \
      --model '$MODEL_NAME' --tokenizer '$MODEL_PATH' --trust-remote-code \
      --dataset-name random --random-input-len 512 --random-output-len 128 --random-range-ratio 0 \
      --num-prompts $2 --max-concurrency 1 --request-rate inf --ignore-eos --num-warmups $3 \
      --save-result --result-dir /tmp --result-filename 'lite_tmp.json'" \
      && docker exec "$CTR" cat /tmp/lite_tmp.json > "$1"
  else
    NO_PROXY=127.0.0.1 no_proxy=127.0.0.1 "$CLIENT_VLLM" bench serve --backend "$BACKEND" --base-url "$BASE_URL" --endpoint "$LITE_ENDPOINT" \
      --model "$MODEL_NAME" --tokenizer "$MODEL_PATH" --trust-remote-code \
      --dataset-name random --random-input-len 512 --random-output-len 128 --random-range-ratio 0 \
      --num-prompts "$2" --max-concurrency 1 --request-rate inf --ignore-eos --num-warmups "$3" \
      --save-result --result-dir "$(dirname "$1")" --result-filename "$(basename "$1")"
  fi
}

# 캠페인 셀 bench phase(K5). 포맷 소유는 campaign_init 하나이고 노드는 배정에서 파생된다 — 여기는 호출부다.
#   ACTIVE=_bootstrap 이면 writer 가 no-op 이고, writer 실패는 측정을 죽이지 않되 침묵하지 않는다.
_CI="$REPO/.claude/skills/terraforming_node/scripts/campaign_init.sh"
_CAMPAIGN_STARTED=""
_campaign_phase() {  # $1=state(running|done|failed) $2=rc
  local _now; _now="$(date -u +%FT%TZ)"
  local _a=(--phase-set bench --cell "$CAMPAIGN_CELL" --state "$1")
  if [ "$1" = running ]; then _CAMPAIGN_STARTED="$_now"; _a+=(--started-utc "$_now"); else
    _a+=(--started-utc "$_CAMPAIGN_STARTED" --ended-utc "$_now" --proof-predicate "lite_bench exit=$2 (0=lite PASS)")
    if [ "$1" = done ]; then _a+=(--proof-ok --proof-source "lite_bench: $RAW#lite_verdict"); fi
  fi
  bash "$_CI" "${_a[@]}" >&2 \
    || echo "[lite_bench] ⚠ 캠페인 셀 '$CAMPAIGN_CELL' bench phase=$1 기록 실패(위 사유) — 진행표가 낡는다" >&2
}
_campaign_exit() {
  local rc=$?
  if [ "$rc" = 0 ]; then _campaign_phase done 0; else
    _campaign_phase failed "$rc"
    # ② 서버 응답 실패는 셀 상태 writer 가 raw 를 읽어 실패 입력·재발동 제안을 적는다(멱등 · 키 = raw measured_utc).
    if [ "$rc" = 7 ] && [ -s "$RAW" ]; then
      bash "$_CI" --cell-set "$CAMPAIGN_CELL" --outcome measurement_void --lite-raw "$RAW" \
        --utc "$(date -u +%FT%TZ)" >&2 \
        || echo "[lite_bench] ⚠ 셀 상태(lite ② 차감) 기록 실패 — 수동: campaign_init.sh --cell-set $CAMPAIGN_CELL --outcome measurement_void --lite-raw $RAW" >&2
    fi
  fi
  return "$rc"
}
if [ -n "$CAMPAIGN_CELL" ]; then
  _campaign_phase running 0
  trap _campaign_exit EXIT
fi

# 측정시각 — 리포트 이름의 시간 토큰이자 "같은 측정인가" 판정 근거다(doc_naming). 부하를 걸기 직전의 호스트 UTC 를
#   **측정 사실**로 raw 에 남긴다(sweep_bench 의 run 경계 시각과 같은 자격 · 리포트 렌더러는 이 값을 날조하지 않고 요구한다).
MEASURED_UTC="$(date -u +%FT%TZ)"
echo "[lite_bench] cold(단일·warmup0) + warm burst(N=$BURST_N·conc1·warmup1) ..."
bench_verify_native_attachment || exit 3
COLD_RC=0; _bench "$COLD" 1 0 >>"$BLOG" 2>&1 || COLD_RC=$?
[ "$COLD_RC" = 0 ] || { echo "[lite_bench] cold bench 실패(rc $COLD_RC) — 출력 끝:" >&2; tail -5 "$BLOG" >&2; rm -f "$COLD"; }
bench_verify_native_attachment || exit 3
WARM_RC=0; _bench "$WARM" "$BURST_N" 1 >>"$BLOG" 2>&1 || WARM_RC=$?
[ "$WARM_RC" = 0 ] || { echo "[lite_bench] warm bench 실패(rc $WARM_RC) — 출력 끝:" >&2; tail -5 "$BLOG" >&2; rm -f "$WARM"; }
# 측정 창의 끝(열벽 사살 대조의 기록 시각 — 판정에 현재 시각을 쓰지 않는다 · bench_signals server-death).
#   측정시각(MEASURED_UTC · 리포트 이름의 시간 토큰)과 다른 사실이라 서식 인자를 달리 적는다(같은 모양 · 시험 시계가 측정시각 요청만 센다).
MEASURED_END_UTC="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
if [ "$SERVE_PLANE" = "docker" ]; then
  docker logs "$CTR" 2>&1 | tail -800 > "$ELOG" || true
  docker logs "$CTR" 2>&1 | head -n "$ELOG_HEAD_N" > "$ELOG_HEAD" || true   # head 가 일찍 닫아 SIGPIPE — 실패로 읽지 않는다
else
  bench_verify_native_attachment || exit 3
  tail -800 "$NATIVE_ELOG" > "$ELOG" || true
  head -n "$ELOG_HEAD_N" "$NATIVE_ELOG" > "$ELOG_HEAD" || true
fi

# ── 판정 입력: 측정 뒤 두 평면의 health ────────────────────────────────────────────
#   호스트 평면 = precheck 와 같은 주소 · 클라이언트 평면 = 측정 클라이언트가 **도는 자리에서** 본 주소.
#   둘이 갈리면(호스트 200 · 클라이언트 미도달) 요청이 서버에 닿지 못한 것이다 — D1(2026-09-29)이 정확히 그 모양이었다.
HOST_HEALTH_AFTER="$(curl "${SERVE_CURL_ARGS[@]}" -s -m 5 -o /dev/null -w '%{http_code}' "$BASE_URL/health" 2>/dev/null || true)"
if [ "$SERVE_PLANE" = "docker" ]; then
  CLIENT_PLANE_HEALTH="$(docker exec "$CTR" python3 -c "import sys,urllib.request
try:
    print(urllib.request.urlopen('http://localhost:$INPORT/health', timeout=5).status)
except Exception as e:
    print('unreachable')" 2>/dev/null || echo unreachable)"
else
  CLIENT_PLANE_HEALTH="$HOST_HEALTH_AFTER"   # native 클라이언트는 호스트에서 돈다 — 같은 평면
fi
CLIENT_PLANE_HEALTH="$(printf '%s' "$CLIENT_PLANE_HEALTH" | tail -1 | tr -cd '[:alnum:]_')"

# ── per-node readings 수집(읽기전용) ──────────────────────────────────────────
_smi() {  # nvidia-smi 메모리(통합메모리는 N/A 반환 — 값 그대로 캡처, lite_metrics 가 폴백)
  nvidia-smi --query-gpu=memory.used,memory.total --format=csv,noheader,nounits 2>/dev/null \
    | awk -F', *' 'NR==1{print $1"|"$2; exit}'
}
_meminfo() { awk '/MemTotal:/{t=$2} /MemAvailable:/{a=$2} END{print t"|"a}' /proc/meminfo 2>/dev/null; }
# _jnum: 정수만 그대로, 그 외(빈값·"[N/A]"·통합메모리 nvidia-smi 비수치)는 JSON null 로 방어(malformed JSON 차단).
_jnum() { case "$1" in ''|*[!0-9]*) printf null;; *) printf '%s' "$1";; esac; }

MAIN_SMI="$(_smi || true)"; MAIN_MEM="$(_meminfo || true)"
MU="${MAIN_SMI%%|*}"; MT="${MAIN_SMI#*|}"; [ "$MAIN_SMI" = "$MU" ] && { MU=""; MT=""; }
RMT="${MAIN_MEM%%|*}"; RMA="${MAIN_MEM#*|}"

NODES_JSON="{\"role\":\"main\",\"gpu_smi_used_mib\":$(_jnum "$MU"),\"gpu_smi_total_mib\":$(_jnum "$MT"),\"ram_total_kib\":$(_jnum "$RMT"),\"ram_avail_kib\":$(_jnum "$RMA")}"

if [ "$SERVE_PLANE" = "docker" ] && [ "$TOPO" = "multi" ] && [ "$SUB_PROBE" = 1 ]; then
  # 서브 식별 해소(단일계약): env-file > manifest nodes[sub] > 폴백 (multinode_serve_smoke.sh 동형)
  _mf_sub() { local m="$REPO/output/multi/manifest.yaml"; [ -f "$m" ] || return 1
    awk -v f="$1" '
      /^[[:space:]]*-[[:space:]]*role:[[:space:]]*sub([[:space:]]|$|#)/ {in_sub=1; next}
      /^[[:space:]]*-[[:space:]]*role:/ {in_sub=0}
      in_sub && $1==f":" {v=$2; sub(/#.*/,"",v); gsub(/["\047\r]/,"",v); print v; exit}' "$m"; }
  # ↑ 2026-09-23: YAML 따옴표 값(`host: "<sub-ip>"`)을 벗기지 않아 `"cona"@"…"` 로 SSH 해 probe 가 늘 실패했다
  #   (camp-26092301 D1·D2 sub probe_ok=false). multinode_serve_smoke.sh `_mf_node` 와 같은 정규화다.
  SLAVE_IP="${SLAVE_HOST_IP:-$(_mf_sub host)}"
  SSH_USER="${SSH_USER:-$(_mf_sub ssh_user)}"; SSH_USER="${SSH_USER:-$(id -un)}"
  SUB_HOST="${SUB_HOST:-${SSH_USER}@${SLAVE_IP}}"
  SSH="ssh -o BatchMode=yes -o ConnectTimeout=8"
  if [ -n "$SLAVE_IP" ] && $SSH "$SUB_HOST" 'echo ok' >/dev/null 2>&1; then
    S_SMI="$($SSH "$SUB_HOST" "nvidia-smi --query-gpu=memory.used,memory.total --format=csv,noheader,nounits 2>/dev/null | awk -F', *' 'NR==1{print \$1\"|\"\$2; exit}'" 2>/dev/null || true)"
    S_MEM="$($SSH "$SUB_HOST" "awk '/MemTotal:/{t=\$2} /MemAvailable:/{a=\$2} END{print t\"|\"a}' /proc/meminfo" 2>/dev/null || true)"
    SU="${S_SMI%%|*}"; ST="${S_SMI#*|}"; [ "$S_SMI" = "$SU" ] && { SU=""; ST=""; }
    SRT="${S_MEM%%|*}"; SRA="${S_MEM#*|}"
    NODES_JSON="$NODES_JSON,{\"role\":\"sub\",\"probe_ok\":true,\"gpu_smi_used_mib\":$(_jnum "$SU"),\"gpu_smi_total_mib\":$(_jnum "$ST"),\"ram_total_kib\":$(_jnum "$SRT"),\"ram_avail_kib\":$(_jnum "$SRA")}"
  else
    echo "[lite_bench] ⚠ 서브 SSH probe 실패 — 마스터 단독 수집(음성정직 표기)" >&2
    NODES_JSON="$NODES_JSON,{\"role\":\"sub\",\"probe_ok\":false}"
  fi
fi

# 명명 입력(config_name·config_yaml·env_file·manifest)은 경량 리포트가 모델·GPU·버전 축을 **파생**하는 자리다
#   (sweep_bench 조립부와 같은 규칙 · render_report.lite_identity). 값을 여기서 미리 해석하지 않고 경로만 남긴다.
BERR_TAIL="$(tail -c 4000 "$BLOG" 2>/dev/null | bash "$SDIR/bench_shell.sh" json-escape-stdin)"
# 사살 대조 정체(블랙박스 thermal_kill 의 model 과 맞춰 본다): 컨테이너 이름(docker) · 셀 config · served model 이름.
KILL_IDS=""
for _kid in "$CTR" "$CONFIG" "$MODEL_NAME"; do
  [ -n "$_kid" ] || continue
  KILL_IDS="$KILL_IDS${KILL_IDS:+,}$(printf '%s' "$_kid" | bash "$SDIR/bench_shell.sh" json-escape-stdin)"
done
NATIVE_PROVENANCE=""
if [ "$SERVE_PLANE" = native ]; then
  bench_verify_native_attachment || exit 3
  NATIVE_BOOT_ID="$(cat /proc/sys/kernel/random/boot_id)" || exit 2
  [[ "$NATIVE_BOOT_ID" =~ ^[[:xdigit:]-]+$ ]] || exit 2
  NATIVE_PROVENANCE="\"native_boot_id\":\"$NATIVE_BOOT_ID\",\"native_process_id\":\"$NATIVE_PROCESS_ID\",\"native_run_id\":\"$NATIVE_RUN_ID\",\"native_campaign_id\":\"$NATIVE_CAMPAIGN_ID\","
fi
cat > "$RAW" <<JSON
{"provenance":"$LITE_PROVENANCE","topology":"$TOPO","serve_plane":"$SERVE_PLANE","host_endpoint":"$BASE_URL","burst_n":$BURST_N,$NATIVE_PROVENANCE
 "config_name":"$CONFIG","measured_utc":"$MEASURED_UTC","measured_end_utc":"$MEASURED_END_UTC","kill_identities":[$KILL_IDS],"backend":"$BACKEND","endpoint":"$LITE_ENDPOINT",
 "config_yaml":"$CFGYAML","env_file":"$EF","manifest":"$REPO/output/$TOPO/manifest.yaml",
 "bench_warm_json":"$WARM","bench_cold_json":"$COLD","engine_log":"$ELOG","engine_log_head":"$ELOG_HEAD","engine_log_head_lines":$ELOG_HEAD_N,
 "bench_cold_rc":$COLD_RC,"bench_warm_rc":$WARM_RC,"bench_client_log":"$BLOG","bench_stderr_tail":$BERR_TAIL,
 "host_health_after":"$HOST_HEALTH_AFTER","client_plane_health":"$CLIENT_PLANE_HEALTH",
 "nodes":[$NODES_JSON]}
JSON

echo "[lite_bench] 표 렌더 + lite 판정:"
LM="$REPO/.claude/skills/adversarial-benchmark/scripts/lite_metrics.sh"
bash "$LM" --raw-json "$RAW" --judge || { echo "[lite_bench] 판정기 실패 — raw 에 판정이 없다(호출부는 불통과로 읽는다)" >&2; exit 6; }
echo ""
# 종료코드는 raw 의 판정에서 **파생**한다(두 자리가 갈라질 수 없다 — 같은 값을 읽는다).
LITE_VERDICT="$(bash "$SDIR/bench_shell.sh" lite-verdict "$RAW" 2>/dev/null || true)"
# ② server_failed 의 사인 판독(plan_26120919 lane C): 측정 창 안에 블랙박스 thermal_kill 이 이 모델을 사살했으면 서버 응답 실패가
#   아니라 열벽 사살이다(하네스 PASS · 서빙 FAIL · exit 9). events 원천이 없으면 raw 에 server_death.cause=unresolved 로 적고 7 을 유지한다.
if [ "$LITE_VERDICT" = server_failed ]; then
  _EVDIR=""
  for _bb_c in "$REPO/.claude/runtime/node_blackbox" "$REPO/.claude/skills/terraforming_node/scripts/node_blackbox"; do
    if [ -f "$_bb_c/node_identity.sh" ]; then
      _NID="$(bash "$_bb_c/node_identity.sh" --resolve --repo "$REPO" 2>/dev/null || true)"
      [ -z "$_NID" ] || _EVDIR="$REPO/docs/logs/$_NID/events"
      break
    fi
  done
  _SD_ARGS=(server-death --raw "$RAW"); [ -z "$_EVDIR" ] || _SD_ARGS+=(--events-dir "$_EVDIR")
  bash "$SDIR/bench_signals.sh" "${_SD_ARGS[@]}" >/dev/null || true   # 종료는 판정의 lite 종료 — 아래에서 raw 를 다시 읽는다
  LITE_VERDICT="$(bash "$SDIR/bench_shell.sh" lite-verdict "$RAW" 2>/dev/null || true)"
  echo "[lite_bench] ② 사인 판독: lite_verdict=$LITE_VERDICT (events=${_EVDIR:-원천 부재 → unresolved})"
fi
case "$LITE_VERDICT" in
  PASS) LITE_RC=0 ;;
  server_failed) LITE_RC=7 ;;
  thermal_kill) LITE_RC=9 ;;   # 열벽 사살(하네스 PASS · 서빙 FAIL) — 재발동 제안 대상이 아니다
  *) LITE_RC=6 ;;   # measurement_path_failed · 판독 불가 — 부재를 통과로 접지 않는다
esac
if [ "$PUBLISH_REPORT" = "1" ]; then
  # 리포트는 판정과 무관하게 발행한다("왜 실패했나"도 사람이 본다 — full report 와 같은 규율). 인증서는 PASS 만.
  if REPORT_PATH="$(bash "$REPO/.claude/skills/adversarial-benchmark/scripts/render_report.sh" --lite-only --lite-raw-json "$RAW")"; then
    echo "[lite_bench] 경량 리포트 발행 → $REPORT_PATH (mode: lite · lite_verdict=$LITE_VERDICT)"
  else
    echo "[lite_bench] ⚠ 경량 리포트 발행 실패(위 사유) — 측정 산출물은 남았다: RAW=$RAW" >&2
    echo "[lite_bench]   원인을 고친 뒤 재측정 없이 다시 렌더할 수 있다: bash \"$REPO/.claude/skills/adversarial-benchmark/scripts/render_report.sh\" --lite-only --lite-raw-json $RAW" >&2
    exit 5
  fi
  if [ "$LITE_RC" = 0 ]; then
    if CERT_PATH="$(bash "$REPO/.claude/skills/adversarial-benchmark/scripts/publish_benchmark_record.sh" --lite-raw-json "$RAW")"; then
      echo "[lite_bench] lite 등급 인증서 발행 → $CERT_PATH (bench_mode: lite · verdict: not_applicable · hint 발행 자격)"
    else
      echo "[lite_bench] ⚠ lite 인증서 발행 실패(위 사유) — 재측정 없이: bash \"$REPO/.claude/skills/adversarial-benchmark/scripts/publish_benchmark_record.sh\" --lite-raw-json $RAW" >&2
      exit 5
    fi
  else
    echo "[lite_bench] lite 불통과 → 인증서 미발행(lite ⊂ full · 인증서는 lite 통과에서만)"
  fi
else
  echo "[lite_bench] 리포트·인증서 미발행(기본 · 자동 핸드오프 경로 = 기록·보고만) — lite-only 셀은 --publish-report"
fi
if [ "$LITE_RC" = 7 ]; then
  # ② 는 **제안까지**다 — 재발동(explorer 서빙전략 · upstream 재빌드)은 사람 승인 게이트를 거친다(헌법 트리거 절).
  #   캠페인 셀의 실패 입력·제안 기록은 셀 상태 writer 가 이 raw 를 읽어 한다(broad_search cell 이 자동 · 그 밖은 아래 명령).
  echo "[lite_bench] ② 실사용 불가(server_failed) — 재발동 제안: vllm-recipe-explorer(서빙전략) / upstream-version-watch(재빌드) · 사람 승인 필요"
  echo "[lite_bench]   캠페인 셀이면: campaign_init.sh --cell-set <cell> --outcome measurement_void --lite-raw $RAW --utc <T> (실패 입력 기록 · 같은 실패 지문이면 정지 · 아니면 재발동 제안)"
fi
if [ "$LITE_RC" = 9 ]; then
  echo "[lite_bench] 열벽 사살(thermal_kill) — 서버 응답 실패(7)가 아니다: 하네스 PASS · 서빙 FAIL(음성정직). 저부하 재시도는 새 attempt(사람 승인) · 근거 raw#server_death"
fi
echo "[lite_bench] DONE  RAW=$RAW  lite_verdict=$LITE_VERDICT (exit $LITE_RC)"
exit "$LITE_RC"
