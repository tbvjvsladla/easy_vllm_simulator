# 03 · 결정론 측정 표, 측정 구성과 같은 조건의 비교

> 이 파일의 표는 인증서 · 리포트 · 스윕 산출물에서 **파싱만** 한 것이다. 합성하지 않았고, 재계산하지 않았다. 결측은 `미기재` · `N/A` 로 남는다(0 이 아니다).

## 3.1 측정 결과
<!-- FACT:measurement -->
| 키 | 값 | 출처 |
|---|---|---|
| `measured_utc` | 2026-12-22T07:53:10Z | sweep_index.generated_utc(output/single/benchlog/sweep_muse-glimmer-15-30b) |
| `accept_len` | 미기재 | output/single/benchlog/sweep_muse-glimmer-15-30b/verdict.json measured_accept_len = null(측정값 없음) · rubric.spec_axis: declared=off · accept_len=1.0 · accept_len_source=declared-absent · missing=false — spec 미선언이라 루브릭이 1.0 을 쓴다(선언값 · 측정 아님 · 결손 아님) |
| `benchmark_mode` | full | measurement_config.bench_mode(bench_report(bench_report_26122216_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0.md)) |
| `decode_tps_conc1` | 51.9 | output/single/benchlog/sweep_muse-glimmer-15-30b/verdict.json(output · verdict_rule 출력) measured_decode_tps |
| `floor_tps` | 43.09 | output/single/benchlog/sweep_muse-glimmer-15-30b/verdict.json(output · verdict_rule 출력) rubric.floor |
| `generated_utc` | 2026-12-22T07:53:10Z | — |
| `lite.cold_ttft_ms` | 244.4 | sweep_index.lite(output/single/benchlog/sweep_muse-glimmer-15-30b) |
| `lite.engine_kv_gib` | 3.01 | sweep_index.lite(output/single/benchlog/sweep_muse-glimmer-15-30b) — 서빙 yaml `kv-cache-memory-bytes: 3227807269`(3.0 GiB)의 **선언 클램프를 엔진이 되읽은 값**(측정 아님 · output/single/configs/muse-glimmer-15-30b.yaml) |
| `lite.engine_kv_tokens` | 212270 | sweep_index.lite(output/single/benchlog/sweep_muse-glimmer-15-30b) |
| `lite.engine_reserved_total_gib` | 18.08 | sweep_index.lite(output/single/benchlog/sweep_muse-glimmer-15-30b) |
| `lite.engine_weights_gib` | 15.07 | sweep_index.lite(output/single/benchlog/sweep_muse-glimmer-15-30b) |
| `lite.gen_src` | median_tpot | sweep_index.lite(output/single/benchlog/sweep_muse-glimmer-15-30b) |
| `lite.gen_tps` | 56.28 | sweep_index.lite(output/single/benchlog/sweep_muse-glimmer-15-30b) |
| `lite.kv_gib` | 3.01 | sweep_index.lite(output/single/benchlog/sweep_muse-glimmer-15-30b) — 서빙 yaml `kv-cache-memory-bytes: 3227807269`(3.0 GiB)의 **선언 클램프를 엔진이 되읽은 값**(측정 아님 · output/single/configs/muse-glimmer-15-30b.yaml) |
| `primary_source` | E(external_reference) | output/single/benchlog/sweep_muse-glimmer-15-30b/verdict.json(output · verdict_rule 출력) rubric.source |
| `primary_tps` | 50.7 | output/single/benchlog/sweep_muse-glimmer-15-30b/verdict.json(output · verdict_rule 출력) rubric.primary |
| `ratio_M_over_primary` | 1.024 | output/single/benchlog/sweep_muse-glimmer-15-30b/verdict.json(output · verdict_rule 출력) rubric.ratio_M_over_primary |
| `rubric_authority` | weak | output/single/benchlog/sweep_muse-glimmer-15-30b/verdict.json(output · verdict_rule 출력) rubric.authority |
| `spec_on` | false | output/single/benchlog/sweep_muse-glimmer-15-30b/verdict.json(output · verdict_rule 출력) measured_spec_on |
| `tolerance` | 0.15 | output/single/benchlog/sweep_muse-glimmer-15-30b/verdict.json(output · verdict_rule 출력) rubric.tolerance |
| `verdict` | PASS | output/single/benchlog/sweep_muse-glimmer-15-30b/verdict.json(output · verdict_rule 출력) verdict |
| `verdict_point_level` | 1 | sweep_index(output/single/benchlog/sweep_muse-glimmer-15-30b · output) |
| `source` | 판정 원천(verdict.json) + sweep_index(output/single/benchlog/sweep_muse-glimmer-15-30b · output) | — |

