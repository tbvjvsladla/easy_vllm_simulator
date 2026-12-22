# 03 · 결정론 측정 표, 측정 구성과 같은 조건의 비교

> 이 파일의 표는 인증서 · 리포트 · 스윕 산출물에서 **파싱만** 한 것이다. 합성하지 않았고, 재계산하지 않았다. 결측은 `미기재` · `N/A` 로 남는다(0 이 아니다).

## 3.1 측정 결과
<!-- FACT:measurement -->
| 키 | 값 | 출처 |
|---|---|---|
| `measured_utc` | 2026-12-22T14:28:07Z | sweep_index.generated_utc(output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2) |
| `accept_len` | 3.541284403669725 | output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/verdict.json(output · verdict_rule 출력) measured_accept_len |
| `benchmark_mode` | full | measurement_config.bench_mode(bench_report(bench_report_26122223_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0.md)) |
| `decode_tps_conc1` | 280.17 | output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/verdict.json(output · verdict_rule 출력) measured_decode_tps |
| `floor_tps` | 61.03 | output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/verdict.json(output · verdict_rule 출력) rubric.floor |
| `generated_utc` | 2026-12-22T14:28:07Z | — |
| `lite.cold_ttft_ms` | 224.3 | sweep_index.lite(output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2) |
| `lite.engine_kv_gib` | 4.38 | sweep_index.lite(output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2) — 서빙 yaml `kv-cache-memory-bytes: 4700000000`(4.4 GiB)의 **선언 클램프를 엔진이 되읽은 값**(측정 아님 · output/single/configs/muse-glimmer-15-30b-len1048576-dflash2.yaml) |
| `lite.engine_kv_tokens` | 1077135 | sweep_index.lite(output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2) |
| `lite.engine_reserved_total_gib` | 21.26 | sweep_index.lite(output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2) |
| `lite.engine_weights_gib` | 16.88 | sweep_index.lite(output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2) |
| `lite.gen_src` | median_tpot | sweep_index.lite(output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2) |
| `lite.gen_tps` | 161.86 | sweep_index.lite(output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2) |
| `lite.kv_gib` | 4.38 | sweep_index.lite(output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2) — 서빙 yaml `kv-cache-memory-bytes: 4700000000`(4.4 GiB)의 **선언 클램프를 엔진이 되읽은 값**(측정 아님 · output/single/configs/muse-glimmer-15-30b-len1048576-dflash2.yaml) |
| `primary_source` | expected_achievable(roofline×MBU) | output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/verdict.json(output · verdict_rule 출력) rubric.source |
| `primary_tps` | 71.8 | output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/verdict.json(output · verdict_rule 출력) rubric.primary |
| `ratio_M_over_primary` | 3.902 | output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/verdict.json(output · verdict_rule 출력) rubric.ratio_M_over_primary |
| `rubric_authority` | explore | output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/verdict.json(output · verdict_rule 출력) rubric.authority |
| `spec_on` | true | output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/verdict.json(output · verdict_rule 출력) measured_spec_on |
| `tolerance` | 0.15 | output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/verdict.json(output · verdict_rule 출력) rubric.tolerance |
| `verdict` | PASS | output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/verdict.json(output · verdict_rule 출력) verdict |
| `verdict_point_level` | 1 | sweep_index(output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2 · output) |
| `source` | 판정 원천(verdict.json) + sweep_index(output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2 · output) | — |

**`levels`**(3행 · 출처 sweep_index(output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2 · output))

| `level` | `status` | `accept_len` | `completed` | `decode_tps` | `decode_tps_mean` | `failed` | `itl_ms_median` | `max_concurrency` | `measurement_ok` | `output_throughput` | `tpot_ms_median` | `ttft_ms_median` |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | ok | 3.541284403669725 | 16 | 280.17 | 269.56 | 0 | 2.217234817205691 | 1 | true | 269.0397992603291 | 3.5692909732460976 | 348.3436107635498 |
| 2 | ok | 3.541284403669725 | 16 | 373.69 | 321.79 | 0 | 2.1698278539321003 | 2 | true | 642.4589457941357 | 2.676009200513363 | 131.51001930236816 |
| 4 | ok | 3.541284403669725 | 17 | 291.9 | 279.64 | 0 | 2.7678779527252795 | 4 | true | 984.9395067633404 | 3.425849601626396 | 165.6818389892578 |
<!-- /FACT:measurement -->

