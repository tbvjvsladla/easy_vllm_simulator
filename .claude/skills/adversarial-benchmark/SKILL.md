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

서빙 에이전트(recipe-explorer)의 **"떴다 = 잘됐다"** 주장을, **결정론 루프라인 + 외부 레퍼런스 + 사람**의
3중 루브릭으로 무장한 **Devil's Advocate**가 적대적으로 공격해 **기대 이하 성능을 사람이 눈치채기 전에
게이트에서 차단**하고, 기각 시 recipe-explorer 를 **자극해 전략을 폐기·재탐색**시키는(loop-until-done)
**런타임블럭 검증 스킬**. 동기 = self-preference 사건(에이전트가 DeepSeek 15 t/s 를 "천장"으로 자기-선호 →
사용자 외부 레퍼런스가 반증; testlog_26063004). **기능 스모크는 *작동*만, 이 스킬은 *성능*을 별도 게이트.**

> **§0.0 진입 전제 — 테라포밍-완수 Flag 게이트 (헌법 §테라포밍-완수 Flag 게이트 따름정리 · plan_26063018)**: bench·verdict 는 *돌고 있는 serve* 전제 — 그 serve 자체가 recipe/upstream(=Flag)을 거쳤다(**전이적 게이트**). 직접 진입 시에도 `manifest_contract.sh --require-flag`가 manifest 존재·`terraforming.complete/branch_verified`·HW 사실·model source를 검사하고, `self_role: sub`이면 `terraforming.issued_by: sub`(서브 자기조립)와 `terraforming.confirmed_by: main` + `confirmed_at`(메인 감독 확인)까지 fail-closed로 요구한다. 미발급이면 **info-only**(루프라인 개념 설명 OK / bench·verdict ✗)다. SSH가 프로비저닝된 endpoint를 인증하며 unsigned Agent Card는 capability/discovery metadata일 뿐 실행 readiness의 credential이나 면제가 아니다. egress는 스캔 시점 attestation이고 서브는 자기 검색 이력을 `external_search[]`로 회수한다.

> 설계 원칙(하네스 엔지니어링): **측정·루프라인·게이트는 결정론 스크립트**(`scripts/`). LLM 은 **외부검색(E)·
> 정성 진단·재탐색 힌트**만 생산해 결정론 게이트에 투입한다. PASS/REFUTE 는 규칙이 결정(LLM 다수결 아님).

## Contract

- **Goal** — 돌고 있는 serve 의 디코드 성능을 3중 루브릭(루프라인 R · 외부 E · 사용자 c)으로 적대 검증해 PASS/REFUTE 를 결정론으로 판정하고, 기각 시 재탐색 힌트를 낸다.
- **When to invoke** — "성능 검증/벤치마크" 지시 · recipe 서빙 성공 직후 lite 자동 핸드오프 · 멀티노드 VRAM 밸런스 의심 · (별도 오퍼레이션) Max envelope 특성화 승인 시.
- **Inputs** — full-bench 측정 형상 프리셋(`config/guide-llm/<preset>.yaml` · 기본 `default_preset` · §4) · `config.yaml`(대상 config_name·`reference_tps`/`target_tps`/`tolerance`/`realistic_fraction` — 사람 참고용 예시이며 스크립트는 읽지 않는다) · **루브릭 authority 상태 3종**(§2 — 기본 `weak`, 사용자 HITL 트리거 시 `explicit` 또는 `explore`) · 라이브 serve(`:PORT/health` 200) · manifest(gpu_model·interconnect·topology) · 모델 config/safetensors index.
- **Outputs** — `verdict.json`(PASS/REFUTE/NEEDS_RUBRIC/INVALID + failure_axis) · lite 채팅 표(inform-only · lite-only 셀은 `--publish-report` 로 경량 리포트 `mode: lite`) · full 종결 시 `docs/benchmark/` report(항상) + 인증서(**explicit ∧ PASS** 시만 — `judge_bench.sh` 자동 발행 조건). 두 리포트 모두 **측정 구성 표**(bench_mode · 도구 · 반복 N · downgrade_reason)를 싣는다(hint lite 통로의 파싱 계약 · 2026-09-14 · plan_26091407 §4.5).
- **full-bench(추상 이름) = 현재 구현체 GuideLLM** — 바인딩은 `config/bench_bindings.yaml` 한 줄(`full-bench: guide-llm`)이고, 측정 형상의 기본값·선택지·등급은 `config/guide-llm/default_preset.yaml` 하나가 소유한다(§4 · 2026-10-10 · `plan_26101011`). 구현체가 바뀌면 바인딩 한 줄과 새 도구 폴더의 프리셋만 바뀐다. 스크립트 인자 `--tool guidellm`·산출물 필드명은 그대로다.
- **full bench 의 정의** — **`full = lite ∪ GuideLLM × 반복 ≥3`**(2026-09-14 · `plan_26091407` §4.4 · 사용자 결정 Q3). 동시성 스윕의 각 레벨을 같은 serve 에 **반복 ≥3** 으로 잰다 — 반복은 분산·신뢰성의 최소조건이고, 1회 측정에는 산포 추정치 자체가 없다. 판정 게이트는 불변이며 재현 밴드는 **기재**다. 반복이 성립하지 않으면(**기계 이벤트만** — **판정점**(동시성 1)의 run 실패 · 스윕이 멈춘 자리의 노드 블랙박스 kill) 그 셀은 `bench_mode=lite` + `downgrade_reason ∈ {run_failed, blackbox_kill}` 로 **강등**되고(확정 `classify_cell.sh`), 분산(밴드 폭)은 강등 사유가 아니다. 포화 경계에서 스윕이 멈춘 것(적응 상한 클램프 — 경계 레벨의 첫 run 실패든 후속 run 실패든)은 강등이 아니다. 반복 수 < 3 은 선언할 수 없다(lite 만 재려면 lite 통로).
- **Mandatory procedural spine** — 아래 §Mandatory procedural spine 의 7단계(순서 고정).
- **State transitions** — **explicit PASS** 는 인증서로 `promotion-ready` 의 성능 조건을 채운다. 인증서가 발행되지 않는 판정(weak·explore 의 PASS · REFUTE)은 bench_report **판정 표**(`## 판정 (표시만 …)` 의 `verdict`·`루브릭 권한` 행)가 요구 증거이고, `completion_gate` 가 그 표를 manifest rubric 계약(floor>0 · ratio · primary_source · 출처 표시)과 교차검증한다(2026-09-29 · plan_26092908 §4.8 — 인증서를 손으로 만들지 않는다). lite 는 어떤 상태도 진행시키지 않는다. 최종 상태 판정은 `.claude/policies/runtime/completion_gate.sh` 소유.
- **HITL/safety boundaries** — **serve 를 기동하지 않는다**(미가동 시 중단·보고) · 모델 자동 다운로드 ✗ · 무승인 escalate/rebuild ✗ · 무한 기각 ✗(cap → Model-C) · 게이트는 규칙(LLM 다수결 ✗).
- **Failure → reference routing** — 아래 §Failure → reference routing 표(증상 → 정확 경로).
- **Deterministic commands** — `scripts/roofline.sh` · `run_bench.sh` · `parse_bench.sh` · `verdict_rule.sh` · `lite_bench.sh` · `lite_metrics.sh` · `sweep_bench.sh` · `bench_preset.sh` · `repeat_axis.sh` · `classify_cell.sh` · `render_report.sh` · `publish_benchmark_record.sh` · `max_envelope.sh` · `render_max_report.sh`.
- **Handoff contract** — 반증된 셀 → `campaigns/<id>/escalation_candidates.jsonl` 에 후보 한 줄(`campaign_init --escalation-add`) · 종결 시 `--escalation-summary` 를 사람이 읽고 발동 여부를 정한다 · 구조적 → `upstream-version-watch` escalation · 증거 조회/입고 → `wiki-desk`(sidecar).
- **Owns (state)** — `bench-verdict` · `bench-report` · `bench-certificate` · `max-envelope`

보고서·지도·인증서의 실행 진입은 위 `.sh` 런처이며 실제 계산·명명·발행은 같은 관리 Rust crate가 소유한다. 새 노드에서는 Terraform Rust install/check 뒤 `bash scripts/build_rust.sh --offline`로 노드에서 빌드한다(실제 스킬 디렉터리 기준). 정상 실행은 설치·빌드·Python 대체 계산을 하지 않으며, 이 스킬의 런처·Rust 실행파일은 이 스킬의 Python 을 띄우지 않는다(2026-11-16 · plan_26111615 — lite·sweep 자체검사가 묻는 hint reader·evidence publisher·completion gate 는 hint-publisher·policy 의 Rust 라이브러리를 직접 부르고(`owner_bridge` 는 더 이상 인터프리터를 띄우지 않는다), 토폴로지 판정자는 `.py` 유무와 무관하게 항상 native helper 다 — 원본 변종 호환 경로·명시 인터프리터 경로는 폐지돼 요청하면 이름 붙은 구성 오류다). 옛 연결면 파일(`*_native.py`/`reporting_native.py`·`topology_legacy_api.py`)은 삭제됐다(plan_26111615). 산문 문서 명명의 TypeScript 소유자는 별도로 유지된다.