**`levels`**(5행 · 출처 sweep_index(output/single/benchlog/sweep_muse-glimmer-15-30b · output))

| `level` | `status` | `accept_len` | `completed` | `decode_tps` | `decode_tps_mean` | `failed` | `itl_ms_median` | `max_concurrency` | `measurement_ok` | `output_throughput` | `tpot_ms_median` | `ttft_ms_median` |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | ok | 미기재 | 16 | 51.9 | 51.9 | 0 | 18.06916723064348 | 1 | true | 51.87777062092614 | 19.267731346189976 | 325.3026008605957 |
| 2 | ok | 미기재 | 16 | 54.36 | 54.29 | 0 | 18.086664349425075 | 2 | true | 108.50032490347596 | 18.395189195871353 | 97.52941131591795 |
| 4 | ok | 미기재 | 18 | 53.42 | 53.52 | 0 | 18.332380406996784 | 4 | true | 192.88475751813675 | 18.719322979450222 | 116.73831939697266 |
| 8 | ok | 미기재 | 18 | 52.13 | 52.36 | 0 | 18.684859369315355 | 8 | true | 316.62250816475364 | 19.182478077709675 | 145.82276344299316 |
| 16 | ok | 미기재 | 18 | 49.0 | 49.52 | 0 | 19.75484829322965 | 16 | true | 463.1455950570588 | 20.4084450379014 | 186.51890754699707 |
<!-- /FACT:measurement -->

## 3.2 부하 곡선
> 아래 절은 `render_bench_section.sh` 가 바인딩된 리포트(또는 스윕 색인)에서 렌더했다. 발행 린터가 같은 원천으로 다시 렌더해 diff 0 을 요구한다. 이 절은 다음 챕터 헤딩 직전까지이며 닫힘 표지가 없다(`render_bench_section.sh --verify --section 03-benchmark.md` 가 절 제목부터 다음 `## ` 직전까지 잘라 대조한다).

<!-- BENCH_SECTION -->

## 부하 스윕 곡선 — 동시성별 (결정론 파싱 · 손저작 ✗)

> 동시 요청 수를 부하 축으로 표시한다. 값이 있는 행은 원천에 기록된 해당 레벨의 대표 run(첫 완주 run)을 나타낸다.
> 반복 run의 warmup·요청 수·완료 결과는 서로 다를 수 있으므로 원천 기록을 함께 확인한다.
> `★판정점`은 원천이 표시한 판정 지점이며, 나머지 행은 그 레시피가 **부하에서 어떻게 되는지**를 말한다. 인증서 발행 여부는 판정과 루브릭 권한에 따른다.
> 출처: `bench_report_26122216_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0.md` (bench_report) · 소수 2자리 표시 반올림 · 결측은 `N/A`(0 이 아니다).
> 이 표는 스크립트가 파싱해 렌더한다 — 손으로 옮긴 수치가 아니며 `--verify` 가 diff 0 을 요구한다.