## 3.2 부하 곡선
> 아래 절은 `render_bench_section.sh` 가 바인딩된 리포트(또는 스윕 색인)에서 렌더했다. 발행 린터가 같은 원천으로 다시 렌더해 diff 0 을 요구한다. 이 절은 다음 챕터 헤딩 직전까지이며 닫힘 표지가 없다(`render_bench_section.sh --verify --section 03-benchmark.md` 가 절 제목부터 다음 `## ` 직전까지 잘라 대조한다).

<!-- BENCH_SECTION -->

## 부하 스윕 곡선 — 동시성별 (결정론 파싱 · 손저작 ✗)

> 동시 요청 수를 부하 축으로 표시한다. 값이 있는 행은 원천에 기록된 해당 레벨의 대표 run(첫 완주 run)을 나타낸다.
> 반복 run의 warmup·요청 수·완료 결과는 서로 다를 수 있으므로 원천 기록을 함께 확인한다.
> `★판정점`은 원천이 표시한 판정 지점이며, 나머지 행은 그 레시피가 **부하에서 어떻게 되는지**를 말한다. 인증서 발행 여부는 판정과 루브릭 권한에 따른다.
> 출처: `bench_report_26122223_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0.md` (bench_report) · 소수 2자리 표시 반올림 · 결측은 `N/A`(0 이 아니다).
> 이 표는 스크립트가 파싱해 렌더한다 — 손으로 옮긴 수치가 아니며 `--verify` 가 diff 0 을 요구한다.

| 동시성 | decode t/s | 출력 tok/s | 총 tok/s | TTFT p50(ms) | ITL p50(ms) | 완료/실패 |
|---|---|---|---|---|---|---|
| 1 ★판정점 | 280.17 | 269.04 | 1503.89 | 348.34 | 2.22 | 16/0 |
| 2 | 373.69 | 642.46 | 3567.93 | 131.51 | 2.17 | 16/0 |
| 4 | 291.90 | 984.94 | 5257.51 | 165.68 | 2.77 | 17/0 |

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
| `source` | bench_report(bench_report_26122223_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0.md) |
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
| `source` | bench_report(bench_report_26122223_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0.md) 측정 구성 표 |
<!-- /FACT:dataset_provenance -->

<!-- FACT:bench_missing -->
> 인증서 비발행 판정(결손 아님) — `PASS` — 출처 output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/verdict.json(output · verdict_rule 출력) verdict · 인증서는 explicit ∧ PASS 판정에서만 나온다(루브릭 권한 `explore`).

**측정 결손**: _없음 — 측정 결손 코드(`HINT_MISSING_CERTIFICATE` · `HINT_MISSING_BENCH_REPORT` · `HINT_MISSING_SWEEP_LEVELS` · `HINT_MISSING_LITE` · `HINT_MISSING_MEASURED_NODE` · `BENCH_MODE_LITE` · `HINT_MISSING_SWEEP` · `HINT_MISSING_SWEEP_RAW`)를 대조한 결과 0건이다(없음도 적는다)._
<!-- /FACT:bench_missing -->

## 3.4 측정 명령 원문
<!-- FACT:tool_snapshots -->
**측정 도구 원문 4건**(측정 시각 이전 마지막 커밋의 바이트 · 발췌 머리 = `> [원문] <이름>@<rev12> §L<a>-<b>` · 다음 변경 = 측정 뒤 이 파일을 처음 바꾼 커밋 — 두 측정 사이에 도구가 바뀌었는지는 이 칸으로 가른다)

