# 03 · 결정론 측정 표, 측정 구성과 같은 조건의 비교

> 이 파일의 표는 인증서 · 리포트 · 스윕 산출물에서 **파싱만** 한 것이다. 합성하지 않았고, 재계산하지 않았다. 결측은 `미기재` · `N/A` 로 남는다(0 이 아니다).

## 3.1 측정 결과
<!-- FACT:measurement -->
| 키 | 값 | 출처 |
|---|---|---|
| `measured_utc` | 2026-12-18T05:13:56Z | sweep_index.generated_utc(output/single/benchlog/sweep_261218_inkling-combo) |
| `accept_len` | 2.036649214659686 | output/single/benchlog/sweep_261218_inkling-combo/verdict.json(output · verdict_rule 출력) measured_accept_len · 같은 값의 판정점 sweep_index.measured.spec_axis_source: inherited(lite_warm_inkling-combo.json) — 이 레벨에서 직접 측정한 값이 아닌 승계값 |
| `benchmark_mode` | full | measurement_config.bench_mode(bench_report(bench_report_26121814_inkling-2-mini_GB10_0.35.0.md)) |
| `decode_tps_conc1` | 40.6 | output/single/benchlog/sweep_261218_inkling-combo/verdict.json(output · verdict_rule 출력) measured_decode_tps |
| `floor_tps` | 34.21 | output/single/benchlog/sweep_261218_inkling-combo/verdict.json(output · verdict_rule 출력) rubric.floor |
| `generated_utc` | 2026-12-18T05:13:56Z | — |
| `lite.cold_ttft_ms` | 5964.6 | sweep_index.lite(output/single/benchlog/sweep_261218_inkling-combo) |
| `lite.engine_kv_gib` | 60.0 | sweep_index.lite(output/single/benchlog/sweep_261218_inkling-combo) — 서빙 yaml `kv-cache-memory-bytes: 64424509440`(60.0 GiB)의 **선언 클램프를 엔진이 되읽은 값**(측정 아님 · output/single/configs/inkling-combo.yaml) |
| `lite.engine_kv_tokens` | 1414155 | sweep_index.lite(output/single/benchlog/sweep_261218_inkling-combo) |
| `lite.engine_reserved_total_gib` | 80.19 | sweep_index.lite(output/single/benchlog/sweep_261218_inkling-combo) |
| `lite.engine_weights_gib` | 20.19 | sweep_index.lite(output/single/benchlog/sweep_261218_inkling-combo) |
| `lite.gen_src` | median_tpot | sweep_index.lite(output/single/benchlog/sweep_261218_inkling-combo) |
| `lite.gen_tps` | 38.89 | sweep_index.lite(output/single/benchlog/sweep_261218_inkling-combo) |
| `lite.kv_gib` | 60.0 | sweep_index.lite(output/single/benchlog/sweep_261218_inkling-combo) — 서빙 yaml `kv-cache-memory-bytes: 64424509440`(60.0 GiB)의 **선언 클램프를 엔진이 되읽은 값**(측정 아님 · output/single/configs/inkling-combo.yaml) |
| `primary_source` | expected_achievable(roofline×MBU) | output/single/benchlog/sweep_261218_inkling-combo/verdict.json(output · verdict_rule 출력) rubric.source |
| `primary_tps` | 40.25 | output/single/benchlog/sweep_261218_inkling-combo/verdict.json(output · verdict_rule 출력) rubric.primary |
| `ratio_M_over_primary` | 1.009 | output/single/benchlog/sweep_261218_inkling-combo/verdict.json(output · verdict_rule 출력) rubric.ratio_M_over_primary |
| `rubric_authority` | explore | output/single/benchlog/sweep_261218_inkling-combo/verdict.json(output · verdict_rule 출력) rubric.authority |
| `spec_on` | true | output/single/benchlog/sweep_261218_inkling-combo/verdict.json(output · verdict_rule 출력) measured_spec_on |
| `tolerance` | 0.15 | output/single/benchlog/sweep_261218_inkling-combo/verdict.json(output · verdict_rule 출력) rubric.tolerance |
| `verdict` | PASS | output/single/benchlog/sweep_261218_inkling-combo/verdict.json(output · verdict_rule 출력) verdict |
| `verdict_point_level` | 1 | sweep_index(output/single/benchlog/sweep_261218_inkling-combo · output) |
| `source` | 판정 원천(verdict.json) + sweep_index(output/single/benchlog/sweep_261218_inkling-combo · output) | — |