| 동시성 | decode t/s | 출력 tok/s | 총 tok/s | TTFT p50(ms) | ITL p50(ms) | 완료/실패 |
|---|---|---|---|---|---|---|
| 1 ★판정점 | 51.90 | 51.88 | 289.99 | 325.30 | 18.07 | 16/0 |
| 2 | 54.36 | 108.50 | 606.50 | 97.53 | 18.09 | 16/0 |
| 4 | 53.42 | 192.88 | 1078.20 | 116.74 | 18.33 | 18/0 |
| 8 | 52.13 | 316.62 | 1769.87 | 145.82 | 18.68 | 18/0 |
| 16 | 49 | 463.15 | 2588.91 | 186.52 | 19.75 | 18/0 |

_절삭된 레벨 없음(요청 전 레벨 완주)._

## 3.3 측정 구성
<!-- FACT:measurement_config -->
| 키 | 값 |
|---|---|
| `bench_mode` | full |
| `bench_mode_kind` | full |
| `downgrade_reason` | 미기재 |
| `bench_tool` | guidellm |
| `bench_tool_version` | 0.8.1 |
| `repeats` | 3 |
| `repeats_completed` | 3 |
| `source` | bench_report(bench_report_26122216_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0.md) |
<!-- /FACT:measurement_config -->

<!-- FACT:dataset_provenance -->
### 데이터셋 출처

> 리포트 측정 구성 표 · 인증서 소프트 지문이 **기재한** 데이터셋 출처다(파싱만 · 합성 ✗ · `/app/` 밖 호스트 경로는 이름만).

| 키 | 값 |
|---|---|
| `dataset_kind` | synthetic |
| `dataset_source` | 미기재 |
| `dataset_id` | 미기재 |
| `dataset_revision` | 미기재 |
| `dataset_source_sha256` | 미기재 |
| `dataset_column_map` | 미기재 |
| `dataset_preprocess_strategy` | 미기재 |
| `dataset_seed` | 미기재 |
| `dataset_duplicate_sampling` | 미기재 |
| `dataset_tokenizer` | 미기재 |
| `dataset_provenance` | 미기재 |
| `status` | recorded |
| `source` | bench_report(bench_report_26122216_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0.md) 측정 구성 표 |
<!-- /FACT:dataset_provenance -->

<!-- FACT:bench_missing -->
> 인증서 비발행 판정(결손 아님) — `PASS` — 출처 output/single/benchlog/sweep_muse-glimmer-15-30b/verdict.json(output · verdict_rule 출력) verdict · 인증서는 explicit ∧ PASS 판정에서만 나온다(루브릭 권한 `weak`).

**측정 결손**: _없음 — 측정 결손 코드(`HINT_MISSING_CERTIFICATE` · `HINT_MISSING_BENCH_REPORT` · `HINT_MISSING_SWEEP_LEVELS` · `HINT_MISSING_LITE` · `HINT_MISSING_MEASURED_NODE` · `BENCH_MODE_LITE` · `HINT_MISSING_SWEEP` · `HINT_MISSING_SWEEP_RAW`)를 대조한 결과 0건이다(없음도 적는다)._
<!-- /FACT:bench_missing -->

## 3.4 측정 명령 원문
<!-- FACT:tool_snapshots -->
**측정 도구 원문 4건**(측정 시각 이전 마지막 커밋의 바이트 · 발췌 머리 = `> [원문] <이름>@<rev12> §L<a>-<b>` · 다음 변경 = 측정 뒤 이 파일을 처음 바꾼 커밋 — 두 측정 사이에 도구가 바뀌었는지는 이 칸으로 가른다)