| 도구 | 역할 | 저장소 경로 | 리비전(커밋 UTC) | 다음 변경 | 발췌 출처 토큰 | 다시 얻기 |
|---|---|---|---|---|---|---|
| `sweep_bench.sh` | sweep | `.claude/skills/adversarial-benchmark/scripts/sweep_bench.sh` | `71a9ed185ad8` 2026-12-09T12:03:18Z | 91a5feddb010..HEAD 경로 이력에 변경 없음(지금 HEAD 까지 같은 바이트) | `sweep_bench.sh@71a9ed185ad8` | `git show 71a9ed185ad85ad461f313243685b0d58dfac2b0:.claude/skills/adversarial-benchmark/scripts/sweep_bench.sh` |
| `run_bench.sh` | bench | `.claude/skills/adversarial-benchmark/scripts/run_bench.sh` | `9674398e625f` 2026-12-22T01:35:35Z | 91a5feddb010..HEAD 경로 이력에 변경 없음(지금 HEAD 까지 같은 바이트) | `run_bench.sh@9674398e625f` | `git show 9674398e625fa1f0a11e5ab1fb7d9597d641ea28:.claude/skills/adversarial-benchmark/scripts/run_bench.sh` |
| `lite_bench.sh` | lite | `.claude/skills/adversarial-benchmark/scripts/lite_bench.sh` | `71a9ed185ad8` 2026-12-09T12:03:18Z | 91a5feddb010..HEAD 경로 이력에 변경 없음(지금 HEAD 까지 같은 바이트) | `lite_bench.sh@71a9ed185ad8` | `git show 71a9ed185ad85ad461f313243685b0d58dfac2b0:.claude/skills/adversarial-benchmark/scripts/lite_bench.sh` |
| `broad_search.sh` | driver-candidate | `.claude/skills/adversarial-benchmark/scripts/broad_search.sh` | `e7433b41cfdf` 2026-12-08T11:22:30Z | 91a5feddb010..HEAD 경로 이력에 변경 없음(지금 HEAD 까지 같은 바이트) | `broad_search.sh@e7433b41cfdf` | `git show e7433b41cfdfa3f4a5c1b8e9c174768e1f9aced9:.claude/skills/adversarial-benchmark/scripts/broad_search.sh` |

- `sweep_bench.sh` — 스윕 색인 조립자(output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/sweep_index.json · generated_utc = measured_utc 조인)
- `run_bench.sh` — 그 판본 sweep_bench.sh 가 레벨마다 부른다(`"$SDIR/run_bench.sh"`) · 색인에 레벨 기록
- `lite_bench.sh` — 그 판본 sweep_bench.sh 가 lite 레그로 부른다(`"$SDIR/lite_bench.sh"`) · 색인에 lite 기록
- `broad_search.sh` — 그 판본에서 sweep_bench.sh 를 부르는 스크립트 · 넘기는 --tool 상수 ['guidellm'] 가 이 측정과 어긋나지 않는다 — 이 선택기는 호출 기록을 조회하지 않는다(정적 소스 기반 후보이며 실제 드라이버 여부는 이 선택기에서 미검증). 별도 호출 관측과 이 판본의 실제 실행 바이트 결속은 구분한다
- `다시 얻기` = 그 커밋을 가진 클론에서의 명령이다(발행 원격 도달은 이 표가 판정하지 않았다).
- 그 판본의 .claude/skills/adversarial-benchmark/scripts/ 안에서 sweep_bench.sh 를 부르는 드라이버: broad_search.sh 후보(미검증)
- 측정 시각의 워킹트리(미커밋 편집)는 관측 대상 밖 — 이 바이트는 그때의 **커밋된** 판본이다
<!-- /FACT:tool_snapshots -->

> 이 절이 답하는 질문: 이 수치는 정확히 어떤 명령 · 도구 · 버전 · 입력 조건으로 쟀는가?

> [원문] bench_report_26122223_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0 §측정 구성
> | bench_tool | guidellm |
> | bench_tool_version | 0.8.1 |
> | bench_tool_version_source | measured(benchmarks.json metadata.guidellm_version) |
> | repeats | 3 |
> | repeats_source | declared(campaigns/camp-261222-muse-glimmer-ab/campaign.yaml budgets.repeats) |
> | repeats_completed | 3 |

