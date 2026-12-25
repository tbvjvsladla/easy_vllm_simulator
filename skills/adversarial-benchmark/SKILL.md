---
name: adversarial-benchmark
description: >-
  실행 중인 vLLM serve 의 성능을 *적대적으로* 검증해 "기대 이하"를 게이트에서 차단한다. 결정론 루프라인
  (R_fp/R_token, spec-aware) + 외부 레퍼런스(E) + 사용자(c) 3중 루브릭으로 무장한 Devil's Advocate 가
  "이 서빙은 충분히 빠르다"는 주장을 공격 → 기각 시 recipe-explorer 를 자극해 전략 폐기·재탐색
  (loop-until-done). "서빙 성능 검증해줘", "벤치마크 돌려줘", "이 모델 너무 느린데", "디코드 속도 정상이야?",
  "기대 이하 성능 검증", "성능 게이트" 같은 지시에 발동. 측정=`vllm bench serve`(결정론), 적대 판정=LLM.
  실서빙을 기동하지 않는다(돌고 있는 serve 를 검증 — 기동은 recipe-explorer/compose). 근거: 적대적 검증
  패턴(Pattern 3) + 목표달성까지 반복(Pattern 6) · plan_26063014 · self-preference 사건 testlog_26063004.
---

# adversarial-benchmark

서빙 에이전트(recipe-explorer)의 **"떴다 = 잘됐다"** 주장을 **결정론 루프라인 + 외부 레퍼런스 + 사람**의 3중 루브릭으로 적대 검증해 기대 이하 성능을 게이트에서 차단하고, 기각 시 재탐색을 촉발하는 **런타임블럭 검증 스킬**이다. 기능 스모크는 *작동*만, 이 스킬은 *성능*을 별도 게이트한다.

> **§0.0 진입 전제 — 테라포밍-완수 Flag 게이트**: bench·verdict 는 돌고 있는 serve 전제다. 진입 시 `manifest_contract.sh --require-flag`가 manifest 실재·`terraforming.complete/branch_verified`·HW 사실·`model_source`를 검사하고, `self_role: sub`이면 `terraforming.issued_by: sub`와 `terraforming.confirmed_by: main` + `confirmed_at`까지 fail-closed 로 요구한다. 미발급이면 **info-only**(개념 설명 OK / bench·verdict ✗). SSH 가 프로비저닝된 endpoint 를 인증하며 unsigned Agent Card 는 discovery metadata 일 뿐 credential 이 아니다.

> 설계 원칙: **측정·루프라인·게이트는 결정론 스크립트**(`scripts/`, 관리 Rust crate 소유). LLM 은 **외부검색(E)·정성 진단·재탐색 힌트**만 생산하고 PASS/REFUTE 는 규칙이 결정한다. 정상 실행은 설치·빌드·Python 대체 계산을 하지 않으며, 새 노드는 Terraform Rust install/check 뒤 `bash scripts/build_rust.sh --offline`으로 빌드한다.

## Contract