## Mandatory procedural spine

필수 순서다 — 루브릭을 **먼저 세우고** 측정하고 **마지막에 규칙으로 판정**한다(순서를 바꾸면 자기-선호가 들어온다).

1. **Flag/게이트 확인**(§0.0) — `run_bench.sh` 진입 백스톱. 미가동 serve 면 **기동하지 말고 중단·보고**.
2. **루프라인 (a)**(결정론, spec-aware) — `roofline.sh` → `R_fp`/`R_token`/`expected_achievable`.
3. **serve 가동 확인** — `:PORT/health` 200. 로그 grep 금지(거짓양성).
4. **측정 M** — `run_bench.sh` → `parse_bench.sh`(warmup 폐기 + engine-log 교차).
5. **외부 레퍼런스 (b) E** — Devil's Advocate 가 `references.md` warm-start → 검색 → 결과를 `--e-search {hit,empty,no}` 로 **기록**. 미시도 상태로 6단계 직행 ✗.
6. **판정(결정론 게이트)** — `judge_bench.sh <config> --authority {weak,explicit,explore}` (roofline→verdict 체인 · 권한 인자 필수 · 기본값 없음). 판정 규칙 자체는 `verdict_rule.sh --authority {weak,explicit,explore}`(§2 — 기본 `weak`; 사용자가 목표를 HITL 명시했을 때만 `explicit`; 사용자가 *광범위 탐색/목표 미설정*을 HITL 지시했을 때만 `explore`). PASS → done-게이트 클리어 / REFUTE → 기각 리포트 + **escalation 후보 적재** → 종결 HITL(cap 한정, **`explore` 에서는 해제** — 다음 항목으로 진행) / NEEDS_RUBRIC → (c) 사용자 백스톱.
7. **종결 발행** — cap 소진 or PASS 로 종결되면 사람용 report(항상) + 인증서(explicit ∧ PASS 시만) 발행(`references/lite-and-publication.md` §2).

## Failure → reference routing

| 실패 신호 | 라우팅 대상 (정확 경로) |
|---|---|
| PASS/REFUTE/NEEDS_RUBRIC 판정 규칙·우선순위·밸런스 축 | `.claude/skills/adversarial-benchmark/scripts/verdict_rule.sh` |
| 루브릭을 못 세움(E 빈손·spec 축 혼동) · 렌즈 설계 · 측정 사양 | `.claude/skills/adversarial-benchmark/references/rubric-and-lenses.md` |
| lite 스냅샷 이상치 · full 종결 report/인증서 발행 절차 | `.claude/skills/adversarial-benchmark/references/lite-and-publication.md` |
| 안전-최대 컨텍스트 특성화(reload 반복·하드다운 위험) | `.claude/skills/adversarial-benchmark/references/max-envelope.md` |
| M ≪ expected 이고 재탐색으로도 미달(구조적 의심) | `.claude/skills/upstream-version-watch/references/failure-recovery.md` |
| 이전 동일 모델/HW 성능 증거를 먼저 확인하고 싶음 | `.claude/skills/wiki-desk/SKILL.md` |

## 2. 루브릭 authority 모델 — 트리거 기반 (2026-08-15 신설 · `plan_26081514` Q4/Step 5)

> **왜 필요했나**(본 세션 실증): 이 스킬은 **약한 권한**만 갖고 있었다 — E(외부 레퍼런스)가 무조건
> 정본이라, 사용자가 HITL 로 목표를 명시해도 E 가 이겼다. R0~R3 사다리에서 **E=41 t/s 가 REFUTE**
> 를 내는데 **사용자 목표 30 t/s 는 PASS** 인 상태가 되어, 진행하려면 매번 사람 서명(성능 면제 · 2026-10-11 폐기)이
> 필요했다. 루브릭 정의는 **이 스킬이 소유**하므로 권한 전환도 여기서 정의한다.

| 상태 | 루브릭 **정본** | 발동 조건 | `verdict_rule.sh` |
|---|---|---|---|
| **약한 권한**(기본) | **E**(외부 레퍼런스) | 사용자가 목표 tok/s **미명시** | `--authority weak`(기본) → E > c > expected. E 부재 ∧ c 부재 ∧ expected 산출불가 → `NEEDS_RUBRIC`(사용자 백스톱) |
| **명시적 권한**(트리거) | **c**(사용자 목표) | ⓐ 사용자가 HITL 로 *"목표 X tok/s"* 명시 **or** ⓑ *"외부 커뮤니티 자료 검색→tok/s 확인→서빙전략 수립"* 지시 | `--authority explicit --target-tps X` → c > E > expected. `--target-tps` 부재 = **fail-closed(exit 2)** |
| **탐색 권한**(트리거 · 2026-08-22 신설) | **E**(외부 레퍼런스) — 단 **문턱으로 쓰지 않는다** | 사용자가 HITL 로 *"목표 0 / NULL / None / 광범위 탐색"* 지시 | `--authority explore` → **E > expected**(`c` 칸 **부재**). `--target-tps` 는 **금지(exit 2)** |

- **트리거 발동 시 c 달성 = PASS** 이며 사람 서명이 불요하다(본 세션 B1 마찰의 제거점).
- ★ **판정(PASS/REFUTE)은 성능 게이트이지 발행 게이트가 아니다**(2026-10-11 사용자 결정 · `plan_26101104` Step 1 · 계약 v8 §3.2).
  어느 권한이든 hint 발행(승격) 자격은 **서빙 성립 ∧ lite·full 유효 측정**이고, 판정은 태그 배너·카탈로그 판정 열로 **표시만**
  된다. PASS/REFUTE 가 모는 것은 이 스킬의 **loop-until-done**(재탐색)뿐이다. 인증서는 여전히 **explicit ∧ PASS** 때만 발행된다.
  사람 서명 성능 면제 필드는 **폐기**됐다(writer 가 없어 실제로 열린 적이 없다 · M1 실례).
- ★ **기준 부재 = `OBSERVATION-ONLY`** — c 도 E 도 없고 expected 도 산출 불가해 `verdict_rule.sh` 가 `NEEDS_RUBRIC`(사다리 공백)을
  내는 셀(마이너·파인튜닝·Unknown 아키텍처)은 발행 기록에서 `--verdict OBSERVATION-ONLY --verdict-json-src <verdict.json>` 으로
  **관측 발행**한다(판정 주장 ✗ · 인증서 ✗ · 루프 없음). 같은 `NEEDS_RUBRIC` 이라도 물리 초과(문턱은 있다)·spec accept_len 결손은
  관측 전용이 아니다 — 발행기가 거부한다(루브릭·측정을 고친다).

### 2.1 `explore` 계약 — 게이트 미설정 상태 (`plan_26082219` D2·U1)

> **`--target-tps 0` 은 explore 가 아니다.** 상수 0 투입은 **loud reject(exit 2)** 이며 explore 로 자동
> 매핑하지 **않는다** — 자동 매핑은 에이전트/스크립트가 authority 를 전환하는 것이고(트리거는 사용자만
> 당긴다), 산출물에서 사용자가 `weak` 를 의도했는지 `explore` 를 의도했는지 구분 불가하게 만든다
> (표시 없는 권한 전환 금지). 오타(`3O`→파싱실패 0)가 조용히 탐색모드가 되는 것도 같은 이유로 막는다.

- **`c` 칸을 사다리에서 제거한다.** explore 의 정의가 *"목표를 세우지 않는다"* 이므로 `c` 는 존재해서는
  안 되는 값이다. 칸을 남겨두면 "explore 인데 목표가 있다"는 **모순 상태가 표현 가능**해지고, 그 모순이
  다시 침묵 폴백의 자리가 된다. 출력의 `rubric.target_c` 는 explore 에서 **항상 `null`** 이고
  `rubric.candidates[]` 에 `{"source":"c(user_target)","state":"absent-by-authority"}` 로 남는다.
- **`E` 는 explore 에서도 사라지지 않는다** — `weak` 와 동일하게 1순위이며 `rubric.reference_E` 상수
  보존 규칙은 **전 authority 불변**이다(칸 비교의 성립 조건).
