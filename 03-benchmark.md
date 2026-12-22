# 03 · 결정론 측정 표, 측정 구성과 같은 조건의 비교

> 이 파일의 표는 인증서 · 리포트 · 스윕 산출물에서 **파싱만** 한 것이다. 합성하지 않았고, 재계산하지 않았다. 결측은 `미기재` · `N/A` 로 남는다(0 이 아니다).

## 3.1 측정 결과
<!-- FACT:measurement -->
| 키 | 값 | 출처 |
|---|---|---|
| `measured_utc` | 2026-12-17T10:50:35Z | sweep_index.generated_utc(output/single/benchlog/sweep_qwen4_bf16_sm121_261217) |
| `accept_len` | 1.6858407079646018 | output/single/benchlog/sweep_qwen4_bf16_sm121_261217/verdict.json(output · verdict_rule 출력) measured_accept_len · 같은 값의 판정점 sweep_index.measured.spec_axis_source: inherited(lite_warm_qwen4-bf16-both.json) — 이 레벨에서 직접 측정한 값이 아닌 승계값 |
| `benchmark_mode` | full | measurement_config.bench_mode(bench_report(bench_report_26121719_qwen4-35b-a3b_GB10_0.35.0.md)) |
| `decode_tps_conc1` | 38.74 | output/single/benchlog/sweep_qwen4_bf16_sm121_261217/verdict.json(output · verdict_rule 출력) measured_decode_tps |
| `floor_tps` | 16.0 | output/single/benchlog/sweep_qwen4_bf16_sm121_261217/verdict.json(output · verdict_rule 출력) rubric.floor |
| `generated_utc` | 2026-12-17T10:50:35Z | — |
| `lite.cold_ttft_ms` | 292.0 | sweep_index.lite(output/single/benchlog/sweep_qwen4_bf16_sm121_261217) |
| `lite.engine_kv_gib` | 24.0 | sweep_index.lite(output/single/benchlog/sweep_qwen4_bf16_sm121_261217) — 서빙 yaml `kv-cache-memory-bytes: 25769803776`(24.0 GiB)의 **선언 클램프를 엔진이 되읽은 값**(측정 아님 · output/single/configs/qwen4-bf16-both.yaml) |
| `lite.engine_kv_tokens` | 1089193 | sweep_index.lite(output/single/benchlog/sweep_qwen4_bf16_sm121_261217) |
| `lite.engine_reserved_total_gib` | 91.08 | sweep_index.lite(output/single/benchlog/sweep_qwen4_bf16_sm121_261217) |
| `lite.engine_weights_gib` | 67.08 | sweep_index.lite(output/single/benchlog/sweep_qwen4_bf16_sm121_261217) |
| `lite.gen_src` | median_tpot | sweep_index.lite(output/single/benchlog/sweep_qwen4_bf16_sm121_261217) |
| `lite.gen_tps` | 41.54 | sweep_index.lite(output/single/benchlog/sweep_qwen4_bf16_sm121_261217) |
| `lite.kv_gib` | 24.0 | sweep_index.lite(output/single/benchlog/sweep_qwen4_bf16_sm121_261217) — 서빙 yaml `kv-cache-memory-bytes: 25769803776`(24.0 GiB)의 **선언 클램프를 엔진이 되읽은 값**(측정 아님 · output/single/configs/qwen4-bf16-both.yaml) |
| `primary_source` | expected_achievable(roofline×MBU) | output/single/benchlog/sweep_qwen4_bf16_sm121_261217/verdict.json(output · verdict_rule 출력) rubric.source |
| `primary_tps` | 18.82 | output/single/benchlog/sweep_qwen4_bf16_sm121_261217/verdict.json(output · verdict_rule 출력) rubric.primary |
| `ratio_M_over_primary` | 2.058 | output/single/benchlog/sweep_qwen4_bf16_sm121_261217/verdict.json(output · verdict_rule 출력) rubric.ratio_M_over_primary |
| `rubric_authority` | explore | output/single/benchlog/sweep_qwen4_bf16_sm121_261217/verdict.json(output · verdict_rule 출력) rubric.authority |
| `spec_on` | true | output/single/benchlog/sweep_qwen4_bf16_sm121_261217/verdict.json(output · verdict_rule 출력) measured_spec_on |
| `tolerance` | 0.15 | output/single/benchlog/sweep_qwen4_bf16_sm121_261217/verdict.json(output · verdict_rule 출력) rubric.tolerance |
| `verdict` | PASS | output/single/benchlog/sweep_qwen4_bf16_sm121_261217/verdict.json(output · verdict_rule 출력) verdict |
| `verdict_point_level` | 1 | sweep_index(output/single/benchlog/sweep_qwen4_bf16_sm121_261217 · output) |
| `source` | 판정 원천(verdict.json) + sweep_index(output/single/benchlog/sweep_qwen4_bf16_sm121_261217 · output) | — |

