# Rubric Base · 측정 사양 · Devil's Advocate 렌즈 (조건부 reference)

> spine step 2(루프라인)·step 4(측정)·step 5(적대 판정)의 **세부**. 게이트 결정은 언제나
> `scripts/verdict_rule.sh`(결정론)가 하고, 이 문서는 그 게이트에 **무엇을 증거로 넣는가**를 정의한다.

## 1. 3중 방어막 — 루브릭 *세우기*

매번 **(a) → (b) → (c)** 순. `verdict_rule.sh` 의 primary 우선순위는 **루브릭 authority 가 고른다**
(SKILL.md §2 — 하드코딩된 단일 순서가 아니다):

| authority | 사다리 | 트리거 |
|---|---|---|
| `weak`(기본) | **E > c > expected** | 사용자 목표 미명시 |
| `explicit` | **c > E > expected** | 사용자 HITL *"목표 X tok/s"* (`--target-tps X` 필수) |
| `explore` | **E > expected** (`c` 칸 **부재**) | 사용자 HITL *"목표 0/NULL/광범위 탐색"* (`--target-tps` **금지**) |

세 칸 모두 **같은 유효성 술어**(`rubric_candidate()` — 유한 양수)를 통과해야 낙찰된다. `0`·음수·`NaN`·
`Inf` 는 사다리에 오르지 못하며(CLI 입력이면 exit 2), 그래서 `floor > 0` ∧ `ratio ≠ null` 이 **항상**
성립한다 — *문턱도 지표도 사라진 PASS*(공허 PASS)는 구조적으로 만들 수 없다(`plan_26082219` D1).

- **(a) 결정론 루프라인 = 척추(매번 먼저)**: `roofline.sh` → `R_fp`(forward-pass/sec 상한, 100% MBU 낙관 천장)·
  `R_token = accept_len × R_fp`(speculative)·`expected_achievable = realistic_fraction × R_token
  = realistic_fraction × accept_len × R_fp`. **의심 임계**(SLA 아님).
  ⚠ **accept_len 은 합격선에도 곱해진다** — E·c 가 없으면 expected 가 primary 이므로, accept_len 을
  조용히 1.0 으로 두면 물리 상한과 문턱이 **함께** 내려간다(2026-09-14 · plan_26091407 F6: roofline.json
  49건 중 47건이 1.0 이었고 그중 spec 이 켜진 스윕 약 11건은 실측값이 있었다).