- **Goal** — 돌고 있는 serve 의 디코드 성능을 3중 루브릭(루프라인 R · 외부 E · 사용자 c)으로 적대 검증해 PASS/REFUTE 를 결정론 판정한다.
- **When to invoke** — "성능 검증/벤치마크" 지시 · recipe 서빙 성공 직후 lite 자동 핸드오프 · 멀티노드 VRAM 밸런스 의심 · Max envelope 특성화 승인 시.
- **Inputs** — 측정 형상 프리셋(`config/guide-llm/<preset>.yaml` · 기본 `default_preset` · §4) · 루브릭 authority 3종(§2 · 기본 `weak`) · 라이브 serve(`:PORT/health` 200) · manifest · 모델 config/safetensors index.
- **Outputs** — `verdict.json`(PASS/REFUTE/NEEDS_RUBRIC/INVALID + `failure_axis`) · lite 채팅 표(경량 리포트 `--publish-report` = `mode: lite`) · full 종결 시 `docs/benchmark/` report(항상) + 인증서(**explicit ∧ PASS** 시만). 두 리포트 모두 측정 구성 표(`bench_mode`·도구·반복 N·`downgrade_reason`)를 싣는다.
- **full-bench 정의** — `full = lite ∪ GuideLLM × 반복 ≥3`(바인딩 `config/bench_bindings.yaml`: `full-bench: guide-llm`). 반복이 성립하지 않으면(판정점 run 실패 · 스윕 중단 창의 블랙박스 kill) `classify_cell.sh` 가 `bench_mode=lite` + `downgrade_reason ∈ {run_failed, blackbox_kill}` 로 강등한다. 포화 경계 클램프와 분산 폭은 강등 사유가 아니며, 반복 수 <3 선언은 금지(exit 2).
- **Mandatory procedural spine** — 아래 7단계(순서 고정).
- **State transitions** — **explicit PASS** 는 인증서로 `promotion-ready` 성능 조건을 채운다. 비인증 판정(weak·explore PASS·REFUTE)은 bench_report 판정 표(`## 판정 (표시만 …)`)가 근거이며 `policies/runtime/completion_gate.sh` 가 manifest rubric 계약과 교차검증한다. lite 는 `promotion-ready` 를 열지 않는다.
- **HITL/safety boundaries** — serve 기동 금지(미가동 시 중단·보고) · 모델 자동 다운로드 ✗ · 무승인 escalate/rebuild ✗ · 게이트는 결정론 규칙(LLM 다수결 ✗).
- **Deterministic commands** — `scripts/roofline.sh` · `run_bench.sh` · `parse_bench.sh` · `parse_guidellm.sh` · `verdict_rule.sh` · `judge_bench.sh` · `lite_bench.sh` · `lite_metrics.sh` · `sweep_bench.sh` · `broad_search.sh` · `bench_preset.sh` · `repeat_axis.sh` · `classify_cell.sh` · `bench_signals.sh` · `render_report.sh` · `render_sweep_map.sh` · `publish_benchmark_record.sh` · `max_envelope.sh` · `render_max_report.sh`.
- **Handoff contract** — 반증 셀 → `campaigns/<id>/escalation_candidates.jsonl`(`campaign_init --escalation-add`) · 종결 시 `--escalation-summary` 로 사람에게 상정 · 구조적 미달 → `upstream-version-watch` escalation · 증거 조회/입고 → `wiki-desk`(sidecar).
- **Owns (state)** — `bench-verdict` · `bench-report` · `bench-certificate` · `max-envelope`.

## Mandatory procedural spine

루브릭을 **먼저 세우고** 측정하고 **마지막에 규칙으로 판정**한다.

1. **Flag/게이트 확인**(§0.0) — `run_bench.sh` 진입 백스톱. 미가동 serve 면 중단·보고.
2. **루프라인 (a)**(spec-aware) — `roofline.sh` → `R_fp`/`R_token`/`expected_achievable`.
3. **serve 가동 확인** — `:PORT/health` 200 (로그 grep 금지).
4. **측정 M** — `run_bench.sh` → `parse_bench.sh`(warmup 폐기 + engine-log 교차).
5. **외부 레퍼런스 (b) E** — `references.md` warm-start → 검색 → 결과를 `--e-search {hit,empty,no}` 로 기록. 미시도 직행 ✗.
6. **판정(결정론 게이트)** — `judge_bench.sh <config> --authority {weak,explicit,explore}`(기본값 없음 · `verdict_rule.sh` 규칙 집행). PASS → done-게이트 클리어 / REFUTE → 기각 리포트 + escalation 후보 적재(`explore` 는 loop-until-done 해제) / NEEDS_RUBRIC → (c) 사용자 백스톱.
7. **종결 발행** — report(항상) + 인증서(`explicit ∧ PASS` 시만) 발행(`references/lite-and-publication.md` §2).

## Native GuideLLM resource decision

For Single Native, use the Terraforming-installed absolute `R/runtime/native/native_runtime` entrypoint for full, sweep, broad, lite and resource decisions. See [owner-private Native installation](../terraforming_node/references/install/native_runtime.md) and [Native runtime contract](references/native-guidellm.md).