- **실질은 오케스트레이션 해제다**: REFUTE 여도 다음 항목으로 진행한다(loop-until-done 해제). 이는 판정
  규칙이 아니라 오케스트레이션 계약이므로 산출물이 `rubric.loop_until_done: false` 로 스스로 밝힌다.
  ⚠ 해제 대상은 *재탐색 강제*이지 `reconciliation_cap` 이 아니다 — §3 의 cap→Model-C 규율은 **불변**이다.
- ★ **hint 발행 자격(승격 기준)이 바뀐다 — `explore` 에서는 성능 판정이 게이트가 아니다**(2026-08-22
  사용자 결정 · `plan_26082219` U1 해소):

  | | `weak`·`explicit` | **`explore`** |
  |---|---|---|
  | 승격 게이트(= hint 발행 자격 · 2026-10-11 통일) | **서빙 성립(기능) ∧ 유효 측정**(`floor > 0` ∧ `ratio ≠ null` ∧ `primary_source` ∧ 출처 표시) — 판정 무관 | **동일** — 서빙 성립(기능) = 모델이 실제로 떠서 curl 통신으로 응답을 낸다 **∧ 유효 측정** |
  | `PASS`/`REFUTE` 의 지위 | **성능 게이트** — loop-until-done(재탐색)을 몬다 · 발행은 막지 않는다(표시만) | **서술** — 벽 지도 데이터(어디서 얼마나 못 미쳤나) · loop-until-done 해제 |

  - "서빙 성립"의 기계 증거는 `runtime.health_ok ∧ containers[].oom_killed=false ∧
    runtime.functional_smoke_passed` 이며, 이는 `completion_gate.sh` 의 **runtime tier 가 이미 강제**한다
    (그 관문을 통과하지 못하면 어떤 authority 로도 evidence-complete 에 못 간다).
  - **공허 PASS 배제 규칙은 어느 authority 에서도 불변이다** — `floor = 0` 은 **어떤 모드에서도** 승격
    불가다. explore 가 무는 것은 *문턱의 높이*이지 *측정의 유효성*이 아니다.
  - 인증서 이음매(2026-09-29 해소 · plan_26092908 §4.8 · 옛 "잔여 경계" 2026-08-22 의 후계): 인증서는
    **explicit ∧ PASS 때만 발행**된다(PASS-only 규칙은 그대로다 · `judge_bench.sh`). explore 로 끝난 항목은
    PASS 든 REFUTE 든 인증서를 갖지 못하고, 그 승격은 **manifest rubric carrier**
    (발행기가 `verdict.json` 에서 옮긴 `rubric_authority`·`floor_tps`·`ratio`·`primary_source` · 출처 표시
    `rubric_source`) 경로로 열린다 — `completion_gate` 가 bench_report 판정 표의 `verdict`·`루브릭 권한` 행을
    그 carrier 와 교차검증하고(`CERTIFICATE_WAIVED_NON_ISSUING_AUTHORITY` · 불일치 = `CERTIFICATE_WAIVER_UNCORROBORATED`),
    공허 PASS 배제(floor>0 ∧ ratio)도 carrier 에서 그대로 요구한다(`CERTIFICATE_WAIVED_RUBRIC_CONTRACT_UNMET`).
    권한의 출처 표시가 없으면(옛 manifest) 종전대로 인증서를 요구한다(fail-closed). 그 전에는 explore PASS 셀이
    게이트의 인증서 요구에 막혀 인증서를 손으로 만들었다(DS4F · 2026-09-28).
- ★ **밸런스 축(`--node-vram-gib`)도 explore 에서는 서술이다**(2026-08-22 · U1 후속). 노드간 VRAM
  편차는 decode-tps 축과 **직교**하지만 성질은 같은 *성능 문턱*이므로, explore 에서 그것만 게이트로
  남기면 U1 계약이 옆문으로 뚫린다. 값은 종전대로 전부 기록하되(`balance.pass` · `balance_dev` ·
  `node_vram_gib`) **`verdict` 를 `REFUTE` 로 뒤집지 않는다**.
  - 우회의 실체: 밸런스가 `verdict` 를 뒤집으면 → 인증서가 **PASS 때만 발행**되는 규칙에 걸려 미발행 →
    인증서가 없으면 당시 `completion_gate.py` 의 explore 승격 경로(`cert_rubric_authority=='explore'`)가
    닫혀 사람 서명을 강요했다(역사 · 2026-10-11 발행 게이트 통일 뒤로는 발행이 막히지 않는다). 지금도 뒤집지 않는
    이유는 explore 의 **서술 계약**이다 — 뒤집으면 해제한 loop-until-done 이 이 축으로 되살아난다.
  - **`weak`·`explicit` 은 종전 그대로 게이트다** — `balance_dev > --balance-tol` → `REFUTE` +
    `failure_axis="balance"` + recipe-explorer loop-back. 이 완화는 **explore 에만** 적용된다.
  - 출력이 스스로 밝힌다(헌법 §결정론 규율 — 출처 표시): `balance.gates_verdict` 가 `true`(게이트) /
    `false`(서술)이며, explore 의 편차 초과는 `refuted_claims` 가 아니라 `diagnosis_hint` 에 **벽 지도
    데이터**로 적힌다(기각 목록과 서술을 섞지 않는다).
- **E 는 사라지지 않는다** — 트리거 상태에서도 `rubric.reference_E` 로 **칸 비교용 상수**로 보존된다.
  R0~R3 같은 사다리 비교는 "모든 칸이 같은 E 로 재어졌다"가 성립 조건이므로, 우선순위만 바뀌고
  **상수 자체는 불변**이어야 한다. E 를 지우면 칸 간 비교가 무효가 된다.
- **트리거는 사용자만 당긴다**(에이전트 자기선언 ✗ — `explicit`·`explore` 둘 다). 근거: c 가 정본이
  되면 낮은 목표로 검증을 우회할 수 있고, explore 는 문턱 자체를 내리므로, 두 전환 모두 **HITL 명시**
  로만 성립한다 — 이것이 남용 방어의 전부다.
- **게이트는 여전히 결정론**이다 — authority 는 *어느 상수를 정본으로 쓸지*만 고르고, PASS/REFUTE
  판정 자체는 `verdict_rule.sh` 의 규칙이 한다(LLM 다수결 ✗ — §8 불변).
- 판정 출력의 `rubric.authority` · `rubric.source` 로 **어느 권한에서 잰 판정인지 산출물이 스스로
  밝힌다**(헌법 §결정론 규율 — 출처 표시). 표시 없는 권한 전환은 금지다.

## 3. 두 실패축 (반드시 구분)

| 축 | 의미 | 처리 |
|---|---|---|
| **루브릭 못 *세움*** | (a) 불확실 ∧ (b) 빈손 | → **(c) 사용자 백스톱**(`NEEDS_RUBRIC`) |
| **루브릭 못 *충족*** | M < 루브릭, recipe 재탐색해도 미달 | → `reconciliation_cap` 한정 루프 → 소진 시 **구조적**=escalation 역루프(upstream rebuild) / **전략소진**=음성정직+best-so-far. **무한 기각·무한 루프 금지** |

- 매 iteration = serve(재)기동(recipe/compose) → 벤치 측정 → 적대 판정. teardown 규율 = recipe Phase-2 동일(통합메모리 OOM 보호).
- **누가 누구를 부르나**: 이 스킬은 *측정+판정+후보 적재*만 소유. **재탐색은 recipe-explorer 가** 한다. ★ 2026-09-11(plan_26091108 R6): 종전 문장은 `next_strategy_hint` 를 에이전트가 나른다고 적었는데 **그 이름을 생성하거나 소비하는 코드가 저장소 전체에 0 건**이었다 — 산문에만 있는 루프는 돌지 않는다(camp-26090918 은 셀이 12번 죽는 동안 전략 재수립을 한 번도 제안하지 않았다). 이름을 은퇴시키고 실제 기구로 바꾼다: `broad_search.sh cell` 이 반증 셀마다 `campaign_init --escalation-add` 로 후보를 쌓고(각 줄은 술어 ① 판정을 함께 든다), 캠페인 **종결 시** `--escalation-summary` 가 그것을 사람에게 올린다. 중간 발동하지 않는 이유: 빌드 평면 재전략은 통제변인을 바꾸므로 그 뒤 셀이 앞 셀과 비교 불가가 된다. recipe 측정/serve 재구현 금지.

## 4. full-bench 측정 형상 프리셋 — Agent knob · 사용자 knob (2026-10-10 · `plan_26101011`)