- **(b) 외부 레퍼런스 E = 목표치**: 검증기(Devil's Advocate)가 **외부검색 수행** — 동일 HW 에서 남들이 내는 실제 달성치
  (HF 카드·포럼·vLLM PR — **1차 진입점 = `.claude/skills/wiki-desk/reference/references.md` §3·§4 warm-start → 미스 시 신규 검색 →
  히트 baseline 재입고**). 혼자 루프라인을 안 믿고 E 로 정밀화. **E 가 진짜 판별자**(측정>공식). **메인은 E 검색을
  시도·기록한 후에만 판정 진입** — `verdict_rule.sh --e-search {hit,empty,no}` 로 상태를 결정론 게이트에 전달
  (빈손이면 `empty` 로 *기록된* roofline-only 강등 = 음성정직 / 미시도 `no` 는 출력에 경고 표기 — silent 강등 차단;
  egress-restricted 서브 = `no`+증상 상향이 설계, egress-online+위임 서브는 검색 시도).
- **(c) 사용자 = 최종 백스톱**: (a)·(b) 둘 다 루브릭을 못 세울 때만. `verdict_rule` 이 `NEEDS_RUBRIC`(axis=establish) 반환 → 사람에게 레퍼런스 요청.

**spec-aware(중요)**: no-MTP 서브는 `R_fp` 와, MTP 서브는 `R_token` 와 비교(like-with-like). speculative 면 token/s 가
단일패스 천장 `R_fp` 를 *초과* 가능 → 섞으면 M-vs-R 무의미(dogfood BLOCK 교훈).

**spec 축은 선언과 실측을 대조해 정한다**(2026-09-14 · plan_26091407 §4.1):

- **정본 = 실측, 승계는 자동**: `judge_bench.sh` 는 `--accept-len` 이 없으면 판정 레벨 `measured.json` 의
  accept_len 을 루프라인에 넘긴다(`accept_len_source=measured`). 사람이 넘기면 `declared` 로 드러난다.
- **선언 지문**: `sweep_bench.sh` 가 서빙 yaml(·러너 sh)의 `speculative-config` 로 `meta.spec_declared` 를
  남기고, `judge_bench` 가 그것을 `verdict_rule.sh --spec-declared` 로 승계한다.
- **분기**: 선언 off → `R_fp`(1.0 이 정상 · `declared-absent`) · 선언 on ∧ 실측/명시 → `R_token` ·
  선언 on ∧ 결손/무효 → `NEEDS_RUBRIC` + `SPEC_ACCEPT_LEN_MISSING`(axis=establish · **자동 대체 ✗**) ·
  지문 없는 과거 sweep(`unknown`) → 종전 `measured.spec_on` 규율 보존(출처만 표시).
- **선언↔실측 불일치는 기재한다(게이트 ✗)**: 선언 off ∧ 실측 spec_on → `R_token`(측정 > 선언) +
  `spec_axis.mismatch` · 선언 off ∧ 실측 spec_off 인데 accept_len > 1(대개 사람 명시)이 곱해졌다 → 상한 `R_fp`
  + `spec_axis.mismatch`("1.0 이 정상" 이라고 서술하지 않는다 — 그 값은 이미 합격선에 곱해졌다).
  사람 `--accept-len` 이 유효 실측을 덮으면 `declared` 이되 `accept_len_evidence` 에 `shadowed measured=<v>` 가 남는다.
- ⚠ **같은 토큰, 다른 층**: `parse_guidellm` 의 `measured.json.spec_axis_source=declared-absent` 는 "lite 승계원이
  없다고 명시했다" 는 뜻이다(lite 절삭이면 spec 이 켜진 서빙에도 찍힌다). roofline 의 `accept_len_source=declared-absent`
  (spec 미선언 — 1.0 이 정상)로 옮기지 않으며, 어느 쪽인지는 sweep meta 의 spec 선언 지문만 정한다.

## 2. 노드간 VRAM 밸런스 축 (멀티노드 — γ, `plan_26070809_47_07`)

decode-tps 축과 **직교**한 별도 루브릭 축. recipe-explorer 가 산정만 하고, **이 스킬이 밸런스를 게이트**한다.

- **산정식**: `balance_dev = (max_node_used_gib − min_node_used_gib) / max_node_used_gib`.
- **판정**(`weak`·`explicit`): `balance_dev > tol`(tol 미지정 시 `verdict.rs` `BALANCE_TOL`) → **REFUTE**(`failure_axis="balance"`) → recipe-explorer **loop-back**(재탐색, cap 한정).
  `≤ tol` → 밸런스 축 PASS.
- **`explore` 에서는 게이트가 아니라 서술이다**(2026-08-22 · 이 문서 §6.1 U1 후속): 값은 그대로 기록하되
  `verdict` 를 뒤집지 않는다. 편차 초과는 `refuted_claims` 가 아니라 `diagnosis_hint` 에 **벽 지도 데이터**로
  적힌다. 어느 쪽인지는 출력의 `balance.gates_verdict`(`true`=게이트 / `false`=서술)가 밝힌다.
  이유: 뒤집으면 explore 가 해제한 loop-until-done(성능 게이트)이 이 축으로 되살아난다(서술 계약 우회). 발행 자격은
  2026-10-11 통일(`plan_26101104`) 이후 판정과 무관하다(서빙 성립 ∧ 유효 측정).
- **입력**: `multinode_serve_smoke.sh` 양노드 measured VRAM → `verdict_rule.sh --node-vram-gib <n1,n2,...> [--balance-tol <tol>]`(미지정 시 `verdict.rs` `BALANCE_TOL`).
  결정론 유지(LLM 다수결 ✗).
- **기본 비활성**: `--node-vram-gib` 미지정 시 balance 축은 판정에 관여하지 않음(기존 decode-tps 전용 판정 완전 보존).

## 3. 측정 — `vllm bench serve`

`run_bench.sh <config> [--topology] [--concurrency N] [--input-len N] [--output-len N] [--num-prompts N] [--warmups N]`:

- 돌고 있는 serve 의 컨테이너(`MASTER_CONTAINER_NAME`/`CONTAINER_NAME`)에서 `vllm bench serve`
  (client-side 토크나이저=마운트 모델 경로, 네트워크 불요) 실행 → `--save-result` JSON 회수 + `docker logs` 교차캡처.
- **정본 디코드 지표 = `1000 / median_tpot_ms`**(단일스트림 warm; output_throughput 은 콜드 TTFT 에 끌려 과소 —
  `--num-warmups` 로 폐기). `accept_len` 은 bench JSON 의 `spec_decode_acceptance_length` 직독.
- 교차검증: `parse_bench.sh` 가 engine-log `generation throughput` 최대값과 client decode_tps 비교(괴리 = 콜드/warmup 의심).
- **버전-exact 확증**: `vllm bench serve` 존재·플래그를 이미지에서 확인 후 사용(가정 금지).
- 콜드 JIT(예 flashinfer SM120 첫 요청) → warmup 폐기로 흡수.

## 4. Devil's Advocate — 다중 렌즈 (LLM)

표적 주장 = *"이 서빙은 production/agent-ready 다(충분히 빠르고 일관적)."* 렌즈는 **서로 다른 실패모드**(같은 회의론 N개 ✗):

- **루프라인 렌즈**: M ≪ R 인가?(no-MTP↔R_fp · MTP↔R_token) comm-bound 인가(RDMA)?
- **레퍼런스 렌즈(외부검색 b)**: 동일 HW 서 남들 E 는? 포럼·PR·HF카드 대조 → E 산출(이중게이트 조건부 서브 자율).
- **일관성 렌즈**: 콜드 vs warm 격차? batch 키우면 무너지나?
- **회귀 렌즈(carry-forward 금지)**: 이 전략이 *이전 모델*의 검증된 성능을 깨나?
- 렌즈들의 *증거*를 합의 통합 → **결정론 `verdict_rule.sh` 에 투입**(게이트 결정은 규칙 — LLM 다수결 아님).
- **수렴 보장(역-자기편향)**: PASS 조건은 규칙이 명시(M ≥ primary×(1−tol)) → Devil's Advocate 가 근거 없이 영원히 기각 불가.
  cap+escalation 이 종료를 강제한다.
- 오케스트레이션: 렌즈 fan-out = 병렬 에이전트(동시 공격 → verdict_rule 투입).

`verdict_rule.sh` 출력 = `{verdict: PASS|REFUTE|NEEDS_RUBRIC|INVALID, failure_axis, **reason_code**, structural_or_strategy(힌트),
rubric{primary,source,floor,ratio_M_over_primary,R_fp,R_token,expected,reference_E,target_c,
**authority**,**loop_until_done**,**candidates[]**,**spec_axis**}, refuted_claims[], diagnosis_hint[]}`.
`reason_code` 는 기계 분기용 사유 코드다(현재 `SPEC_ACCEPT_LEN_MISSING` 만 싣고, 그 밖은 `null`).
`spec_axis` 는 선언·accept_len·출처·선택된 상한·결손·불일치를 그대로 싣는다.
`candidates[]` 는 사다리 세 칸의 3-state(`valid`/`invalid`/`unset`/`absent-by-authority`)를 그대로
표면화한다 — 하류(리포트·인증서·사람)가 *어느 칸이 왜 낙찰됐는지*를 추론이 아니라 **조회**로 안다.

## 5. 입력 (`config.yaml`)

사람이 작성한 `config.yaml`(영속·비추적). 없으면 `config.example.yaml` 참고. 핵심 키:

- `serving.config_name`(검증 대상 트리플렛 키) · `topology`(미지정 시 manifest 파생 — `scripts/resolve_topology.sh` · 브랜치 이름 추론 ✗).
- `reference_tps`(E, 선택 — 미지정 시 검증기 외부검색) · `target_tps`(c, 선택) · `tolerance`(기본값 = `rust/src/verdict.rs` `TOLERANCE` — 값은 그 한 자리에만 적는다).
  ⚠ `reference_tps`·`target_tps` 에 **`0`/`NULL`(빈 값) 을 '게이트 미설정'의 뜻으로 쓰지 않는다** —
  상수 0 은 루브릭이 될 수 없어 `verdict_rule.sh` 가 **exit 2 로 거부**한다(공허 PASS 차단). *키를
  아예 두지 않는 것*이 미설정이고, **광범위 탐색은 `--authority explore`**(CLI 트리거)다. `authority`
  는 config 키가 아니다 — 트리거는 사용자 HITL 이며, 파일에 적히면 "사용자가 당겼다"는 증거가 약해진다.
  `tolerance` 는 `0 ≤ tol < 1`(tol=1 이면 floor=0 이라 같은 결함의 두 번째 입구가 된다).
- `realistic_fraction`(MBU 보정 · 기본값 = `rust/src/roofline.rs` `REALISTIC_FRACTION` — batch=1 MoE). 재탐색 루프의 횟수 상한 키는 없다 — 정지는 bench 정체 판정(`bench_signals.sh stall` · `bench_stall`)이다(2026-12-09 · plan_26120919).
- bench: `concurrency`(단일스트림=1) · `input_len` · `output_len` · `num_prompts` · `warmups`(콜드 JIT 폐기) ·
  `spec_supported`(모델이 MTP 지원) · `bench.lite_burst_n`(lite warm burst 크기).

## 6. 루브릭 authority 모델 상세 (SKILL.md §2 에서 옮김 · 2026-08-15 신설 · `plan_26081514` Q4/Step 5)

> **왜 필요했나**(실증): 이 스킬은 **약한 권한**만 갖고 있었다 — E(외부 레퍼런스)가 무조건
> 정본이라, 사용자가 HITL 로 목표를 명시해도 E 가 이겼다. R0~R3 사다리에서 **E=41 t/s 가 REFUTE**
> 를 내는데 **사용자 목표 30 t/s 는 PASS** 인 상태가 되어, 진행하려면 매번 사람 서명(성능 면제 · 2026-10-11 폐기)이
> 필요했다. 루브릭 정의는 **이 스킬이 소유**하므로 권한 전환도 여기서 정의한다.

- ★ **판정(PASS/REFUTE)은 성능 게이트이지 발행 게이트가 아니다**(2026-10-11 사용자 결정 · `plan_26101104` Step 1 · 계약 v8 §3.2).
  어느 권한이든 hint 발행(승격) 자격은 **서빙 성립 ∧ lite·full 유효 측정**이고, 판정은 태그 배너·카탈로그 판정 열로 **표시만**
  된다. PASS/REFUTE 가 모는 것은 이 스킬의 **loop-until-done**(재탐색)뿐이다. 인증서는 여전히 **explicit ∧ PASS** 때만 발행된다.
  사람 서명 성능 면제 필드는 **폐기**됐다(writer 가 없어 실제로 열린 적이 없다 · M1 실례).
- ★ **기준 부재 = `OBSERVATION-ONLY`** — c 도 E 도 없고 expected 도 산출 불가해 `verdict_rule.sh` 가 `NEEDS_RUBRIC`(사다리 공백)을
  내는 셀(마이너·파인튜닝·Unknown 아키텍처)은 발행 기록에서 `--verdict OBSERVATION-ONLY --verdict-json-src <verdict.json>` 으로
  **관측 발행**한다(판정 주장 ✗ · 인증서 ✗ · 루프 없음). 같은 `NEEDS_RUBRIC` 이라도 물리 초과(문턱은 있다)·spec accept_len 결손은
  관측 전용이 아니다 — 발행기가 거부한다(루브릭·측정을 고친다).

### 6.1 `explore` 계약 — 게이트 미설정 상태 (`plan_26082219` D2·U1)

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
  해제의 귀결로 bench 정체 판정(`bench_stall` · SKILL.md §3)도 explore 에는 적용하지 않는다 — 멈출 재탐색 강제가 없다
  (`bench_signals.sh stall` 은 explore 입력에 `verdict: not_applicable` 을 낸다).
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