**`levels`**(1행 · 출처 sweep_index(output/single/benchlog/sweep_261218_inkling-combo · output))

| `level` | `status` | `accept_len` | `accept_len_source` | `completed` | `decode_tps` | `decode_tps_mean` | `failed` | `itl_ms_median` | `max_concurrency` | `measurement_ok` | `output_throughput` | `tpot_ms_median` | `ttft_ms_median` |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | ok | 2.036649214659686 | sweep_index.measured.spec_axis_source: inherited(lite_warm_inkling-combo.json) — 이 레벨에서 직접 측정한 값이 아닌 승계값 | 17 | 40.6 | 40.66 | 0 | 23.13146591186523 | 1 | true | 40.64082784552277 | 24.63095262646675 | 405.23695945739746 |
<!-- /FACT:measurement -->

## 3.2 부하 곡선
> 아래 절은 `render_bench_section.sh` 가 바인딩된 리포트(또는 스윕 색인)에서 렌더했다. 발행 린터가 같은 원천으로 다시 렌더해 diff 0 을 요구한다. 이 절은 다음 챕터 헤딩 직전까지이며 닫힘 표지가 없다(`render_bench_section.sh --verify --section 03-benchmark.md` 가 절 제목부터 다음 `## ` 직전까지 잘라 대조한다).

<!-- BENCH_SECTION -->

## 부하 스윕 곡선 — 동시성별 (결정론 파싱 · 손저작 ✗)

> 동시 요청 수를 부하 축으로 표시한다. 값이 있는 행은 원천에 기록된 해당 레벨의 대표 run(첫 완주 run)을 나타낸다.
> 반복 run의 warmup·요청 수·완료 결과는 서로 다를 수 있으므로 원천 기록을 함께 확인한다.
> `★판정점`은 원천이 표시한 판정 지점이며, 나머지 행은 그 레시피가 **부하에서 어떻게 되는지**를 말한다. 인증서 발행 여부는 판정과 루브릭 권한에 따른다.
> 출처: `bench_report_26121814_inkling-2-mini_GB10_0.35.0.md` (bench_report) · 소수 2자리 표시 반올림 · 결측은 `N/A`(0 이 아니다).
> 이 표는 스크립트가 파싱해 렌더한다 — 손으로 옮긴 수치가 아니며 `--verify` 가 diff 0 을 요구한다.

| 동시성 | decode t/s | 출력 tok/s | 총 tok/s | TTFT p50(ms) | ITL p50(ms) | 완료/실패 |
|---|---|---|---|---|---|---|
| 1 ★판정점 | 40.60 | 40.64 | 205.59 | 405.24 | 23.13 | 17/0 |

> ⚠ 레벨이 **하나뿐**이다 — 이 레시피의 부하 거동은 이 hint 로 알 수 없다. 곡선이 필요하면 재측정해야 한다(부재를 성능 판정으로 읽지 말 것).

_절삭된 레벨 없음(요청 전 레벨 완주)._

## 3.3 측정 구성
<!-- FACT:measurement_config -->
| 키 | 값 |
|---|---|
| `bench_mode` | full |
| `bench_mode_kind` | full |
| `downgrade_reason` | 미기재 |
| `bench_tool` | guidellm |
| `bench_tool_version` | 0.9.0 |
| `repeats` | 3 |
| `repeats_completed` | 3 |
| `source` | bench_report(bench_report_26121814_inkling-2-mini_GB10_0.35.0.md) |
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
| `source` | bench_report(bench_report_26121814_inkling-2-mini_GB10_0.35.0.md) 측정 구성 표 |
<!-- /FACT:dataset_provenance -->

<!-- FACT:bench_missing -->
> 인증서 비발행 판정(결손 아님) — `PASS` — 출처 output/single/benchlog/sweep_261218_inkling-combo/verdict.json(output · verdict_rule 출력) verdict · 인증서는 explicit ∧ PASS 판정에서만 나온다(루브릭 권한 `explore`).

**측정 결손** — 발행을 막지 않고 기재한다(부재와 실패는 다른 사실이다 · 차단은 양성 검출만).

| 코드 | 뜻 |
|---|---|
| `HINT_MISSING_SWEEP_LEVELS` | 부하 레벨이 1개 이하 — 부하 거동을 알 수 없다(경량 리포트는 동시성 곡선을 재지 않는다). |
<!-- /FACT:bench_missing -->