> **왜**: 사용자가 벤치를 통째로 맡겨도 Agent 가 측정 형상을 잘못 고르지 못하게 하려고 knob 을 도구 폴더에
> 자산화했다. 이력 61건 중 input_len 1024 가 59건이었다 — 기본값이 코드 안에 있어 "누가 왜 그 값을 골랐나" 가
> 남지 않았다. 산문 규칙 대신 **선택지 목록 + 등급**으로 적는다(JEV System One 의 판독성만 차용 · 보정 확률 ✗).

- **자리**: `config/bench_bindings.yaml`(full-bench → 도구 폴더) · `config/<폴더>/<preset>.yaml`(기본 `default_preset`).
  사용자가 같은 폴더에 커스텀 프리셋을 만들고 `sweep_bench.sh --preset <이름|경로>` 로 고른다(같은 스키마 검증).
- **knob 마다 세 가지**: `owner`(agent = explorer 서빙전략에서 파생 · user = 사용자만) · `options`(닫힌 선택지 — 밖은
  누가 넣어도 거부) · 선택지별 `grade` = **누가 그 값을 여나** — `auto` Agent 자유 · `confirm` 셀별 사전 승인(plan HITL ·
  캠페인 선언 확인 팝업의 사람 발화 전사 `--approved-by`)이 있을 때만 · `escalate` 사람 핀으로만. 기동 중 새 차단점 ✗.
- **해소 순서**: 사람 핀(`--pin K=V --pinned-by <전사>`) > 사람 핀(`campaign.yaml budgets.bench_pins` · 반복 수는
  `budgets.repeats`) > Agent 선택(스윕 플래그 + `--knob-reason K=<근거 코드>`) > 프리셋 default. 근거 코드의 정의
  자리는 프리셋의 `reason_codes` 하나다. Agent 선택이 사람 핀과 다르면 거부(조용히 덮지 않는다).
- **서빙 상한 필터**: explorer 서빙 yaml 의 `max-num-seqs`(레벨) · `max-model-len`(input+output)으로 선택지를 거르기만
  한다 — 제외분·사유는 기록되고, 남는 것이 없거나 context 를 넘으면 거부. 적응 클램프는 별개다(프리셋 = 무엇을 재려
  했나 · truncation = 어디서 멈췄나).
- **기본값 없음 유지**: `backend` · `bench_budget_mib` 는 default 가 `null` 이다(값이 없으면 기동 거부 — 2026-09-07 · §4.8).
- **기록**: `sweep_index.json` 최상위 `bench_knobs` — 프리셋 이름·경로 · 바인딩 · knob 별 값/출처(preset|campaign|
  cli_pin|agent)/등급/근거 코드/필터 제외분 · 승인·핀 전사. 재조립은 측정 시점 기록을 승계한다.
- **집행자 둘**: 리뷰 시점 `scripts/bench_preset.sh --self-test`(verify_distribution) · 실행 시점 `bench_preset.sh resolve`
  (sweep_bench 가 부하 전에 부른다 · 위반 = exit 2). 판정 knob(error rate · 노드 간 허용치 · 루브릭)은 판정 평면이라
  프리셋 밖이고, lite(`vllm bench serve`)는 이번 범위 밖이다(`config/<도구>/` 로 나중에 붙인다).

## 7. 스킬 경계 / 인터페이스

- **↔ recipe-explorer**: recipe 의 측정·serve 인프라를 **소비**, 위에 적대 루브릭/게이트만 얹는다. 기각 시 escalation 후보로 적재하고 종결 HITL 이 재탐색을 **승인**한다(feasibility 탐색은 recipe, performance 목표는 이 스킬이 주입). 술어 ① 의 판정 소유는 `vllm-recipe-explorer/scripts/escalation_predicate.sh` 다.
- **↔ upstream-version-watch**: "루브릭 못 충족 + 구조적" → **escalation 역루프** 핸드오프(M≪expected + 외부 확증 = 적대 증거). upstream 이 버전핀/rebuild 소유(승인 게이트).
- **↔ wiki-desk**: 진입 시 warm-start(이전 동일 모델/HW 성능 증거 우선소비), 새 testlog 발행 시 입고. wiki 는 **sidecar** — 벤치 report/인증서/verdict 의 **소유자가 아니다**(이 스킬이 소유).
- **블럭 분류 = 런타임블럭(서브 복제)**: 서브가 자기 모델에 자율 실행. **(b) 외부검색 arm = 서브도 웹 도구를 직접 갖는다**(2026-09-04 B안) — 검색 이력은 `external_search[]` 로 메인에 회수돼 자산이 된다. egress 가 `online` 이 아니면 **빈손을 빈손이라고 보고**하고 루프라인-only 로 판정한다(빈손과 미수행은 다른 사실이다). lite 스크립트(`lite_bench.sh`·`lite_metrics.sh`)도 런타임블럭이라 **git-tracked 로 서브 자동 전파**.
- **lite 멀티 수집의 A2A 관측 평면**: 서브 `nvidia-smi`/`/proc/meminfo` **읽기전용 probe** 는 health 폴링과 **동형 관측 평면**이지 "서브 작업코드/설정 재스캔·직접교정 금지"와 **다른 평면**이다(관측 ≠ 재스캔·교정).

## 8. 안전 / 금지

- **serve 를 기동하지 않는다**(돌고 있는 serve 검증만). 미가동 시 중단·보고. — 예외는 **별도 오퍼레이션 Max**(reload 를 스스로 소유, 이중 게이트).
  - ★ **이 금지의 목적어는 추론 서버다**(2026-09-04 명문화 · `plan_26090415` §3.2). 원문이 "어떤 컨테이너도"로 읽히면 오늘의 `docker exec` 조차 금지되어 현실과 모순된다. **측정 도구 컨테이너는 teardown 계약 하에 이 스킬이 소유한다** — full 모드의 GuideLLM 이 그것이다. 소유의 기준은 **기동이 아니라 정리**다: 실질 실패모드는 "누가 띄웠나"가 아니라 "크래시가 컨테이너를 흘렸나"이므로 `--rm` + 모든 종료 경로의 teardown trap 이 계약이며, 메모리 예산은 **선언에서만** 오고(`--bench-budget-mib` · 기본값 없음) 커널이 `--memory` 로 강제한다. Max 의 이중 게이트는 여기 적용하지 않는다 — Max 가 이중인 이유는 추론 서버를 reload 해 통합메모리 OOM 이력에 직결되기 때문이고, 측정 도구는 그 축을 건드리지 않는다. 정본 술어는 `policy:HOST_SAFETY_LAYERED_DEFENSE.C10`.
- 모델 자동 다운로드 금지(NAS 부재면 중단). 결정론 스크립트는 외부 네트워크 호출 없음 — **단 검증기 (b) 외부검색은 허용·의무**(모델획득 격리 한정).
- 무승인 자동 escalate/rebuild ✗(escalation 은 승인 게이트). 무한 기각·무한 루프 ✗(cap → Model-C).
- 게이트(PASS/REFUTE)는 결정론 규칙 — LLM 다수결로 결정하지 않는다. lite 는 `verdict_rule` 에 투입하지 않는다(inform-only).
- **공허 PASS 는 구조적으로 불가하다**(`plan_26082219` D1): 사다리 세 칸(E·c·expected) 모두 단일 술어
  `rubric_candidate()` 로 *유한 양수* 검사를 통과해야 낙찰된다 ⇒ `rubric.floor > 0` ∧
  `rubric.ratio_M_over_primary ≠ null` 이 **항상** 성립한다. `--target-tps 0`/`--reference-tps 0`/
  `--tolerance 1` 은 **exit 2 loud reject**(조용한 무문턱 PASS 금지). `verdict_rule.sh --self-test` 가
  이 불변식을 상시 단언하고, `verify_distribution.sh`(Rust) 가 매 검증마다 그 자체검사를 **실행**한다.

## 9. 보조 파일