Direct full runs, sweeps and broad cells carry the decision status in [the code table](../../rules/codes.tsv). On that status, read the authoritative JSON request under `R/output/single/benchlog/native_resource/CAMPAIGN/CELL/RUN/` (`hitl` prompt, two options, request ID) and present both options to the user (or delegated relay `status=input-required`, `hitl.needed=true`). `stage: before_full` and `stage: during_full` both require the same protected serving instance.

- `reply CELL RUN CAMPAIGN REQUEST_ID reduce-vllm` — authorizes upstream to reduce vLLM footprint, verify successor with `successor CELL NEW_RUN CAMPAIGN OLD_RUN REQUEST_ID`, and retry full.
- `reply CELL RUN CAMPAIGN REQUEST_ID lite-only` — authorizes lite on the verified current instance (`lite CELL --native-run-id RUN --backend BACKEND` → `retain-lite CELL RUN CAMPAIGN REQUEST_ID LITE_RAW`). Full certificates/hints still require valid full completion.

## Failure → reference routing

| 실패 신호 | 라우팅 대상 (정확 경로) |
|---|---|
| PASS/REFUTE/NEEDS_RUBRIC 판정 규칙·우선순위·밸런스 축 | `skills/adversarial-benchmark/scripts/verdict_rule.sh` |
| 루브릭 못 세움(E 빈손·spec 축 혼동) · 렌즈 설계 · 측정 사양 | `skills/adversarial-benchmark/references/rubric-and-lenses.md` |
| lite 스냅샷 이상치 · full 종결 report/인증서 발행 절차 | `skills/adversarial-benchmark/references/lite-and-publication.md` |
| 안전-최대 컨텍스트 특성화(reload 반복·하드다운 위험) | `skills/adversarial-benchmark/references/max-envelope.md` |
| M ≪ expected 이고 재탐색으로도 미달(구조적 의심) | `skills/upstream-version-watch/references/failure-recovery.md` |
| 이전 동일 모델/HW 성능 증거를 먼저 확인하고 싶음 | `skills/wiki-desk/SKILL.md` |

## 2. 루브릭 authority 모델

배경·`explore` 계약·발행 자격·밸런스 축 상세는 `references/rubric-and-lenses.md` §6 이다.

| 상태 | 루브릭 **정본** | 발동 조건 | `verdict_rule.sh` |
|---|---|---|---|
| **약한 권한**(기본) | **E**(외부 레퍼런스) | 사용자가 목표 tok/s 미명시 | `--authority weak` → E > c > expected. 모두 부재 → `NEEDS_RUBRIC` |
| **명시적 권한**(트리거) | **c**(사용자 목표) | 사용자가 HITL 로 *"목표 X tok/s"* 명시 또는 외부 검색→전략 수립 지시 | `--authority explicit --target-tps X` → c > E > expected. `--target-tps` 부재 = exit 2 |
| **탐색 권한**(트리거) | **E**(문턱 미사용) | 사용자가 HITL 로 *"목표 0/NULL/광범위 탐색"* 지시 | `--authority explore` → E > expected(`c` 부재). `--target-tps` 금지(exit 2) |

- 트리거(`explicit`·`explore`)는 **사용자 HITL 명시**로만 전환한다(에이전트 자기선언 ✗).
- 트리거 상태에서도 `rubric.reference_E` 는 칸 비교 상수로 보존한다. 산출물은 `rubric.authority`·`rubric.source` 를 스스로 밝힌다.
- 판정은 성능 게이트이지 발행 게이트가 아니다 — 인증서는 `explicit ∧ PASS` 때만 발행하며 `NEEDS_RUBRIC` 은 `OBSERVATION-ONLY` 관측 발행이다.

## 3. 두 실패축

| 축 | 의미 | 처리 |
|---|---|---|
| **루브릭 못 세움** | (a) 불확실 ∧ (b) 빈손 | → **(c) 사용자 백스톱**(`NEEDS_RUBRIC`) |
| **루브릭 못 충족** | M < 루브릭, 재탐색해도 미달 | → `scripts/bench_signals.sh stall` 이 정체 판정(반복 ≥3 full 이 `repro_band_pct` 를 넘는 이득일 때만 best-so-far 갱신, 연속 2라운드 무갱신 = `bench_stall` → 재개 가능 체크포인트 + best-so-far 발행 + 음성정직; 횟수 cap 없음; `explore` 면제). 구조적이면 `upstream-version-watch` escalation. |