## 3.4 측정 명령 원문
<!-- FACT:tool_snapshots -->
**측정 도구 원문 4건**(측정 시각 이전 마지막 커밋의 바이트 · 발췌 머리 = `> [원문] <이름>@<rev12> §L<a>-<b>` · 다음 변경 = 측정 뒤 이 파일을 처음 바꾼 커밋 — 두 측정 사이에 도구가 바뀌었는지는 이 칸으로 가른다)

| 도구 | 역할 | 저장소 경로 | 리비전(커밋 UTC) | 다음 변경 | 발췌 출처 토큰 | 다시 얻기 |
|---|---|---|---|---|---|---|
| `sweep_bench.sh` | sweep | `.claude/skills/adversarial-benchmark/scripts/sweep_bench.sh` | `71a9ed185ad8` 2026-12-09T12:03:18Z | 96d2c7163ca9..HEAD 경로 이력에 변경 없음(지금 HEAD 까지 같은 바이트) | `sweep_bench.sh@71a9ed185ad8` | `git show 71a9ed185ad85ad461f313243685b0d58dfac2b0:.claude/skills/adversarial-benchmark/scripts/sweep_bench.sh` |
| `run_bench.sh` | bench | `.claude/skills/adversarial-benchmark/scripts/run_bench.sh` | `e7433b41cfdf` 2026-12-08T11:22:30Z | 96d2c7163ca9..HEAD 경로 이력에 변경 없음(지금 HEAD 까지 같은 바이트) | `run_bench.sh@e7433b41cfdf` | `git show e7433b41cfdfa3f4a5c1b8e9c174768e1f9aced9:.claude/skills/adversarial-benchmark/scripts/run_bench.sh` |
| `lite_bench.sh` | lite | `.claude/skills/adversarial-benchmark/scripts/lite_bench.sh` | `71a9ed185ad8` 2026-12-09T12:03:18Z | 96d2c7163ca9..HEAD 경로 이력에 변경 없음(지금 HEAD 까지 같은 바이트) | `lite_bench.sh@71a9ed185ad8` | `git show 71a9ed185ad85ad461f313243685b0d58dfac2b0:.claude/skills/adversarial-benchmark/scripts/lite_bench.sh` |
| `broad_search.sh` | driver-candidate | `.claude/skills/adversarial-benchmark/scripts/broad_search.sh` | `e7433b41cfdf` 2026-12-08T11:22:30Z | 96d2c7163ca9..HEAD 경로 이력에 변경 없음(지금 HEAD 까지 같은 바이트) | `broad_search.sh@e7433b41cfdf` | `git show e7433b41cfdfa3f4a5c1b8e9c174768e1f9aced9:.claude/skills/adversarial-benchmark/scripts/broad_search.sh` |

- `sweep_bench.sh` — 스윕 색인 조립자(output/single/benchlog/sweep_261218_inkling-combo/sweep_index.json · generated_utc = measured_utc 조인)
- `run_bench.sh` — 그 판본 sweep_bench.sh 가 레벨마다 부른다(`"$SDIR/run_bench.sh"`) · 색인에 레벨 기록
- `lite_bench.sh` — 그 판본 sweep_bench.sh 가 lite 레그로 부른다(`"$SDIR/lite_bench.sh"`) · 색인에 lite 기록
- `broad_search.sh` — 그 판본에서 sweep_bench.sh 를 부르는 스크립트 · 넘기는 --tool 상수 ['guidellm'] 가 이 측정과 어긋나지 않는다 — 이 선택기는 호출 기록을 조회하지 않는다(정적 소스 기반 후보이며 실제 드라이버 여부는 이 선택기에서 미검증). 별도 호출 관측과 이 판본의 실제 실행 바이트 결속은 구분한다
- `다시 얻기` = 그 커밋을 가진 클론에서의 명령이다(발행 원격 도달은 이 표가 판정하지 않았다).
- 그 판본의 .claude/skills/adversarial-benchmark/scripts/ 안에서 sweep_bench.sh 를 부르는 드라이버: broad_search.sh 후보(미검증)
- 측정 시각의 워킹트리(미커밋 편집)는 관측 대상 밖 — 이 바이트는 그때의 **커밋된** 판본이다
<!-- /FACT:tool_snapshots -->

> 이 절이 답하는 질문: 이 수치는 정확히 어떤 명령 · 도구 · 버전 · 입력 조건으로 쟀는가?

정확한 실행 명령 원문은 연결된 측정 리포트에 없다. 01 §1.4의 재구성 명령은 원문이 아니다. 스냅샷은 측정 시점의 커밋 버전이며, 미커밋 변경이 없었다는 증거는 아니다.