실행한 그대로의 GuideLLM 명령 줄은 계보 문서에 없다. 01 §1.4 의 bench 단계 명령은 lite 레그를 bench JSON 에서 재구성한 것이다. 스윕 레그가 GuideLLM 에 넘긴 인자 배열은 도구 원문 스냅샷에 있다. 요청마다 `ignore_eos` 를 켜고, 동시 스트림 수를 고정하며, 합성 데이터는 프롬프트·출력 토큰 수만 정한다.

> [원문] run_bench.sh@9674398e625f §L575-582
>   local guide_args=(run
>     --backend "kind=openai_http,target=$BASE_URL,model=$MODEL_NAME,request_format=$ENDPOINT,extras={\"ignore_eos\":true}"
>     --profile "kind=concurrent,streams=$CONC,warmup=$WARM_FRAC"
>     --data "$DATA_ARG" "${DATA_EXTRA[@]}"
>     --tokenizer "$TOK_ARG"
>     --constraint "kind=max_requests,count=$TOTAL_REQ"
>     --output "$OUTPUT_ARG"
>     --disable-progress)

> [원문] run_bench.sh@9674398e625f §L530-531
>   if [ "$DKIND" = "synthetic" ]; then
>     DATA_ARG="kind=synthetic_text,prompt_tokens=$ILEN,output_tokens=$OLEN"

인자 배열에 seed 와 temperature 는 없다. seed 는 GuideLLM 출력에 `static 42` 로 기록돼 있다(`output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/level_01/guidellm_muse-glimmer-15-30b-len1048576-dflash2.json`). 샘플링은 서버 기본값을 따랐다. 모델의 `generation_config.json` 이 vLLM 기본값을 덮어 temperature 1.0 · top_k 64 · top_p 0.95 다. greedy 측정이 아니며, 투기 디코딩의 수락 길이는 이 샘플링에 영향을 받는다.

> [원문] output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/lite_engine_head_muse-glimmer-15-30b-len1048576-dflash2.log §L146-146
> (APIServer pid=141) WARNING 12-22 13:51:42 [model.py:2156] Default vLLM sampling parameters have been overridden by the model's `generation_config.json`: `{'temperature': 1.0, 'top_k': 64, 'top_p': 0.95}`. If this is not intended, please relaunch vLLM instance with `--generation-config vllm`.

lite cold/warm 레그는 `lite_bench.sh` 가 서빙 컨테이너 안에서 `vllm bench serve` 를 부른다. temperature 를 넘기지 않으므로 같은 서버 기본값을 따른다. 클라이언트 로그에 기록된 seed 는 0 이다(`output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/lite_client_muse-glimmer-15-30b-len1048576-dflash2.log` L4).

> [원문] lite_bench.sh@71a9ed185ad8 §L296-300
>     docker exec "$CTR" bash -lc "cd /tmp && vllm bench serve \
>       --backend $BACKEND --base-url http://localhost:$INPORT --endpoint $LITE_ENDPOINT \
>       --model '$MODEL_NAME' --tokenizer '$MODEL_PATH' --trust-remote-code \
>       --dataset-name random --random-input-len 512 --random-output-len 128 --random-range-ratio 0 \
>       --num-prompts $2 --max-concurrency 1 --request-rate inf --ignore-eos --num-warmups $3 \