**결정론 스크립트**
- `config/bench_bindings.yaml` · `config/guide-llm/default_preset.yaml` · `scripts/bench_preset.sh` · `scripts/bench_preset.sh --self-test` — full-bench 바인딩 · 측정 형상 프리셋(유일한 기본값 층) · 로더/해소기(단일 소유자 · `validate`/`resolve`) · 리뷰 시점 거부 묶음(§4 · 2026-10-10 · `plan_26101011`).
- `scripts/roofline.sh` — (a) spec-aware R_fp/R_token/expected(manifest+config/index). **accept_len 은 R_token 과 expected_achievable(= realistic_fraction × accept_len × R_fp) 양쪽에 곱해진다** — E·c 가 없으면 expected 가 primary 이므로 accept_len 은 상한만이 아니라 합격선을 움직인다(2026-09-14 · plan_26091407 F6). 그래서 값 옆에 `accept_len_source` 를 싣고 그 닫힌 어휘를 이 파일이 소유한다: `measured`(판정 레벨 measured.json 실측 승계) · `declared`(사람 `--accept-len` 명시) · `declared-absent`(spec 미선언 — 1.0 이 정상) · `absent`(실측도 명시도 없음 — 1.0 은 자리표시자, 뜻은 판정기가 정한다). 무효 값(비유한·<1)은 조용히 1.0 으로 눕히지 않고 exit 2 다(모델을 읽기 전에 판정한다). ⚠ `parse_guidellm` 의 `spec_axis_source=declared-absent`(lite 승계원 부재 명시)는 **다른 층의 같은 토큰**이며 이 어휘로 옮기지 않는다 — roofline 기준으로는 선언 지문에 따라 `absent` 또는 `declared-absent` 다.
- `scripts/run_bench.sh` · `scripts/parse_bench.sh` — 측정 M(+engine-log 교차). `--tool vllm|guidellm`(기본 `vllm`)이 도구를 고른다 — **lite 는 언제나 `vllm bench serve`**, full 만 GuideLLM 으로 간다(도구 구성 `full = lite ∪ GuideLLM` · 반복 축을 포함한 정의는 위 **full bench 의 정의**). 두 경로를 이질적으로 유지하는 것이 설계다: 통합하면 같은 버그가 양쪽에 균일하게 먹어 **일치해 보이면서 둘 다 틀리는** 상태가 되고, 실제로 그 이질성이 실결함 2건을 잡았다(2026-09-01·09-03).
- `scripts/parse_guidellm.sh` — GuideLLM `benchmarks.json` → **`parse_bench` 와 동일 계약**의 측정 M(소비자가 도구를 몰라도 되게). 정본 지표도 그대로 `1000/median(TPOT)`. **spec 축은 추측하지 않고 요구한다** — GuideLLM 은 수용길이를 보고하지 않는데 `verdict_rule` 은 `spec_on` 으로 물리 상한을 R_token/R_fp 중에서 고르므로, 조용한 False 는 거짓 판정이 된다. `--accept-len-src`(같은 스윕 lite 레그에서 승계) 또는 `--spec-axis-absent`(부재 명시) 중 **정확히 하나**가 필수다. 승계원은 **`vllm bench serve` 결과**여야 한다 — lite raw 포인터 문서(`bench_warm_json` …)를 넘기면 exit 2(2026-09-14: 종전에는 포인터 문서를 받아 None 을 조용히 승계해 spec 선언 GuideLLM 스윕이 전부 결손으로 기록됐고, `sweep_bench.sh` 는 이제 포인터가 가리키는 warm JSON 을 넘긴다). **`--self-test`**(G1~G25 · 실측 산출물 픽스처 포함).
- `scripts/verdict_rule.sh` — 결정론 PASS/REFUTE 게이트(**`--authority weak|explicit|explore`** = E>c>expected / c>E>expected / E>expected(c 부재)(§2), like-with-like, spec-off 강제함수, 밸런스 축 — **`explore` 에서 밸런스는 게이트가 아니라 서술**(§2.1)). `explicit` + `--target-tps` 부재, `explore` + `--target-tps` 존재, `--target-tps|--reference-tps ≤0·NaN·Inf`, `--tolerance ∉[0,1)` 은 전부 **fail-closed(exit 2)** — 침묵 폴백 금지. **spec 축**(2026-09-14 · plan_26091407 §4.1): `--spec-declared on|off|unknown`(sweep meta 승계) × `roofline.accept_len_source` 로 물리 상한을 고른다 — `off` → R_fp(결손 아님) · `on` ∧ 실측/명시 → R_token · `on` ∧ 결손/무효 → **`NEEDS_RUBRIC` + `reason_code: SPEC_ACCEPT_LEN_MISSING`**(failure_axis=establish · 1.0 자동 대체 ✗) · `unknown`(지문 없는 과거 sweep) → 종전 `measured.spec_on` 보존. `off` ∧ 실측 spec_on 은 측정 우선 + 불일치 기재(게이트 ✗) · `off` ∧ 실측 spec_off 인데 accept_len > 1 이 곱해졌으면 상한 R_fp + 불일치 기재. 해소 결과는 `rubric.spec_axis` 로 산출물에 실린다. `SPEC_ACCEPT_LEN_MISSING` 의 소유는 이 파일이다. **`--self-test`** 로 T1~T23 결정론 자체검사(파일 입력 불요 — T16 = explore 밸런스=서술 회귀 · T18~T23 = spec 축).
- `scripts/resolve_guidellm.sh` — **버전 해소(스테이징 평면)**. 기본은 **최신 릴리즈**를 GitHub Releases 에서 결정론으로 해소하고(`--version` 으로 선언 override), `--record` 로 `bench_tool_pin.json` 에 병합한다. 네트워크로 못 풀면 **조용히 옛 버전으로 떨어지지 않고 exit 3**(버전을 선언하라). **`--self-test`**(T1~T9).
- `scripts/resolve_bench_tool.sh` + `bench_tool_pin.json` — **실행 평면의 해소·기록**. 네트워크를 쓰지 않고 로컬 이미지를 확인만 한다. 이미지 부재는 **자동 pull 하지 않고 exit 3**(사전 스테이징 계약 — airgap-safe 불변식 보존). **2026-09-05(`plan_26090516` ③ 3-8 · `audit_26090515` G-C3): digest 드리프트 게이트(exit 4)는 삭제됐다** — 핀=버전고정은 "기본은 최신 릴리즈"라는 결정과 충돌해 버전을 올릴 때마다 하네스를 고쳐야 했다. digest 는 이제 **관문이 아니라 측정 provenance** 이며, 실제로 돈 이미지의 digest·요청 포맷이 런별 사이드카(`bench_tool_<config>.json`)를 거쳐 인증서 소프트 지문(`bench_tool_image_digest`·`bench_endpoint`·`bench_max_error_rate`)과 hint 동봉 문서의 **측정 구성 표**에 실린다(기재 · 게이트 ✗ · 축 A/B). **`--self-test`**(P1~P9).
- `scripts/judge_bench.sh` — **루브릭 권한 통로**(roofline → verdict 체인). `--authority` 는 **필수이며 기본값이 없다** — 권한은 사용자 HITL 트리거이지 스크립트의 판단이 아니고, 기본값을 두면 "사용자가 약한 권한을 골랐다"와 "아무도 안 골랐다"가 구분 불가가 된다(이것이 1년간 explore 인증서 0건이었던 원인이다). 권한↔`--target-tps` 조합 규칙은 **복제하지 않고** `verdict_rule.sh` 의 exit 2 를 그대로 전달한다. 루프라인 입력은 `sweep_index.json` meta 에서 **승계**한다(파생 복제 ✗). **accept_len 은 승계 XOR 부재 명시**다(2026-09-14 · plan_26091407 §4.1 — `parse_guidellm` 의 규율을 동형 적용): 사람 `--accept-len` → `declared` · 없으면 판정 레벨 `level_NN/measured.json` 의 유효 실측 → `measured` · 실측 없음 ∧ `meta.spec_declared=off` → `declared-absent` · 그 밖 → `absent`(결손 여부는 판정기가 정한다). spec 선언 지문 `meta.spec_declared`(`sweep_bench.sh` 가 서빙 yaml·러너 sh 의 `speculative-config` 에서 기록 · 부재 = `unknown`)는 판정기에 `--spec-declared` 로 넘긴다. 사람 명시가 유효 실측을 덮으면 `accept_len_evidence` 에 `shadowed measured=<v>` 를 남긴다(기재만). roofline/verdict 는 **짝으로 원자적 교체**한다 — 둘 다 임시 자리에 쓰고 둘 다 성공했을 때만 옮기므로, 제자리 재판정이 exit 2 로 끝나도 정본 짝이 찢어지지 않는다. 재판정 자리는 `--out-dir DIR`(roofline/verdict 를 sweep 디렉터리가 아닌 DIR 에 쓰고 **인증서 자동 발행을 억제**) · 제자리 억제는 `--no-publish`. **`--self-test`**(`scripts/selftest_judge_bench.sh` · J1~J11 — 배포되는 사본을 임시 git 저장소에서 돌리고 발행기는 스텁 · roofline 조합 계약 직접 음성대조 포함 · verify_distribution 이 매번 부른다).
- **lite ⊂ full(2026-09-29 · `plan_26092923`)** — lite 는 full 의 **첫 단계이자 진입 게이트**다. `lite_metrics.judge_lite` 가 성립만 판정해 raw 에 `lite_verdict` 를 적는다(pass · measurement_path_failed · server_failed — 임계값 없음 · 단일 권위) · `lite_bench.sh` 종료코드 0/6/7 은 그 파생이고 호출부는 raw 부재·모르는 값을 불통과로 읽는다. `sweep_bench.sh` 는 lite 불통과면 **GuideLLM 에 들어가지 않고** 6/7 로 끝난다. lite 통과는 **lite 등급 인증서**(`benchmark_mode: lite` · `verdict: not_applicable` · `lite_verdict: pass`)를 연다 — β lite-only 셀은 `--publish-report`, γ 강등 셀은 sweep 경로. 그 인증서는 hint 발행 자격의 근거이고 **성능 완료는 여전히 full 인증서만** 연다(completion_gate). α 서빙 직후 자동 핸드오프는 판정을 기록·보고만 한다. ② `server_failed` 는 **재발동 제안**까지 기계가 나른다(2026-09-29 `plan_26092923_58_27`): `classify_cell --lite-raw` 가 셀 사유 `lite_server_failed` 로 옮기고 캠페인 셀이면 `campaign_init --cell-set --lite-raw` 가 cap 차감·제안을 적으며 explorer 가 그 셀의 cap 을 줄인다(실행은 사람 승인). native 평면은 `--engine-log` 필수(lite·sweep). 계약 검사 `conformance_full_superset_lite.sh` E·E②(게이트 포함 · D1 연결거부 픽스처 · ② 배선) · 격리 시험 `selftest_lite_gate.sh` K1~K8.
- `scripts/lite_bench.sh` · `scripts/lite_metrics.sh` — lite 오케스트레이터 + 5종 메트릭 렌더 + lite 판정. `--publish-report`(기본 off — 자동 핸드오프·full 스윕 lite 레그는 발행하지 않는다)면 종결부가 `render_report.sh --lite-only` 로 경량 리포트를 발행하고, 실패는 exit 5(raw 는 남는다). 격리 자체검사 `scripts/selftest_lite_report.sh`(shim · L1~L10 · verify_distribution 이 매번 부른다).
- `scripts/repeat_axis.sh` — **full bench 반복 축의 단일 소유자**(2026-09-14 · plan_26091407 §4.4). `FULL_REPEATS_MIN`(=3 · `campaigns/_template/campaign.schema.json` `budgets.repeats.minimum` 과 자체검사가 **교차검증**) · 반복 수 해소 `resolve`(argv `--repeats` > 활성 캠페인 `campaign.yaml budgets.repeats` > full 정의값 3 · 활성 캠페인 해소는 Rust native 캠페인 읽기면(role-contract · Python 0) · 출처를 값 옆에 적는다 · <3·비정수·선언 파손은 exit 2 · 해소자 부재만 fail-loud 대체) · run 경계 기록 `record-run` · 레벨 집계 `aggregate-level`(대표 run = 첫 완주 run 의 `measured.json` 에 `runs[]`·`repeats_completed`·`repro_band_pct`·`repro_band_source=measured(n=N)`·`repeat_kind` 를 덧붙이고 **대표 필드는 그대로** 둔다) · 요약 `summarize`(레벨별 완주·재현 밴드 `(max−min)/mean×100`·레벨 run 시도 합·**스윕이 멈춘 자리** `stop` ∈ {`repeat-break`(대표 run 이 선 레벨의 run k≥2 실패), `clamp`(레벨 첫 run 실패 · 경계 사실 `clamp_run`)}와 시각 대조 창 = 직전 run 시작~끊긴 run 끝) · **반복 조건** `repetition_established`(범위 = 판정점 — 판정점 완주 ≥3 이면 성립 · 경계 레벨의 반복 중단은 적응 상한 클램프 · 판정점에서 끊기면 불성립 · 경계 밖 정의 미만·runs[] 부재·판정점 부재는 판정 불가). 블랙박스 사인은 보지 않고 bench_mode 도 확정하지 않는다. `repeat_kind` 는 `warm-rerun`(구현)·`cold-restart`(선언 슬롯만). **`--self-test`**(A1 · B1~B3 · P1~P2 · R1~R9 · G1~G9 · H1~H11).
- `scripts/sweep_bench.sh` · `scripts/render_report.sh` · `scripts/publish_benchmark_record.sh` — full 종결 스윕·report·인증서. **반복 축**(2026-09-14): `sweep_bench.sh --repeats N`(생략 시 `repeat_axis resolve` · `--campaign-id` 로 캠페인 지정 · **N<3 명시는 exit 2** · 선언 오류도 부하 전에 exit 2)이 레벨마다 run 1..N 을 같은 serve 에 연속으로 잰다 — run 1 은 `level_NN/`(종전 배치 · 판정점·인증서·judge_bench 승계가 읽는 대표 run), run k≥2 는 `level_NN/run_KK/`. **반복 대상은 레벨 측정 레그**이고 lite 선행 레그는 1회다(cold TTFT 는 반복하면 cold 가 아니다 · 레벨 run 들이 그 lite warm JSON 을 spec 승계원으로 함께 쓴다). 레벨 첫 run 실패는 종전 적응 상한 클램프(절삭 · 경계 사실 `repetition.clamp_run`)이고, run k≥2 실패는 **반복 중단 즉시 신호**(남은 반복·상위 레벨 중단 — 끊긴 동시성은 반복해 버티지 못한 포화 경계라 클램프와 같은 이유 · truncation.log `truncated-above … repeat-break`)다. 이 스크립트는 raw `runs[]`·`sweep_index.repetition`(요청·출처·레벨별 완주·밴드·멈춘 자리)만 쓰고, **종료부에서 판정 소유자 `classify_cell.sh`(bench-mode 모드)를 불러** 판정 기록 `bench_mode.json` 을 남긴다(규칙 복제 ✗ — 정규 경로 sweep_bench → judge_bench → render_report·인증서에서도 기록이 생긴다 · 실패는 스윕을 죽이지 않고 경고). 재조립(`--reassemble-only`)은 요청 반복·출처·클램프 경계 사실을 기존 index 에서 **승계**하고 선언을 다시 읽지 않으며(측정하지 않은 반복 수 ✗ · 반복 인자를 주면 exit 2), 복원 레벨을 **기존 index 의 levels[]** 로 한정한다(디스크에 남은 이전 스윕의 level_NN 부활 ✗ · 재스윕은 이전 `run_KK` 를 먼저 걷어낸다). `render_report.sh` 는 스윕 표·절삭 블록(hint 파서의 형식 계약) **뒤**에 반복 절(완주/요청 · run 순 decode · 밴드 · 멈춘 자리 · bench_mode·사살 대조)을 렌더한다 — 판정 기록의 부재·판독 실패·다른 측정의 기록은 **발행을 막지 않고** "미확정 — 사유" 로 적는다(리포트는 항상 발행 · 명시 `--bench-mode-json` 이 그러면 exit 2). `publish_benchmark_record.sh` 는 반복 축 산출물(`repetition.requested` 가 정수)이면 판정 기록(`classify_cell.read_bench_mode_record` · `bench_mode_kind`)이 **full 일 때만** `benchmark_mode: full` 인증서를 낸다 — 강등(lite)·기록 부재·낡음·판정 불가(집계 실패 등)는 PASS 여도 미발행이고(거짓 주장 ✗ · 강등 셀의 통로는 lite · plan §4.5 `--downgrade-from`), 완주 수를 다시 세지 않는다. 반복 축 이전 산출물은 종전대로다. 인증서는 대표 run 1회 값과 스윕 측정시각 1개만 실어 반복이 인증서 키를 늘리지 않는다. 격리 실행 자체검사 `scripts/selftest_sweep_repeats.sh`(부하 도구 shim · 실측 GuideLLM 픽스처 · N1~N8(정규 경로 판정 기록·기록 결손 fail-soft 포함) · R1(재조립 레벨 한정) · 실패주입 F1~F8(판정점 끊김·경계 반복 중단 대칭·클램프 사살·트립 단독·집계 실패) · V1 · A1~A4 · broad_search 배선 B1~B7(노드 간 허용오차 전달·짝 검사·셀 종결 대조 노드) · multi 배선 끝-끝 M1~M2(sweep_bench·broad_search → classify_cell 허용오차 전달) · 리포트 대조 불가 표지 R★ · verify_distribution 이 매번 부른다 · E2E 정상 경로는 강등 경로를 밟지 않으므로 이것이 그 경로의 상시 증거다). `sweep_bench.sh` 는 meta 에 **spec 선언 지문**(`spec_declared` ∈ on|off|unknown · `spec_declared_k` · `spec_declared_source`)을 싣는다 — 주석 줄은 선언이 아니고, config yaml 부재는 `off` 가 아니라 `unknown` 이다. `--reassemble-only` 는 기존 index 의 지문을 **승계**하고, 없을 때만 현재 파일로 계산하되 출처에 `retro(reassemble …)` 표지를 붙인다. GuideLLM 레벨의 spec 축 승계원은 `_spec_axis_args` 가 정한다 — lite raw 포인터가 가리키는 warm JSON 을 파서 술어(`inherit_accept_len`)로 먼저 판정하고, 무효면 사유를 truncation.log 에 적고 부재 명시로 강등한다(스윕을 죽이지 않는다 · 파서 거부 사유도 절삭 로그에 남는다). 회귀는 `scripts/selftest_sweep_meta.sh`(조립 heredoc·`_spec_axis_args` 구간을 그대로 뽑아 실행 · S1~S10 · W1~W7 + 실 config 스냅샷).
- `scripts/max_envelope.sh` · `scripts/render_max_report.sh` — **Max 오퍼레이션**(별도 정체성).
- `scripts/broad_search.sh` — **광의의 탐색 오퍼레이션**(Max 동형 · 별도 정체성 · 이중 게이트 `--confirm-risk` ∧ 챗 Y/N). `init`/`cell`/`status`/`map`. **축을 고르지 않는다** — 축 선택·후보 생성·캠페인 안은 에이전트 판단이고(결정론이 축을 고르면 탐색 품질이 떨어진다), 이 스크립트가 소유하는 것은 게이트·안전·상태·산출물이다. **serve 를 기동하지 않는다** — 셀 materialize 는 explorer 소관이며, 미가동은 `serve_failed` 로 정직하게 기록하고 멈춘다(단일노드에 정규 기동 경로가 없다고 해서 여기서 무보호 `compose up` 으로 메우지 않는다 — D3). **셀 출처 precheck**(2026-09-14 · plan_26091407 §4.0): 측정 진입(envfile 검사 옆)에서 캠페인 셀의 `lockset.json` 에 `provenance` ∈ {`explorer-phase2`, `hand-authored`} 표시가 없으면 exit 2 — 손작성은 표시하면 통과하고, 선언↔서빙 실물 불일치는 막지 않고 `cell.status.provenance_mismatch[]` 에 기재된다. 캠페인 문맥은 `--state` 가 `campaigns/<id>/sweeps/` 아래면 그 `<id>`, 아니면 `ACTIVE` 가 정하고(포인터 유실이 게이트를 열지 않는다), 둘 다 캠페인 밖(`_bootstrap`)이면 대상 아님을 셀 기록 `cell_provenance` 에 남긴다. 판정자가 판정하지 못하면(검증기 부재·예외) "표시 없음" 이 아니라 **판정 불가**로 따로 알리고 exit 2 다. 셀 기록 `verdict_narrative` 는 판정기의 `reason_code`(예: `SPEC_ACCEPT_LEN_MISSING`)가 있을 때 꼬리로 인용한다(2026-09-14 · §4.1 — 지도 층에서 결손 NEEDS_RUBRIC 과 다른 NEEDS_RUBRIC 을 가른다). **반복 축**(2026-09-14 · §4.4): `init` 은 `--repeats`(생략 시 상태 파일의 캠페인 → 활성 캠페인 선언 → full 정의값 순으로 `repeat_axis resolve`)를 `declared_budget.repeats`+출처로 적고, `cell` 은 그 값을 sweep_bench 에 넘긴다. **측정 진입(새 run 을 소비하는 경로)은 `declared_budget.repeats` 가 없으면 exit 2** 다(반복 축 신설 전 상태 파일 — 새 스윕으로 init) · status·map·재조립은 막지 않는다. 측정이 성립한 셀의 기록에는 `repetition`(sweep_bench 요약)과 `bench_mode`·`bench_mode_source`·`downgrade_reason`·`downgrade_reason_source`·`downgrade_correlation`(sweep_bench 종료부가 부른 분류기의 **판정 기록을 그대로** — 여기서 다시 판정하지 않는다)을 **나란히** 싣는다. bench_mode 를 단계 ⑤ 가 결정론으로 읽는 자리는 스윕 디렉터리의 `bench_mode.json`(정본 · 정규 경로에서도 생긴다)과 이 셀 기록(사본)이다. 블랙박스 events 발견 규칙은 분류기의 `--events-from-repo` 가 소유한다. **cell 인자·권한**(2026-10-01 · plan_26100113 F3·F4): 루브릭 권한은 `init --authority` 가 상태 파일 `rubric_authority` 에 적은 것이 **유일한 원천**이다 — `cell` 은 `--authority` 를 받지 않고(주면 exit 2) 상태 파일 값을 판정기에 넘긴다(부재·값역 밖 = exit 2 · 기본값 ✗). E·c 는 `cell --reference-tps/--e-search/--target-tps` 로 받아 주어진 것만 넘긴다. 부하 경로는 `--backend` 가 필수이고 측정 진입 전에 친다. 측정기 `sweep_bench` 의 rc 2(인자/전제 거부)는 셀 기록·예산 소비 없이 exit 2 로 전달한다. 격리 음성대조 `scripts/selftest_broad_search_precheck.sh`(A~M · verify_distribution 이 매번 부른다) · `scripts/selftest_broad_search_cell_args.sh`(N1~N6 · 동) · 반복 축 배선 `scripts/selftest_sweep_repeats.sh` B1~B5.
- `scripts/resolve_topology.sh` — **벤치 6종(broad_search·judge_bench·lite_bench·run_bench·sweep_bench·max_envelope)의 `--topology` 미지정 해소기**. 토폴로지 사실은 manifest가 소유하고 브랜치는 통로 필터일 뿐이므로, `topology_parity.sh evaluate`의 4자일치 PASS와 해당 manifest 다리만 사용한다. Agent Card는 unsigned capability metadata라 해소 입력이 아니다. 종료 0=해소(stdout 한 줄 · stderr 출처) · 3=manifest 부재/통로 manifest 부재 · 5=술어 RED·판정자 부재·manifest 불일치다. `--topology` 명시는 해소기를 부르지 않으며, 위험확인 게이트의 선행 순서는 보존한다. `--self-test`가 manifest/parity 음성대조와 벤치 6종 실제 배선을 검증하고 `verify_distribution`이 이를 호출한다.
- `scripts/classify_cell.sh` — 셀 종결 3분류(`measured`/`serve_failed`/`measurement_void`). `void_reason` 은 자기추론이 아니라 **노드 블랙박스 이벤트와의 시각 대조**로 채우고, 대조 실패는 `unknown` 이다(추측 ✗). dry-run 트립은 사인 후보가 아니다 — 아무것도 죽이지 않았다. 허용오차 기본 0(같은 호스트 같은 시계 — **같은 노드**에만 선다). **대조 대상 노드**(2026-09-14 · ⑧ 분석 발견 T1): single = 측정 노드 하나(sweep meta `measured_node` · 셀 종결 모드는 이 노드) · multi = 서빙 참여 노드 전부(manifest `nodes[].role` · `node_role_contract` 위반 0) — **이 노드**는 노드 정체성 해소기 `node_identity.sh --resolve`(self_role → 유일한 `role: main` · 각자 파싱 ✗)가 정하고 `docs/logs/<node>/events` 를, 다른 노드는 `fetch_sub_docs.sh` 회수 미러 `sync_staging/sub_docs/logs/<node>/events`(사고 회수로 둔 `docs/logs/<node>` 포함)만 읽는다. 노드 계획이 서지 않아도 이 노드의 기록은 대조하고 정하지 못한 나머지는 `(미정)`=not_scanned 로 남긴다(계획 불성립이 로컬 사살을 버려 거짓 full 이 되지 않게). 미회수·회수가 창 끝보다 이른 노드는 `not_scanned`, 원격 미스는 노드 간 허용오차가 **선언**(`--cross-node-tolerance-s N --cross-node-tolerance-source TEXT` · 매직넘버 ✗)되지 않으면 `unavailable` — 대조 불가는 강등 트리거가 아니고 bench_mode·인증서 규칙을 바꾸지 않으며 `downgrade_correlation`·판정 기록 `events_scan`(노드별 status)·출처 서술에 **기재**된다(드러나는 자리 표 = `references/lite-and-publication.md` §2). **bench_mode 확정**(2026-09-14 · plan_26091407 §4.4 · bench-mode 모드 `--sweep-index PATH [--events …|--events-from-repo REPO [--manifest PATH]] [--tolerance-s N] [--cross-node-tolerance-s N --cross-node-tolerance-source TEXT] [--write-bench-mode]` · 셀 종결 모드의 `--events-from-repo` 는 `--topology` 필수 — 셀 종결 인자와 섞으면 exit 2 · 호출자는 `sweep_bench.sh` 종료부): raw `runs[]` 에서(`repeat_axis.summarize` 재계산 · 클램프 경계 사실만 index 에서) ① 반복 조건(`repeat_axis.repetition_established` · 판정점 범위)이 판정 불가면 null(runs[] 없는 옛 산출물·집계 실패·요청 자체가 3 미만 · 사유 발명 ✗) ② 스윕이 멈춘 자리(repeat-break·clamp)의 창 안에 **집행된** 사살이 있으면 레벨·run 순번과 무관하게 `lite`·`blackbox_kill` ③ 그 밖에 반복 조건 성립 → `full`(경계 레벨의 반복 중단·첫 run 실패는 클램프) · 불성립(판정점에서 끊김) → `lite`·`run_failed`(트립 단독·시각 불일치·이벤트 미관측 포함) — `void_reason` 과 같은 모양. 대조를 했는지는 구조 필드 `downgrade_correlation` ∈ {`matched`, `miss`, `not_scanned`, `unavailable`, `not_applicable`} 가 든다(문자열 파싱 ✗). `--write-bench-mode` 는 판정 기록을 sweep_index 옆 `bench_mode.json`(index 측정시각에 묶임)에 **원자적으로** 쓴다. 기록 판독 `read_bench_mode_record`(→ `ok`·`absent`·`unreadable`·`stale` — 소비자 render_report·publish_benchmark_record·broad_search 공용), 어휘(`BENCH_MODES`·`DOWNGRADE_REASONS`·`DOWNGRADE_CORRELATIONS`)와 판독 규칙 `bench_mode_kind`(**강등된 lite** = 사유 값 · **선언된 lite-only** = 사유 null ∧ 출처 `declared(…)` · 그 밖 = undetermined), 블랙박스 events 발견 규칙(노드 계획 `events_node_plan` · 판독 `scan_node_events` · 노드별 대조 `correlate_nodes` · 서술 `events_scan_summary`)은 이 파일이 소유하고 단계 ⑤ lite 통로·render_report·sweep_bench 가 읽는다. **`--self-test`**(K1~K3 · C1~C9 · D1~D19 · E1~E6 · K-mirror(DEST 대입값 동등 · 미러 = 서브 docs/ 사본) · N1~N6 · F00 · F1~F8 multi 서브 사살·미회수·낡은 미러·허용오차 선언 실패주입 · F9~F11 self_role 없는 manifest·계약 위반 manifest 의 이 노드 사살·집계 순서 · G1~G10 single 다른 노드 제외·셀 종결 모드·옛 index).
- `scripts/render_sweep_map.sh` — 탐색 지도 렌더러. **순위를 만들지 않는다**(목적함수 ✗ · 파레토 선언 ✗ · 셀은 **실행 순서**로만). 그 금지를 산문이 아니라 `assert_no_ranking` 이 **깊이 무제한 키 검사**로 집행하고, 위반 시 자기 산출물을 스스로 거부한다(exit 3). 미완 지도도 발행한다(`sweep_status: incomplete` · `remaining[]`). 셀마다 **반복 축**(요청·출처·레벨별 완주·재현 밴드·반복 중단)과 `bench_mode`·강등 사유·출처를 나란히 싣는다 — 밴드는 기재이지 평가가 아니며 셀을 밴드로 줄 세우지 않는다. 헤더에 반복 수 출처·레벨 run 시도 합·선언과 다른 반복으로 잰 셀·반복 기록 없는 측정 셀(반복 수 미선언 상태면 경고)이 실린다. **`--self-test`**(R1~R18 · 음성대조 4건).
- `scripts/assemble_sweep_meta.sh` — `sweep_bench.sh`의 실제 index·meta 생성 Rust 진입점이다. 기존 naming/repeat/lite 소유자 함수를 재사용하며 재조립은 측정 시각·출처를 승계한다. 실행파일 부재/실행 불가는 exit2이며 `build_rust.sh`로 노드에서 빌드한다. `selftest_sweep_meta.sh`는 이 실제 생성부와 선언 지문·재조립·spec 축 호출을 검사한다.
- `scripts/build_rust.sh` — Terraform 관리 Rust 환경으로 `rust/Cargo.lock`의 의존성을 고정해 현재 노드용 release를 빌드하고 native 자체검사를 수행한다. 새 PC/main/a2a-agent sub의 설치 절차는 Terraform `references/install/rust_runtime.md`를 따른다. 일반 판정 호출은 설치/컴파일하지 않는다.
- `scripts/sweep_stop.sh` — **Rust native 진입점**(`rust/`). 실행파일 부재는 exit2와 빌드 안내이며 Python 대체가 없다. 원본 `sweep_stop.py` 는 삭제됐다(plan_26111615 · 이행 대조는 동결 골든이 대신한다). 아래 판정 계약은 native가 수행한다.  **광의의 탐색(Broad Search) 정지 조건 평가기**(`stop ⟸ 남은 셀 0 ∨ 셀 수 예산 ∨ 벽시계 예산 ∨ 연속 실패 한도`). 세 한도는 전부 상태 파일의 `declared_budget` 에서만 오고 **기본값이 없다** — 미선언은 exit 2 다(깊이 HITL 이 숫자를 낳는다). 셀 종결 3분류(`measured`/`serve_failed`/`measurement_void`) 중 뒤 둘만 연속 실패로 세며, `measured` 는 verdict 가 REFUTE 여도 실패가 아니다(잴 수 있었다). **반복 수도 예산 선언에 실린다**(2026-09-14): 셀 비용 = 레벨 × 반복이라 `broad_search.sh init` 이 캠페인 선언(`budgets.repeats` · 미선언이면 full 정의값)에서 파생해 `declared_budget.repeats` 와 출처(`repeats_source`)를 적고 `cell` 이 그 값을 `sweep_bench --repeats` 로 넘긴다(스윕 도중 선언이 바뀌어도 셀끼리 반복 수가 갈라지지 않는다). 여기서는 그 값·출처와 소비를 **기재**한다 — 셀이 요청한 반복이 선언과 다르면 `repeats_mismatch[]`, 레벨 run 시도 합(측정 레벨 runs[] + 클램프 레벨 첫 run)은 `runs_attempted`. **정지 술어는 바꾸지 않는다**(비용 초과는 벽시계·셀 수 한도가 멈추고, 반복을 정지 조건에 넣을 런당 시간은 선언에 없다). 기본값은 없다: 있는데 무효(비정수·<3)면 exit 2, **없으면**(반복 축 신설 전 상태 파일) 3 으로 메우지 않고 `None`·출처 `absent(…)`·`repeats_mismatch: null` 로 적고 판정은 계속한다 — status·map·재조립 같은 읽기 경로를 막지 않기 위해서다(새 run 을 소비하는 `broad_search cell` 측정 진입이 그 부재를 exit 2 로 막는다). 시각은 `--now-utc` 주입만. **`--self-test`**(S1~S20 · 음성 사례 9건). 종료 `0=계속 · 3=정지 · 2=판정 불가`.
- `.claude/skills/wiki-desk/src/doc_naming.ts`(Rust 런처 `.claude/policies/runtime/doc_naming.sh`) — 발행 명명 SSOT.

**조건부 references(필요할 때만 연다)**
- `references/rubric-and-lenses.md` — 3중 방어막·밸런스 축·`vllm bench serve` 측정 사양·Devil's Advocate 렌즈·config 입력.
- `references/lite-and-publication.md` — lite 모드(기본 ON·inform-only) + full 종결 report/인증서 발행.
- `references/max-envelope.md` — Max 오퍼레이션(컨텍스트 안전측 스텝업·이중 게이트·산출물).

**기타**: `fixtures/`(verdict 단위검증 + full/Max 발행 결정론 체인 라이브-불요 검증) · `config.example.yaml`(입력 스키마).

데이터셋 전처리·행 선택·출처 사이드카는 설치된 `scripts/dataset_prep.sh`의 Rust CLI가 소유한다. `run_bench.sh`의 mapper/data 인자는 `scripts/bench_shell.sh`가 같은 Rust 소유자를 직접 호출한다. 셀·측정 기록, JSON 값 읽기, 출력 경로의 검사·선점도 이 실행파일을 사용하며 해당 계산에는 Python이 필요하지 않다. 새 노드는 Terraform Rust 설치·검사 뒤 `scripts/build_rust.sh --offline`으로 노드에서 빌드한다.