| 도구 | 역할 | 저장소 경로 | 리비전(커밋 UTC) | 다음 변경 | 발췌 출처 토큰 | 다시 얻기 |
|---|---|---|---|---|---|---|
| `sweep_bench.sh` | sweep | `.claude/skills/adversarial-benchmark/scripts/sweep_bench.sh` | `71a9ed185ad8` 2026-12-09T12:03:18Z | cde30e3a0cd8..HEAD 경로 이력에 변경 없음(지금 HEAD 까지 같은 바이트) | `sweep_bench.sh@71a9ed185ad8` | `git show 71a9ed185ad85ad461f313243685b0d58dfac2b0:.claude/skills/adversarial-benchmark/scripts/sweep_bench.sh` |
| `run_bench.sh` | bench | `.claude/skills/adversarial-benchmark/scripts/run_bench.sh` | `9674398e625f` 2026-12-22T01:35:35Z | cde30e3a0cd8..HEAD 경로 이력에 변경 없음(지금 HEAD 까지 같은 바이트) | `run_bench.sh@9674398e625f` | `git show 9674398e625fa1f0a11e5ab1fb7d9597d641ea28:.claude/skills/adversarial-benchmark/scripts/run_bench.sh` |
| `lite_bench.sh` | lite | `.claude/skills/adversarial-benchmark/scripts/lite_bench.sh` | `71a9ed185ad8` 2026-12-09T12:03:18Z | cde30e3a0cd8..HEAD 경로 이력에 변경 없음(지금 HEAD 까지 같은 바이트) | `lite_bench.sh@71a9ed185ad8` | `git show 71a9ed185ad85ad461f313243685b0d58dfac2b0:.claude/skills/adversarial-benchmark/scripts/lite_bench.sh` |
| `broad_search.sh` | driver-candidate | `.claude/skills/adversarial-benchmark/scripts/broad_search.sh` | `e7433b41cfdf` 2026-12-08T11:22:30Z | cde30e3a0cd8..HEAD 경로 이력에 변경 없음(지금 HEAD 까지 같은 바이트) | `broad_search.sh@e7433b41cfdf` | `git show e7433b41cfdfa3f4a5c1b8e9c174768e1f9aced9:.claude/skills/adversarial-benchmark/scripts/broad_search.sh` |

- `sweep_bench.sh` — 스윕 색인 조립자(output/single/benchlog/sweep_muse-glimmer-15-30b/sweep_index.json · generated_utc = measured_utc 조인)
- `run_bench.sh` — 그 판본 sweep_bench.sh 가 레벨마다 부른다(`"$SDIR/run_bench.sh"`) · 색인에 레벨 기록
- `lite_bench.sh` — 그 판본 sweep_bench.sh 가 lite 레그로 부른다(`"$SDIR/lite_bench.sh"`) · 색인에 lite 기록
- `broad_search.sh` — 그 판본에서 sweep_bench.sh 를 부르는 스크립트 · 넘기는 --tool 상수 ['guidellm'] 가 이 측정과 어긋나지 않는다 — 이 선택기는 호출 기록을 조회하지 않는다(정적 소스 기반 후보이며 실제 드라이버 여부는 이 선택기에서 미검증). 별도 호출 관측과 이 판본의 실제 실행 바이트 결속은 구분한다
- `다시 얻기` = 그 커밋을 가진 클론에서의 명령이다(발행 원격 도달은 이 표가 판정하지 않았다).
- 그 판본의 .claude/skills/adversarial-benchmark/scripts/ 안에서 sweep_bench.sh 를 부르는 드라이버: broad_search.sh 후보(미검증)
- 측정 시각의 워킹트리(미커밋 편집)는 관측 대상 밖 — 이 바이트는 그때의 **커밋된** 판본이다
<!-- /FACT:tool_snapshots -->

> 이 절이 답하는 질문: 이 수치는 정확히 어떤 명령 · 도구 · 버전 · 입력 조건으로 쟀는가?

> [원문] bench_report_26122216_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0 §측정 구성
> | bench_tool | guidellm |
> | bench_tool_version | 0.8.1 |
> | bench_tool_version_source | measured(benchmarks.json metadata.guidellm_version) |
> | repeats | 3 |
> | repeats_source | declared(campaigns/camp-261222-muse-glimmer-ab/campaign.yaml budgets.repeats) |
> | repeats_completed | 3 |

> [원문] bench_report_26122216_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0 §부하 스윕 곡선
> > 단일 running serve 에 동시 요청 수만 변화(동시성 축). **동시성=1 행이 판정점**(verdict 재사용). request-rate=inf(각 레벨 포화 측정). config-space(batch×maxlen)는 이 스윕 밖(Max 모드/explorer 소관).