**`levels`**(1행 · 출처 sweep_index(output/single/benchlog/sweep_qwen4_bf16_sm121_261217 · output))

| `level` | `status` | `accept_len` | `accept_len_source` | `completed` | `decode_tps` | `decode_tps_mean` | `failed` | `itl_ms_median` | `max_concurrency` | `measurement_ok` | `output_throughput` | `tpot_ms_median` | `ttft_ms_median` |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | ok | 1.6858407079646018 | sweep_index.measured.spec_axis_source: inherited(lite_warm_qwen4-bf16-both.json) — 이 레벨에서 직접 측정한 값이 아닌 승계값 | 17 | 38.74 | 38.85 | 0 | 24.19020989361931 | 1 | true | 38.827402945095535 | 25.810382328927517 | 435.9984397888184 |
<!-- /FACT:measurement -->

## 3.2 부하 곡선
> 아래 절은 `render_bench_section.sh` 가 바인딩된 리포트(또는 스윕 색인)에서 렌더했다. 발행 린터가 같은 원천으로 다시 렌더해 diff 0 을 요구한다. 이 절은 다음 챕터 헤딩 직전까지이며 닫힘 표지가 없다(`render_bench_section.sh --verify --section 03-benchmark.md` 가 절 제목부터 다음 `## ` 직전까지 잘라 대조한다).

<!-- BENCH_SECTION -->

## 부하 스윕 곡선 — 동시성별 (결정론 파싱 · 손저작 ✗)

> 동시 요청 수를 부하 축으로 표시한다. 값이 있는 행은 원천에 기록된 해당 레벨의 대표 run(첫 완주 run)을 나타낸다.
> 반복 run의 warmup·요청 수·완료 결과는 서로 다를 수 있으므로 원천 기록을 함께 확인한다.
> `★판정점`은 원천이 표시한 판정 지점이며, 나머지 행은 그 레시피가 **부하에서 어떻게 되는지**를 말한다. 인증서 발행 여부는 판정과 루브릭 권한에 따른다.
> 출처: `bench_report_26121719_qwen4-35b-a3b_GB10_0.35.0.md` (bench_report) · 소수 2자리 표시 반올림 · 결측은 `N/A`(0 이 아니다).
> 이 표는 스크립트가 파싱해 렌더한다 — 손으로 옮긴 수치가 아니며 `--verify` 가 diff 0 을 요구한다.

| 동시성 | decode t/s | 출력 tok/s | 총 tok/s | TTFT p50(ms) | ITL p50(ms) | 완료/실패 |
|---|---|---|---|---|---|---|
| 1 ★판정점 | 38.74 | 38.83 | 197.47 | 436.00 | 24.19 | 17/0 |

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
| `source` | bench_report(bench_report_26121719_qwen4-35b-a3b_GB10_0.35.0.md) |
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
| `source` | bench_report(bench_report_26121719_qwen4-35b-a3b_GB10_0.35.0.md) 측정 구성 표 |
<!-- /FACT:dataset_provenance -->

<!-- FACT:bench_missing -->
> 인증서 비발행 판정(결손 아님) — `PASS` — 출처 output/single/benchlog/sweep_qwen4_bf16_sm121_261217/verdict.json(output · verdict_rule 출력) verdict · 인증서는 explicit ∧ PASS 판정에서만 나온다(루브릭 권한 `explore`).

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