> [원문] bench_report_26121814_inkling-2-mini_GB10_0.35.0 §측정 구성
> | bench_tool | guidellm |
> | bench_tool_version | 0.9.0 |
> | bench_tool_version_source | measured(benchmarks.json metadata.guidellm_version) |
> | repeats | 3 |

동시성 1 판정점, synthetic 데이터, main 노드의 full 측정이다. 판정점 대표 run은 17개 요청을 완주했으며 반복 3회다. DSpark는 켜져 있고 위 acceptance length는 lite warm 측정에서 승계된 값이다. 측정 시각은 위 표에 있다.

lite 레그의 아래 원문은 랜덤 입력 512·출력 128, 범위 비 0과 ignore-eos를 지정한다. 요청 수와 warmup은 호출 인자로 주며, 이 셀의 cold와 warm 구성은 01 §1.4에 나뉘어 있다.

> [원문] lite_bench.sh@71a9ed185ad8 §L296-301
>     docker exec "$CTR" bash -lc "cd /tmp && vllm bench serve \
>       --backend $BACKEND --base-url http://localhost:$INPORT --endpoint $LITE_ENDPOINT \
>       --model '$MODEL_NAME' --tokenizer '$MODEL_PATH' --trust-remote-code \
>       --dataset-name random --random-input-len 512 --random-output-len 128 --random-range-ratio 0 \
>       --num-prompts $2 --max-concurrency 1 --request-rate inf --ignore-eos --num-warmups $3 \
>       --save-result --result-dir /tmp --result-filename 'lite_tmp.json'" \

GuideLLM 레그의 스냅샷 원문은 요청 형상과 ignore-eos를 다음과 같이 전달한다. 변수값은 스윕 입력에서 해소되며 아래 원문만으로 실제 호출값 전부를 확정하지 않는다. 스윕 색인과 실행 로그에는 입력 길이 1024, 출력 길이 256, 요청 수 16, warmup 2가 설정값으로 기록돼 있다. 위의 완주 17은 판정점 집계값으로, 설정 요청 수와 구분한다.

> [원문] run_bench.sh@e7433b41cfdf §L564-569
>   local guide_args=(run
>     --backend "kind=openai_http,target=$BASE_URL,model=$MODEL_NAME,request_format=$ENDPOINT,extras={\"ignore_eos\":true}"
>     --profile "kind=concurrent,streams=$CONC,warmup=$WARM_FRAC"
>     --data "$DATA_ARG" "${DATA_EXTRA[@]}"
>     --tokenizer "$TOK_ARG"
>     --constraint "kind=max_requests,count=$TOTAL_REQ"

## 3.5 like-with-like
<!-- FACT:bench_definition -->
**현행 full 정의**(`.claude/rules/docs.md:42` 원문 그대로):

> full 계측(lite 게이트 → `GuideLLM × 반복 ≥3` · lite ⊂ full)

| 항목 | 값 | 출처 · 사유 |
|---|---|---|
| 이 측정의 반복 수 | 3 | 측정 구성 표 repeats_completed(완주 · bench_report(bench_report_26121814_inkling-2-mini_GB10_0.35.0.md)) |
| 현행 정의의 반복 요건 | 3 | 위 정의 문장 |
| 이 측정의 도구 | guidellm | bench_report(bench_report_26121814_inkling-2-mini_GB10_0.35.0.md) |
| 현행 full 정의 충족 | 예 | 판정점 반복 3 ≥ 3 · 도구 guidellm |
<!-- /FACT:bench_definition -->

> 이 절이 답하는 질문: 이 수치를 다른 수치(이전 측정 · 자매 셀 · 외부 레퍼런스 · 다른 vLLM 버전의 hint)와 나란히 놓아도 되며, 이 측정은 어떤 판정 등급인가?

- 기준 셀: 같은 모델의 기준 설정은 explore REFUTE로 기록됐다. 소프트 지문 전체와 부하 원문 대조가 아직 완료되지 않아 수치 순위를 단정하지 않는다.
- 외부 레퍼런스: 동일 장치·부하의 대응 측정은 여기서 확인하지 못했다.

이 측정은 현행 full 정의를 충족하며 explore PASS다. 인증서는 explicit PASS에만 발행되므로 이 탐색 결과의 권위는 벤치 리포트와 판정 JSON에 있다. 이미지와 하드웨어 조건이 달라지면 재측정한다.