- 이 스킬은 **측정·판정·후보 적재**만 소유하고 재탐색은 `vllm-recipe-explorer` 가 한다. `broad_search.sh cell` 이 반증 셀마다 `campaign_init --escalation-add` 로 후보를 쌓고 캠페인 종결 시 `--escalation-summary` 로 사람에게 올린다.

## 4. full-bench 측정 형상 프리셋

- **경로**: `config/bench_bindings.yaml`(도구 바인딩) · `config/<폴더>/<preset>.yaml`(기본 `default_preset`; `--preset <이름|경로>`).
- **knob 구조**: `owner`(agent|user) · 닫힌 `options` · `grade`(`auto` Agent 자유 · `confirm` 사전 승인 `--approved-by` 필수 · `escalate` 사람 핀만).
- **해소 순서**: CLI 사람 핀(`--pin K=V --pinned-by`) > `campaign.yaml budgets.bench_pins` > Agent 선택(`--knob-reason K=<코드>`) > 프리셋 default. Agent 선택이 사람 핀과 충돌하거나 `backend`·`bench_budget_mib` 가 미선언(`null`)이면 거부(exit 2).
- **서빙 상한 필터 & 기록**: 서빙 yaml 의 `max-num-seqs`·`max-model-len` 으로 선택지를 거르고 `sweep_index.json` `bench_knobs` 에 값·출처·등급·근거·제외분을 기록한다. `scripts/bench_preset.sh --self-test` 및 실행 시점 `bench_preset.sh resolve` 가 집행한다.

## 7. 스킬 경계 / 인터페이스

- **↔ `vllm-recipe-explorer`**: 측정·serve 인프라를 소비하고 적대 루브릭/게이트를 얹는다. 술어 ① 판정 소유는 `vllm-recipe-explorer/scripts/escalation_predicate.sh`.
- **↔ `upstream-version-watch`**: 구조적 성능 미달(M ≪ expected + 외부 확증) → escalation 역루프 핸드오프.
- **↔ `wiki-desk`**: 진입 시 warm-start 조회, 발행 시 입고(sidecar — report/인증서 소유는 이 스킬).
- **런타임블럭(서브 복제)**: 서브도 외부검색 도구를 갖고 이력을 `external_search[]` 로 회수한다(비-online egress 면 빈손 보고 후 루프라인-only 판정). lite 멀티 수집의 `nvidia-smi`/`/proc/meminfo` 읽기전용 probe 는 관측 평면이다.

## 8. 안전 / 금지

- **추론 서버를 기동하지 않는다**(예외: 별도 Max 오퍼레이션 이중 게이트). **측정 도구 컨테이너(GuideLLM)** 는 `--rm` + teardown trap 과 선언된 `--bench-budget-mib`(`--memory` 강제, 기본값 없음) 하에 이 스킬이 소유한다(`policy:HOST_SAFETY_LAYERED_DEFENSE.C10`).
- 모델 자동 다운로드 금지 · 무승인 escalate/rebuild 금지 · LLM 다수결 판정 금지 · lite 는 `verdict_rule` 미투입.
- **공허 PASS 금지**: E·c·expected 모두 유한 양수(`rubric.floor > 0`, `ratio_M_over_primary ≠ null`)를 요구하며 `<=0`/NaN/Inf/`tolerance ∉ [0,1)` 은 exit 2 fail-closed (`verdict_rule.sh --self-test`, `verify_distribution.sh` 상시 검증).

## 9. 보조 파일