- `sweep_bench.sh` — 스윕 색인 조립자(output/single/benchlog/sweep_qwen4_bf16_sm121_261217/sweep_index.json · generated_utc = measured_utc 조인)
- `run_bench.sh` — 그 판본 sweep_bench.sh 가 레벨마다 부른다(`"$SDIR/run_bench.sh"`) · 색인에 레벨 기록
- `lite_bench.sh` — 그 판본 sweep_bench.sh 가 lite 레그로 부른다(`"$SDIR/lite_bench.sh"`) · 색인에 lite 기록
- `broad_search.sh` — 그 판본에서 sweep_bench.sh 를 부르는 스크립트 · 넘기는 --tool 상수 ['guidellm'] 가 이 측정과 어긋나지 않는다 — 이 선택기는 호출 기록을 조회하지 않는다(정적 소스 기반 후보이며 실제 드라이버 여부는 이 선택기에서 미검증). 별도 호출 관측과 이 판본의 실제 실행 바이트 결속은 구분한다
- `다시 얻기` = 그 커밋을 가진 클론에서의 명령이다(발행 원격 도달은 이 표가 판정하지 않았다).
- 그 판본의 .claude/skills/adversarial-benchmark/scripts/ 안에서 sweep_bench.sh 를 부르는 드라이버: broad_search.sh 후보(미검증)
- 측정 시각의 워킹트리(미커밋 편집)는 관측 대상 밖 — 이 바이트는 그때의 **커밋된** 판본이다
<!-- /FACT:tool_snapshots -->

> 이 절이 답하는 질문: 이 수치는 정확히 어떤 명령 · 도구 · 버전 · 입력 조건으로 쟀는가?

이 셀은 GuideLLM 0.9.0을 사용한 full 측정으로 기록됐다. 위 표의 스냅샷은 측정 시각 이전 커밋의 파일이며, 해당 바이트가 실제 실행된 원문인지와 그 뒤 워크트리 변경 여부는 따로 확인해야 한다. 요청 조건은 각 원시 run과 보고서의 측정 환경을 함께 확인한다.

> [원문] sweep_bench.sh@71a9ed185ad8 §L12-13
> # 사용: sweep_bench.sh <config_name> [--topology single|multi] [--serve-plane docker|native] [--host-endpoint URL] [--engine-log PATH]
> #        [--tool-version X.Y.Z]  (GuideLLM 사람 선언 · 없으면 측정 진입 직전 최신 릴리즈 조회 · 조회 실패 = exit 2)

이 발췌는 도구가 제공하는 호출 형식이다. 이 형식만으로 실제 측정 시 호출된 명령줄을 확인한 것은 아니다.

> [원문] bench_report_26121719_qwen4-35b-a3b_GB10_0.35.0 §측정 구성
> | bench_mode | full |
> | bench_mode_kind | full |
> | bench_mode_source | runs[] 집계(판정점 level 1 완주 3 ≥ full 정의 3) |
> | downgrade_reason | N/A |
> | downgrade_reason_source | N/A |
> | bench_tool | guidellm |
> | bench_tool_version | 0.9.0 |


## 3.5 like-with-like
<!-- FACT:bench_definition -->
**현행 full 정의**(`.claude/rules/docs.md:42` 원문 그대로):

> full 계측(lite 게이트 → `GuideLLM × 반복 ≥3` · lite ⊂ full)

| 항목 | 값 | 출처 · 사유 |
|---|---|---|
| 이 측정의 반복 수 | 3 | 측정 구성 표 repeats_completed(완주 · bench_report(bench_report_26121719_qwen4-35b-a3b_GB10_0.35.0.md)) |
| 현행 정의의 반복 요건 | 3 | 위 정의 문장 |
| 이 측정의 도구 | guidellm | bench_report(bench_report_26121719_qwen4-35b-a3b_GB10_0.35.0.md) |
| 현행 full 정의 충족 | 예 | 판정점 반복 3 ≥ 3 · 도구 guidellm |
<!-- /FACT:bench_definition -->

> 이 절이 답하는 질문: 이 수치를 다른 수치(이전 측정 · 자매 셀 · 외부 레퍼런스 · 다른 vLLM 버전의 hint)와 나란히 놓아도 되며, 이 측정은 어떤 판정 등급인가?

이 측정은 lite 포함 GuideLLM 3회 완주인 현행 full 정의에 부합한다. explore PASS는 roofline 기준의 관측이며 외부 비교값이 없어 전역 최적 증명이 아니다. 앞선 FP8 초안 헤드 또는 다른 입력 길이의 측정은 동일 형상 비교가 아니므로 순위로 쓰지 않는다. 다른 드라이버, 이미지, 모델이나 부하로 옮길 때는 강한 식별 키와 소프트 지문 전체를 확인하고 재측정한다. acceptance length는 측정 결과다.