명령 줄 원문(실행한 그대로의 GuideLLM 명령)은 계보 문서에 없다. 01 §1.4 의 bench 단계 명령은 bench JSON 에서 재구성한 것이다. 도구가 정한 인자는 측정 도구 원문 스냅샷에 있다. 스윕 레그가 GuideLLM 에 넘긴 인자 배열은 다음과 같다. 요청마다 `ignore_eos` 를 켜고, 프로파일은 동시 스트림 수 고정(concurrent)이며, warmup 은 요청 수를 비율로 바꿔 넘기고 총 요청 수를 그만큼 늘린다. 합성 데이터는 프롬프트·출력 토큰 수만 정한다.

> [원문] run_bench.sh@9674398e625f §L575-582
> local guide_args=(run
> --backend "kind=openai_http,target=$BASE_URL,model=$MODEL_NAME,request_format=$ENDPOINT,extras={\"ignore_eos\":true}"
> --profile "kind=concurrent,streams=$CONC,warmup=$WARM_FRAC"
> --data "$DATA_ARG" "${DATA_EXTRA[@]}"
> --tokenizer "$TOK_ARG"
> --constraint "kind=max_requests,count=$TOTAL_REQ"
> --output "$OUTPUT_ARG"
> --disable-progress)

> [원문] run_bench.sh@9674398e625f §L467-472
> # warmup 단위 변환. vLLM 은 **요청 수**로, GuideLLM 은 **비율/시간**으로 warmup 을 센다.
> # 같은 숫자를 그대로 넘기면 "2 요청"이 "2 초"가 되어 조용히 다른 것을 잰다 — 비율로 옮기고
> # 총 요청을 warmup 만큼 늘려 **집계 대상 수를 보존**한다(근사이며, 실제 집계 수는 산출물이 밝힌다).
> local TOTAL_REQ WARM_FRAC
> TOTAL_REQ=$(( NPROMPTS + WARMUPS ))
> WARM_FRAC="$(bash "$SDIR/bench_shell.sh" warm-fraction "$WARMUPS" "$TOTAL_REQ")" || return 2

> [원문] run_bench.sh@9674398e625f §L530-531
> if [ "$DKIND" = "synthetic" ]; then
> DATA_ARG="kind=synthetic_text,prompt_tokens=$ILEN,output_tokens=$OLEN"

인자 배열에 seed 와 temperature 는 없다. seed 는 GuideLLM 출력에 기록돼 있다(`output/single/benchlog/sweep_muse-glimmer-15-30b/level_01/guidellm_muse-glimmer-15-30b.json` 의 `"seed": {"kind": "static", "value": 42}`). 같은 출력의 backend `extras` 는 `params` · `body` 가 null 이라 요청에 temperature 를 싣지 않았다. 따라서 샘플링은 서버 기본값을 따랐고, 서버 기본값은 엔진 로그에 기록돼 있다. 모델의 `generation_config.json` 이 vLLM 기본값을 덮어 temperature 1.0 · top_k 64 · top_p 0.95 다. `ignore_eos` 와 고정 출력 길이로 생성 토큰 수는 샘플링과 무관하지만, 이 측정은 greedy 가 아니다.

> [원문] output/single/benchlog/sweep_muse-glimmer-15-30b/lite_engine_head_muse-glimmer-15-30b.log §L104-104
> (APIServer pid=141) WARNING 12-22 07:41:20 [model.py:2156] Default vLLM sampling parameters have been overridden by the model's `generation_config.json`: `{'temperature': 1.0, 'top_k': 64, 'top_p': 0.95}`. If this is not intended, please relaunch vLLM instance with `--generation-config vllm`.