**핵심 결정론 스크립트 (`scripts/*.sh` → Rust ELF)**
- `bench_preset.sh` + `config/bench_bindings.yaml` + `config/guide-llm/default_preset.yaml` — 측정 형상 프리셋 검증·해소·`--self-test`.
- `roofline.sh` — spec-aware R_fp/R_token/expected 산출 및 `accept_len_source` 어휘(`measured`|`declared`|`declared-absent`|`absent`, 무효 값 exit 2).
- `run_bench.sh` · `parse_bench.sh` · `parse_guidellm.sh` — 측정 M 실행(`--tool vllm|guidellm`, lite=`vllm` 고정) 및 동일 계약 파싱(`--accept-len-src` XOR `--spec-axis-absent` 필수).
- `dataset_prep.sh` · `bench_shell.sh` — 데이터셋 전처리·출처 사이드카·mapper/data 인자·셀/출력 경로 제어.
- `verdict_rule.sh` · `judge_bench.sh` — 결정론 판정 게이트(`--authority` 필수, spec 축 `SPEC_ACCEPT_LEN_MISSING` 포함) 및 roofline→verdict 원자적 교체 체인(`--out-dir`/`--no-publish`).
- `resolve_guidellm.sh` · `resolve_bench_tool.sh` + `bench_tool_pin.json` — 스테이징 버전 해소(최신 릴리즈, 실패 exit 3) 및 실행 평면 로컬 이미지 확인(`--tool-version` 필수, 부재 exit 3, digest 는 provenance 기재).
- `lite_bench.sh` · `lite_metrics.sh` · `conformance_full_superset_lite.sh` — lite ⊂ full 진입 게이트(exit 0/6/7/9), 5종 메트릭·판정(`lite_verdict`), 경량 리포트(`--publish-report`), full⊇lite 적합성 검사.
- `bench_signals.sh` — 벤치 내용 신호(`stall`, `server-death` 열벽 사살 판독, 다중 엔드포인트 `lite-aggregate`).
- `repeat_axis.sh` · `assemble_sweep_meta.sh` — 반복 축 단일 소유자(`FULL_REPEATS_MIN=3`, `resolve`/`record-run`/`aggregate-level`/`summarize`/`repetition_established`) 및 `sweep_index.json`·meta 조립.
- `sweep_bench.sh` · `render_report.sh` · `publish_benchmark_record.sh` — full 반복 스윕(run 1=`level_NN/`, k≥2=`run_KK/`, `--reassemble-only` 승계), 리포트 렌더, 인증서 발행(반복 축 산출물은 `bench_mode=full` 일 때만 full 인증서).
- `classify_cell.sh` — 셀 종결 3분류(`measured`/`serve_failed`/`measurement_void`), 노드 블랙박스 시각 대조(`downgrade_correlation`), `bench_mode.json` 원자 기록.
- `broad_search.sh` · `sweep_stop.sh` · `render_sweep_map.sh` — 광의의 탐색(`init`/`cell`/`status`/`map`, 이중 게이트, lockset `provenance` precheck), 정지 조건 평가(exit 0/3/2, 기본값 없음), 비순위 지도 렌더(`assert_no_ranking`).
- `max_envelope.sh` · `render_max_report.sh` — Max 오퍼레이션(별도 정체성, 이중 게이트).
- `resolve_topology.sh` — 벤치 6종의 `--topology` 미지정 해소기(`topology_parity.sh evaluate` 4자일치 PASS 기반, exit 0/3/5).
- `build_rust.sh` — 관리 Rust 환경으로 현재 노드용 release 빌드 및 자체검사 실행.
- 격리 자체검사(`verify_distribution.sh` 호출): `selftest_judge_bench.sh` · `selftest_lite_report.sh` · `selftest_lite_gate.sh` · `selftest_sweep_repeats.sh` · `selftest_sweep_meta.sh` · `selftest_broad_search_precheck.sh` · `selftest_broad_search_cell_args.sh`.
- 발행 명명 SSOT: `policies/runtime/doc_naming.sh` (`skills/wiki-desk/rust/src/doc_naming.rs`), 캠페인 검증: `campaign_template_validator.sh`.

**조건부 references(필요할 때만 연다)**
- `references/rubric-and-lenses.md` — 3중 방어막·밸런스 축·`vllm bench serve` 측정 사양·Devil's Advocate 렌즈·config 입력.
- `references/lite-and-publication.md` — lite 모드 + full 종결 report/인증서 발행·블랙박스 대조 표지.
- `references/max-envelope.md` — Max 오퍼레이션(컨텍스트 안전측 스텝업·이중 게이트·산출물).
- `references/native-guidellm.md` — Single Native GuideLLM 설치·자원 결정 계약.
- 기타: `fixtures/` · `config.example.yaml`.