조건 목록:
- 도구: 스윕 레그 = GuideLLM 0.8.1 · lite cold/warm 레그 = `vllm bench serve`
- 입력/출력: 스윕 합성 1024/256 토큰(testlog_26122223_뮤즈글리머15_1M_SD_탐색 §최종 이름 full bench) · lite 입력 512 · 출력 128 인자(실측 663/128 · 01 §1.4)
- 동시성 레벨: 1 · 2 · 4(서빙 상한 4) · request-rate=inf
- 레벨당 완료 요청: 16 · 16 · 17(3.1 표 · 대표 run) · 실패 0
- 반복: 3 · 완주 3 · 같은 서버에서 이어서(`warm-rerun`)
- warm/cold: 새 프롬프트로 잰 것은 동시성 1 의 1회차 하나뿐이다(prefix cache 적중 0%). 동시성 1 의 2·3회차와 동시성 2 · 4 의 세 회는 모두 적중 87.15% 다(`output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/level_02/prefix_cache_muse-glimmer-15-30b-len1048576-dflash2.json` 등 레벨·회차별 기록). 그래서 3.1 표의 동시성 2 · 4 TTFT 는 캐시된 프롬프트의 값이고, 동시성 1 의 TTFT 와 나란히 놓고 "동시 요청이 많을수록 빨리 시작한다"고 읽으면 안 된다 · lite cold TTFT 는 warmup 0 단일 요청
- spec decode: 켜짐(DFlash-2 · K=15 · 확률적 드래프트 + 블록 검증) · acceptance length 3.541284403669725 는 **lite warm 레그에서 잰 값**이고 스윕 레벨에 그대로 승계됐다. GuideLLM 구간의 실제 수락 길이는 승계값보다 훨씬 길다. 엔진 로그의 10초 창별 평균이 동시성 1 에서 9.52~11.75, 동시성 2 에서 7.80~11.95, 동시성 4 에서 10.26~13.12 다(13.12 는 드래프트 8회만 든 창이다 · `docs/simlog/26122223_뮤즈글리머15_1M_SD_탐색/engine/engine_final_len1048576-dflash2.log` L357-L542 · 동시성 4 의 2·3회차 창은 `output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/level_04/run_03/` 의 엔진 로그 · 측정이 끝난 뒤에 찍힌 마지막 창 9.75 는 저장된 로그에 없고 서버 로그에서만 봤다)
- 측정 노드 main · 측정 시각 2026-12-22T14:25:03Z ~ 14:28:07Z · 호스트 gpu-unlock 켬
- 서버 상태: 기동 약 34분 뒤, 긴 입력 시험을 거친 서버

## 3.5 like-with-like
<!-- FACT:bench_definition -->
**현행 full 정의**(`.claude/rules/docs.md:42` 원문 그대로):

> full 계측(lite 게이트 → `GuideLLM × 반복 ≥3` · lite ⊂ full)

| 항목 | 값 | 출처 · 사유 |
|---|---|---|
| 이 측정의 반복 수 | 3 | 측정 구성 표 repeats_completed(완주 · bench_report(bench_report_26122223_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0.md)) |
| 현행 정의의 반복 요건 | 3 | 위 정의 문장 |
| 이 측정의 도구 | guidellm | bench_report(bench_report_26122223_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0.md) |
| 현행 full 정의 충족 | 예 | 판정점 반복 3 ≥ 3 · 도구 guidellm |
<!-- /FACT:bench_definition -->

> 이 절이 답하는 질문: 이 수치를 다른 수치(이전 측정 · 자매 셀 · 외부 레퍼런스 · 다른 vLLM 버전의 hint)와 나란히 놓아도 되며, 이 측정은 어떤 판정 등급인가?

같은 설정의 이전 측정(탐색 때 이름 `x-pb` · yaml 은 머리 주석을 빼면 같고 패치도 같다)을 레벨 전부 나란히 둔다. 단위는 요청당 decode t/s, 두 쪽 다 대표 run(1회차) 값이고, 비 = 이 측정 ÷ 이전(소수 셋째 자리 반올림)이다.

| 동시성 | 이 측정 | 이전 측정 | 비 |
|---|---|---|---|
| 1 | 280.17 | 302.12 | 0.927 |
| 2 | 373.69 | 387.68 | 0.964 |
| 4 | 291.9 | 301.3 | 0.969 |