lite cold/warm 레그는 `run_bench.sh` 가 아니라 `lite_bench.sh` 의 `_bench()` 가 돌렸다. 이 셀의 실행 평면은 docker 이므로 서빙 컨테이너 안에서 `vllm bench serve` 를 random 512/128 · 동시성 1 · `--ignore-eos` 로 부른다. temperature 인자는 넘기지 않는다. 클라이언트 로그도 temperature 를 서버에 맡겼다고 적었다.

> [원문] lite_bench.sh@71a9ed185ad8 §L296-300
> docker exec "$CTR" bash -lc "cd /tmp && vllm bench serve \
> --backend $BACKEND --base-url http://localhost:$INPORT --endpoint $LITE_ENDPOINT \
> --model '$MODEL_NAME' --tokenizer '$MODEL_PATH' --trust-remote-code \
> --dataset-name random --random-input-len 512 --random-output-len 128 --random-range-ratio 0 \
> --num-prompts $2 --max-concurrency 1 --request-rate inf --ignore-eos --num-warmups $3 \

> [원문] output/single/benchlog/sweep_muse-glimmer-15-30b/lite_client_muse-glimmer-15-30b.log §L5-5
> WARNING: vllm bench serve no longer sets temperature==0 (greedy) in requests by default. The default will be determined on the server side and can be model/API specific. For the old behavior, include --temperature=0.

조건 목록:
- 도구: 스윕 레그 = GuideLLM 0.8.1(측정 · benchmarks.json 메타) · lite cold/warm 레그 = `vllm bench serve`(lite_bench.sh · 01 §1.4 재구성 명령)
- 입력/출력: 스윕 입력 1024 토큰(bench_report_26122216_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0 측정 환경 스냅샷 · 출력 길이는 리포트에 없다) · lite = 입력 512 · 출력 128 인자(실측 토큰 663 / 128 · 01 §1.4)
- 동시성 레벨: 1 · 2 · 4 · 8 · 16 · request-rate=inf(레벨마다 포화)
- 레벨당 요청 수: 완료 16(동시성 1·2) · 18(4·8·16)(3.1 표 · 대표 run)
- 반복: 3 · 완주 3(레벨마다 3/3 · 반복 종류 `warm-rerun` · 같은 serve)
- warm/cold: 대표 run(첫 완주 run)이 판정점이고, 동시성 1 의 1회차만 새 프롬프트이며 나머지 run 은 prefix cache 적중 98% 다(M1) · lite cold TTFT 는 warmup 0 단일 요청
- spec decode: 꺼짐 · acceptance length 미기재(루브릭은 선언값 1.0)
- 호스트 상태: gpu-unlock 켬(B 팔 · 냉부팅 뒤)

## 3.5 like-with-like
<!-- FACT:bench_definition -->
**현행 full 정의**(`.claude/rules/docs.md:42` 원문 그대로):

> full 계측(lite 게이트 → `GuideLLM × 반복 ≥3` · lite ⊂ full)

| 항목 | 값 | 출처 · 사유 |
|---|---|---|
| 이 측정의 반복 수 | 3 | 측정 구성 표 repeats_completed(완주 · bench_report(bench_report_26122216_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0.md)) |
| 현행 정의의 반복 요건 | 3 | 위 정의 문장 |
| 이 측정의 도구 | guidellm | bench_report(bench_report_26122216_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0.md) |
| 현행 full 정의 충족 | 예 | 판정점 반복 3 ≥ 3 · 도구 guidellm |
<!-- /FACT:bench_definition -->

> 이 절이 답하는 질문: 이 수치를 다른 수치(이전 측정 · 자매 셀 · 외부 레퍼런스 · 다른 vLLM 버전의 hint)와 나란히 놓아도 되며, 이 측정은 어떤 판정 등급인가?

같은 셀의 이전 측정(A 팔 · 순정 GPU · 같은 이미지·설정 · GuideLLM 0.8.1 · 5단계 × 3회)을 레벨 전부 나란히 둔다(decode t/s · 각 리포트 부하 스윕 표의 글자 그대로 · 비 = 이 측정 ÷ 이전, 소수 셋째 자리 반올림).

| 동시성 | 이 측정 | 이전 측정 | 비 |
|---|---|---|---|
| 1 | 51.9 | 50.84 | 1.021 |
| 2 | 54.36 | 54.12 | 1.004 |
| 4 | 53.42 | 53.18 | 1.005 |
| 8 | 52.13 | 51.78 | 1.007 |
| 16 | 49.0 | 48.09 | 1.019 |

- 같은 셀 A 팔(`bench_report_26122211_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0`) · 위 표 · 조건 차이 = 호스트 gpu-unlock(끔 → 켬)과 측정 시각뿐. 두 리포트의 측정 환경 스냅샷(model · gpu_model · vllm_version · quantization N/A · topology · tensor_parallel_size · driver_version · cuda_version · image_tag · max_model_len · max_num_seqs · kv_cache_memory_bytes · kv_cache_dtype N/A · gpu_memory_utilization · moe_backend N/A · enforce_eager N/A · 입력 길이)은 전부 같다. 인증서가 두 쪽 모두 없어(weak) 소프트 지문 블록 대조는 하지 못했다 · **비교 가능(형상 비교)** — 동시성 1 의 차이 2.1% 는 자체 재현 밴드(A 6.83 · B 5.26) 안이지만 그 밴드는 캐시 유무 차이다(M1). 동시성 16 의 차이 1.9% 는 밴드(A 0.12 · B 0.29)를 넘는다. 이 스윕은 prefix cache 적중 98% 라 프리필이 거의 없으므로, 이 차이의 원인은 설명되지 않았다(배치 안 연산 비중 가설 · 미검증). unlock 효과의 주 지표는 새 프롬프트 측정이다(testlog_26122216_뮤즈글리머15_B언락 §C1 프리필 · §C1 부하).
- 외부 레퍼런스 업스트림 레시피 PR 75957(같은 모델 · RTX 4090 · stock) · 동시성 1 50.7 · 동시성 16 616.8 tok/s · 입출력 길이·도구·반복이 계보에 기록되지 않았다 · **비교 불가**(동시성 16) — 부하 조건 미상(plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §3. 외부 참조 수치). 동시성 1 값 50.7 은 이 판정의 루브릭 primary(E)로 손 승계됐다.
- 자매 셀 C2(DFlash-2 · spec 켬) · 권장 샘플링 단일 요청 131.1/75.2/182.5/94.5 tok/s(B) · spec 켬/끔이 다르다 · **비교 불가**(형상 비교만) — 단일 요청 문장 생성은 C2 가 우세하고, A 의 무작위 토큰 동시성 16 은 C1 이 우세했다(281 대 390 · 새 프롬프트 부하 측정 · testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §C2 DFlash-2 (H3)). C2 의 acceptance length 는 B 4.91 · A 미기재라 비는 적지 않는다.
- 카탈로그의 같은 계열 태그(`muse-glimmer-30b` bf16 · 다른 GPU · vLLM 0.31.0 · lite) · 모델 체크포인트·양자화·HW·버전이 다르다 · **비교 불가** — 강한 일치 키(model · gpu_model · vllm_version · quantization)가 다르다.

**판정 등급**: verdict PASS · 루브릭 권한 weak(외부 레퍼런스 E 50.7 t/s · floor 43.09 · ratio 1.024 · tolerance 0.15 · verdict_rule 출력). 인증서는 explicit ∧ PASS 에서만 나오므로 이 측정에는 인증서가 없다(결손 아님). 판정은 발행 게이트가 아니라 표시이고 수치는 관측이다. 현행 full 정의는 충족한다(반복 3 ≥ 3 · GuideLLM). 다시 재야 하는 조건은 다음과 같다. 호스트 gpu-unlock 상태 · GPU · VRAM · attention 백엔드 · vLLM 버전 · GuideLLM 버전 중 하나라도 다르면, 또는 프리필 성능을 보려면(새 프롬프트 측정 필요)이다.