- 같은 설정의 이전 측정(`bench_report_26122222_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0`) · 위 표 · 도구·반복·입출력 길이·이미지가 같고 서버 기동과 측정 시각이 다르다 · **비교 가능** — 동시성 1 의 차이는 재현 밴드(이전 33.12% · 이번 45.93%) 안이다. 동시성 2 의 차이 3.6% 는 이전 밴드 3.62% · 이번 3.78% 와 비슷하고, 동시성 4 의 차이 3.1% 는 두 밴드(2.31% · 2.69%)를 조금 넘는다. 이번 서버는 긴 입력 시험을 거친 뒤라 상태가 다를 수 있지만 원인은 확인하지 않았다.
- 실제 문장 디코딩(이전 측정과 같은 `x-pb` 서버 설정 · 12종 × 시드 3 · 512토큰 · 동시 1) · 전체 131.6 tok/s · 한국어 93.1 · 코드 155.3 · 추론 223.1 · 산문 114.7 · 프롬프트가 합성이 아니라 실제 문장이다 · **비교 불가** — 위 합성 수치는 실제 문장보다 훨씬 높게 나온다. 사용자가 기대할 값은 이쪽이다(testlog_26122223_뮤즈글리머15_1M_SD_탐색 §실제 프롬프트 디코딩).
- 같은 탐색의 다른 투기 디코딩 설정(greedy·표준 · 확률적만 · 블록만 · K=10 · K=7) · 동시성 1 의 세 회 값은 testlog_26122223_뮤즈글리머15_1M_SD_탐색 §Full bench 표 · 드래프트 샘플 방식 또는 K 만 다르다 · **형상 비교 가능** — 동시성 1 의 반복 편차가 커서 K=15 끼리의 순위 근거로는 쓰지 않았고, 선정은 실제 문장 비교로 했다(R1~R4).
- 자매 셀 131K 투기 디코딩 없음(`bench_report_26122216_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0`) · 동시성 1 · 2 · 4 에서 51.9 · 54.36 · 53.42 · 컨텍스트, KV dtype, 어텐션 백엔드, 투기 디코딩, 동시 요청 상한이 모두 다르다 · **비교 불가(형상 비교만)** — 합성 프롬프트에서 이 셀이 훨씬 빠르지만 그 비를 실제 문장의 배수로 쓰면 안 된다. 동시 16 까지 받는 용도는 131K 셀 쪽이다(이 셀은 동시 4 까지다).
- 자매 셀 131K DFlash-2 · 권장 샘플링 단일 요청 code 131.1 · korean 75.2 · reason 182.5 · story 94.5 tok/s · 프롬프트 묶음과 반복 수가 다르고 KV dtype·샘플 방식도 다르다 · **비교 불가** — 같은 조건의 짝비교를 하지 않았다(testlog_26122216_뮤즈글리머15_B언락 §C2 DFlash-2 (H3)).
- 외부 레퍼런스 업스트림 레시피 PR 75957(같은 모델 · RTX 4090 · stock) · DFlash-2 동시성 1 에서 121.2 tok/s · 컨텍스트와 KV 형식, 입력 조건이 이 셀과 같다는 기록이 없다 · **비교 불가**(plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §3. 외부 참조 수치). 1M + 투기 디코딩의 외부 수치는 찾지 못했다(plan_26122221_44_00_뮤즈글리머15_1M_SD_디코딩_탐색 §근거).

**판정 등급**: verdict PASS · 루브릭 권한 `explore`. 외부 기준과 목표 속도 없이 루프라인 기대값(primary 71.8 · floor 61.03 · ratio 3.902)만으로 낸 판정이라 "충분히 빠르다"는 보증이 아니다. 산정 입력 중 수락 길이 3.541284403669725 는 lite 레그에서 승계한 값이다. 측정값 280.17 은 그 값으로 계산한 토큰 상한 205.14(bench_report_26122223_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0 §루프라인 컨텍스트)를 넘는데, 합성 프롬프트 구간의 수락이 lite 구간보다 길기 때문이다(M4 · 엔진 로그의 창별 수락 길이는 3.4). 인증서는 explicit ∧ PASS 에서만 나오므로 없다(결손 아님). 판정은 발행 게이트가 아니라 표시이고 수치는 관측이다. 현행 full 정의는 충족한다(반복 3 ≥ 3 · GuideLLM). GPU · VRAM · 호스트 gpu-unlock 상태 · vLLM 버전 · 런타임 패치 · 투기 디코딩 설정 중 하나라도 다르거나, 긴 컨텍스트의 속도를 알고 싶으면 다시 잰다(이 스윕의 입력은 1024 토큰이다).
