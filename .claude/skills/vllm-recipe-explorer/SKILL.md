---
name: vllm-recipe-explorer
description: >-
  모델획득 격리 환경(외부접속 전반 차단 아님)에서 고정된 한 모델의 config.json을 결정론적으로 파싱하고, (quantization × max-model-len ×
  gpu-memory-utilization) 3축 레시피 후보를 결정론 VRAM 추정 → 예산×안전마진 하드게이트 →
  headroom→context 랭킹으로 제시하고, 사람이 고른 레시피를 DGX Spark 서빙용 3종 세트(.yaml+.sh+.env)로
  생성한다(Phase 1, 추정). Phase 2는 멀티턴 인터뷰로 lock/soft/free 변수를 정하고 실서빙 trial-loop로
  절대 KV 클램프(--kv-cache-memory-bytes)를 수렴시켜 검증된 레시피를 낸다. "레시피 추천",
  "서빙 레시피", "VRAM 예산에 맞춰", "이 모델 어떤 설정으로 띄울까", "RTX4090 예산 레시피",
  "gpu memory 예산", "recipe", "실제로 띄워서 검증", "KV 캐시 튜닝", "batch/동시요청", "tool/reasoning 파서",
  "attention backend" 같은 지시에 발동. tp는 manifest(len(nodes)×gpus_per_node) 자동결정(git 브랜치 ✗). 테라포밍-완수 Flag 없으면 info-only.
---

# vllm-recipe-explorer

> **§0.0 진입 전제 — 테라포밍-완수 Flag 게이트 (헌법 §테라포밍-완수 Flag 게이트 따름정리 · plan_26063018)**: 작업(estimate/generate/simulate = 서빙전략 deliverable) 전 `manifest_contract.evaluate_contract()`를 통해 manifest 존재·`terraforming.complete/branch_verified`·HW 사실·model source를 검사하며, `self_role: sub`이면 `terraforming.issued_by: sub`(서브 자기조립)와 `terraforming.confirmed_by: main` + `confirmed_at`(메인 감독 확인)까지 fail-closed로 요구한다. 미발급이면 **info-only**: 개념·절차 설명만 가능하고 환경특정 deliverable은 생성하지 않는다. SSH가 endpoint를 인증하고 unsigned Agent Card는 capability/discovery metadata이며, 위임 키·환경변수·Card signature 면제는 없다. TP는 manifest에서만 파생한다(git 브랜치 폴백 ✗).

고정된 **한 모델**을 여러 서빙 레시피로 비교해 **타깃 GPU 예산**에 맞는 설정을 찾는다. 두 페이즈로 동작한다.

- **Phase 1 (추정·추천)**: `config.json` 결정론 파싱 → LLM 후보 생성(탐색) → 결정론 VRAM 추정·하드게이트·랭킹 → 리포트 → HITL 선택 → 3종 세트 생성 + 되먹임 로그. *실서빙 없음(추정만).*
- **Phase 2 (실서빙 검증)**: 멀티턴 인터뷰로 lock/soft/free lock-set 확정 → **실서빙 trial-loop**로 **절대 KV 클램프**를 실측 수렴 → 수렴 시 동일 3종 세트 + simlog 증거. *실제 컨테이너를 띄워 `/health` + 기능 스모크로 검증한다.*

> 설계 원칙(하네스 엔지니어링): **결정/게이트/랭킹/분류는 결정론 스크립트**(`scripts/`)가 책임진다.
> LLM은 후보 '생성'(탐색)과 인터뷰만 한다. OOM-critical 경로(VRAM 추정·게이트·OOM 분류)를 확률론으로
> 단정하지 않는다. whichllm 패키지를 import 하지 않는다 — 값/공식은 소스에서 **복사(벤더링)**하고 출처 주석을 단다.

## Contract

- **Goal** — 한 모델 × 이 하드웨어에서 **실서빙되는** 레시피(3종 세트 .yaml+.sh+.env)를 만들고, KV 를 측정 기반 절대 클램프로 고정해 이식 가능하게 한다.
- **When to invoke** — "이 모델 어떤 설정으로 띄울까" · VRAM 예산 맞춤 · KV/batch/파서/backend 튜닝 · 실서빙 검증 요청. Flag 미발급이면 info-only 로만.
- **Inputs** — `config.yaml`(모델 경로·예산·`safety_margin`=gate_margin·`target_gpu.target_gmu`=deploy_gmu·`declared_axes`·serving 이름) · 모델 `config.json`+safetensors(NAS) · `output/<topology>/manifest.yaml`(TP·NAS·host_safety·host 흐름 gpu_model) · Phase 2 는 `lockset.json`.
- **Outputs** — `output/<t>/configs/<name>.{yaml,sh}` + `envs/.env.<name>` · `feedback/.last_ranking.json` · Phase 2 는 `docs/simlog/<run_id>/` 원시증거 + 수렴 레시피 · 라이브 serve.
- **Mandatory procedural spine** — 아래 §Mandatory procedural spine 의 9단계(순서 고정).
- **State transitions** — serve `/health` 200 + 기능 스모크 통과로 `runtime-ready` 를 만든다. `evidence-complete`/`promotion-ready` 는 `.claude/policies/runtime/completion_gate.sh` 소유(이 문서가 자체 판정 ✗).
- **HITL/safety boundaries** — 모델 자동 다운로드 ✗ · 전부-FAIL 인피저블 단정 전 측정·외부검증 2단계 의무 · 정지 신호(axes_exhausted·fingerprint_recurrence·vram_infeasible·host_kill_recurrence·unknown_unresolved·harness_deficit)는 재개 가능 체크포인트와 함께 Model-C · per-trial teardown 필수.
- **Failure → reference routing** — 아래 §Failure → reference routing 표(증상 → 정확 경로).
- **Deterministic commands** — `recipe.sh {estimate,generate,simulate}` · `scripts/parse_model_config.sh` · `crosscheck_model_card.sh` · `estimate_vram.sh` · `rank_recipes.sh` · `gen_recipe_set.sh` · `run_trial.sh` · `sim_classify.sh` · `parse_vllm_log.sh` · `functional_smoke.sh` · `preload_ram_gate.sh` · `simlog(Rust `recipe_runtime::simlog`)`.
- **Dormant optional diagnostic** — `.claude/skills/vllm-recipe-explorer/scripts/engine_liveness_watchdog.sh`는 명시적으로 사람이 호출할 때만 쓰는 휴면 진단도구다. 현재 `recipe.sh simulate`·`run_trial.sh`·serve smoke에 자동 배선되지 않았으며, 배선된 안전장치나 completion 근거로 간주하지 않는다.
- **Handoff contract** — 입력 ← `terraforming_node`(Flag·TP·NAS) · 빌드 필요/버전 불가 → `upstream-version-watch`(§4.7 native dep · §3.6 escalation) · 서빙 성공 → `adversarial-benchmark` lite(자동) / full(HITL).
- **Owns (state)** — `serving-triplet`(트리플렛 3 = `<model>.{yaml,sh}` + `.env.<model>`) · **`runtime-patch`**(`<model>_patch.py`) · `kv-clamp` · `lockset.json` · `serve-lifecycle`
- **3+1+1 소유 경계**(`plan_26081514` Q3/Step 4 · owner 표 정본 = `.claude/rules/workflow.md` §3+1+1): **serve 시점에 성립하는 것**이 이 스킬 소유다 — 트리플렛 3(단독 소유; 이전 표기 `recipe/upstream` 모호성 해소) + 런타임 패치(`policy:RUNTIME_PATCH_NO_CARRY_FORWARD` 는 적용 *정책*이지 owner 가 아니다). **빌드 시점에 성립하는 것**(`build_patches_src/` pre · `build_patches/` post · 포크 핀·변종 `IMAGE_TAG`)은 `upstream-version-watch` 소유이며 이 스킬이 저작하지 않는다. **발견 ≠ 소유** — 빌드평면 필요를 발견하면 §5.5 로 **핸드오프**만 한다.

## Mandatory procedural spine

필수 순서다 — 파싱→교차검증→게이트→(측정)→emit 의 순서가 OOM·오판을 막는 장치다(건너뛰지 않는다).

1. **Flag 확인**(§0.0) — 미발급이면 info-only redirect 로 종료.
2. **parse**(결정론) — `parse_model_config.sh`. 모델 부재면 **다운로드 금지·비0 종료·중단·보고**.
3. **모델카드 교차검증** — `crosscheck_model_card.sh`. MISMATCH=게이트(비0), special-dep 경보는 분류 후 핸드오프(`references/parse-and-crosscheck.md` §3).
4. **후보 생성**(LLM 탐색 — 이 단계만 확률론) 또는 `--auto` 결정론 그리드.
5. **rank + 하드게이트**(결정론) → 리포트 → **HITL 로 `recipe_id` 선택**. 전부 FAIL 이면 인피저블 단정 전 2단계 의무.
6. **generate**(Phase 1 종료 가능 지점) — 3종 세트 emit. `max-num-seqs`·`kv-cache-memory-bytes` 는 여기서 emit 하지 않는다(측정 산물).
7. **Phase 2 인터뷰 → lock-set**(`references/phase2-interview.md`) — 타깃 GPU 0순위, soft 변수 `*_candidates` 채움.
8. **trial-loop**(`recipe.sh simulate`) — 로드-전 RAM 게이트 → run_trial → `sim_classify` → 조정 → 반복(횟수 상한 없음 · 진행측도와 내용 정지 신호로 끝난다 · 지문 필드 선언 `explorer_search::EXPLORER_KNOBS`). 최소 2-트라이얼의 **2-위상**(언클램프 실측 → batch 산출 → 클램프+batch 고정 재검증)으로 **절대 KV 클램프와 max-num-seqs 수렴**(`references/kv-clamp.md` §1·§3):
   - **gmu 두 역할**(2026-09-14 · plan_26091407 §4.3): `deploy_gmu` = `target_gpu.target_gmu`(배포 yaml `gpu-memory-utilization` · 클램프 천장 승수 · 미선언 exit 5) ≠ `gate_margin` = `safety_margin`(트라이얼 검증 게이트 승수). host 흐름은 manifest 에서 target_gpu 를 채워 같은 경로를 탄다(deploy_gmu 는 safety_margin 명시값 승계 · `gmu_source=hand` 로 표시).
   - **max-num-seqs**(§4.2): `max_num_seqs = min(concurrency_requirement, KV_fit@typical_request_tokens)` · `KV_fit@L = floor(kv_fit_tokens ÷ L)` — kv_fit_tokens 는 엔진 보고 `kv_cache_tokens` 에서 온다(배포 클램프 트라이얼은 그대로, 언클램프·잠정 클램프 트라이얼은 배포 천장으로 환산 `max_safe ÷ (per_token × 블록정렬 버퍼)`). 입력은 셀 `declared_axes`, 엔진 `max_concurrency`(최악 길이)는 보수 하한으로 기재만. 요구 > KV-fit 이면 낮추고 사유를 적는다. **요구가 없으면 batch 를 만들지 않는다**(max-num-seqs 미emit · 1건 클램프 · KV-fit 은 참고값). 손레버 batch 는 덮어쓰지 않고 표시한다. 무릎·열벽은 explorer 밖(벤치 스윕·블랙박스)이 재서 `escalation_candidates`/hint input 으로 넘긴다. 산식 경로는 보통 3칸이다(첫 OOM·위상 2 하향이 겹치면 더 · 칸 수 상한 ✗).
   - **host 흐름 예산**: 선언 `vram_budget_gb` 가 노드 per_card 와 5% 넘게 다르면 exit 5(carve-out 은 `target_gpu` 블록으로 선언).
   - **수렴 각인**: `--lockset-out`(미지정이면 캠페인 셀 lockset `--candidate` 제자리)에 `provenance=explorer-phase2`·`batch_source`·`gmu_source`·`kv_source`·`trial_provenance` 를 기계가 적는다(어휘 소유 = `campaign_template_validator.sh`). 자체검사 `scripts/selftest_gmu_roles_batch.sh`(Rust · 함수·CLI·가짜 엔진 3층 · verify_distribution 이 매번 부른다).
9. **마무리**(`references/serving-closeout.md`) — lite 벤치 핸드오프 → opt-out 경고 → 유지/down 분기 → 용처 매뉴얼 → (S4 종결 후) hint 제안.

## Failure → reference routing

| 실패 신호 | 라우팅 대상 (정확 경로) |
|---|---|
| trial 실패의 class 판정(vram_oom / functional / vram_infeasible / unknown) | `.claude/skills/vllm-recipe-explorer/scripts/sim_classify.sh` |
| KV 가 안 맞음 · 클램프 산정 · 타겟-GPU 이식 예산 · MoE backend 즉사 | `.claude/skills/vllm-recipe-explorer/references/kv-clamp.md` |
| lock/soft 변수·파서명·backend 폴백 순서를 다시 정해야 함 | `.claude/skills/vllm-recipe-explorer/references/phase2-interview.md` |
| `functional`·`unknown` 복구 절차 · 수렴 후 마무리 시퀀스 | `.claude/skills/vllm-recipe-explorer/references/serving-closeout.md` |
| 파싱·교차검증·랭킹 입력이 의심스러움(coarse quant·du 오염·text_config) | `.claude/skills/vllm-recipe-explorer/references/parse-and-crosscheck.md` |
| 기동 전 호스트 RAM 여유 부족 | `.claude/skills/vllm-recipe-explorer/scripts/preload_ram_gate.sh` |
| 모델이 요구하는 native lib(DeepGEMM 류) — 빌드평면 소유 | `.claude/skills/upstream-version-watch/references/source-build.md` |

## 3. 안전 (절대 규칙)

- **모델 자체 다운로드 금지.** NAS 경로에 없으면 비0 종료 + 명확한 중단·보고. 런타임 다운로드 없음.
- **ephemeral 다운로드 승인 요청 시 이** 사전추정 결과(대략 GiB)를 사용자에게 함께 제시할 것.
- 결정론 스크립트는 Rust 런처(`scripts/*.sh` → `rust/runtime` 의 노드 빌드 ELF)로 돈다 — 호스트 `python3`·PyYAML 을 쓰지 않는다. **whichllm 패키지를 쓰지 말 것**(값은 Rust 소스에 벤더링 — `rust/runtime/src/quant_table.rs`).
- stdlib + yaml만 사용. **(b) 소비자 파서(quant_table/estimate_vram)는 로컬 config 파싱만 하는 순수 stdlib — 모델획득 평면 격리이지 환경 offline 이 아니다**(대조적으로 upstream 의 resolver 는 GitHub API·레지스트리를 라이브 조회 = 환경 online 전제). **단 이는 *스크립트* 제약이지 *에이전트 전략수립* 제약이 아니다** — 서빙전략의 외부 교차검증(HF 모델카드·vLLM GitHub)은 허용·의무(헌법 §모델 획득 모드 따름정리 · escalation = `plan_26063009_19_14` B부). **모델획득 격리 한정**이지 외부접속 전반 차단 ✗.
- 결정/게이트/랭킹/분류는 결정론 스크립트가 책임진다(LLM은 후보 탐색·인터뷰만).
- **Phase 2 teardown(필수)**: 트라이얼은 끝날 때마다 `docker rm -f` 로 컨테이너를 제거한다(통합메모리 잔류 OOM 방지 — `run_trial` 의 `finally` 가 보장).
- 빌딩블럭(`.claude/`)은 추적 대상 — 외부/공식 스킬·플러그인은 propose→review→install.

## 5.5 escalation — "현 vLLM 불가" 발견 → upstream 핸드오프 (버전-bump 축 · 발견≠소유)

> `upstream-version-watch` §4.7(빌드-바깥 **native dep** 추가 = *같은* vLLM 버전에 lib 보강)와 **다른 축**: 여기는 **vLLM 버전 자체가 모델을 못 받는** 경우(공식 미지원·포크 필요·transformers-only). 헌법 §escalation 역루프 따름정리 · 절차-홈 `workflow.md` §escalation 역루프.

- **드문 예외 경로**: 대다수 신규 모델은 현 컨테이너로 그냥 뜬다 → **매 서빙요청마다 외부리서치 ✗**. 구동불가 증상이 "못 띄움"을 가리킬 때만 발동.
- **발견 술어(둘 다 요구 — 오발 방지)**: ① **구동불가 증상**(config arch/quant 미지원, serve init 즉사, transformers-only 폴백 신호) ∧ ② **외부 교차검증 확증**(HF 모델카드의 포크 지목 + vLLM GitHub issue/release/PR). **단일 신호로 escalate ✗**.
- **★ ① 의 판정은 산문이 아니라 `scripts/escalation_predicate.sh` 가 한다**(2026-09-11 · plan_26091108 R7). 종전에는 ① 의 정의가 문장뿐이고 **그것을 판정하는 실행자가 0** 이었다. 집행하는 한 문장: **호스트 평면 사인(`watchdog_kill_ack`·`thermal_kill_ack`·`earlyoom_kill`·`docker_kill`)은 ① 을 만들지 못한다.** 그것은 "이 모델을 이 vLLM 이 못 받는다" 가 아니라 "이 호스트가 지금 이만큼의 상주를 감당하지 못한다" 는 진술이고, 처방이 예산·KV 클램프·PLE 모드이지 버전핀·포크가 아니다. 또한 **구간 안에 집행된 사살이 있으면 `serve_init_immediate_death` 는 반증된다** — 같은 관측(컨테이너가 사라졌다)에 두 해석이 있고 시각 대조가 그것을 가른다. 실증: camp-26090918 의 void 3건이 전부 워치독 사살이었는데 "FP8 컨테이너 일관 hang" 으로 기록됐고, 그 서술이 근거 없는 체크포인트 재다운로드로 이어졌다. 사살 어휘의 단일 소유는 `adversarial-benchmark/scripts/classify_cell.sh` 이며 이 판정기는 그것을 **import** 한다(거울 ✗).
- **핸드오프(recipe는 소유 ✗)**: 사용자에게 *"이건 vLLM 측 문제 → upstream 에 버전핀을 넘길까요?"* **명시 승인 요청** → 승인 시 `upstream-version-watch` §escalation 으로 핸드오프(증거 첨부). **버전핀 변경·이미지 빌드를 하지 않는다**. rebuild 된 이미지로 전략수립 재진입.
- **carry-forward 금지 정합**: escalation 판정도 **모델×하드웨어마다 재확정**(이전 모델의 "됐다/안 됐다" 전가 ✗).
- **런타임블럭/서브 주의**: 2026-09-04(`plan_26090412` B안)부터 **서브도 웹 도구를 직접 갖는다**(`search` capability · `MODE:a2a-agent` 한정 — 멀티 ray-worker 는 런타임 스킬이 0 이라 대상 아님). 종전 서술의 "이중게이트(∧ egress-online)" 는 **코드에 없던 문**이었다(감사 실측). 서브는 자기 `EGRESS_STATE` 를 페르소나로 받아 판단하고, 검색 이력을 `external_search[]` 로 회수한다 — egress 가 online 이 아니면 증상만 상향 보고하고 메인이 처방한다(종전 D12 경로는 그대로 폴백이다).

## 7. 범위 (Phase 1 / Phase 2)

- **Phase 1 (In)**: 파싱 → 후보 생성 → 결정론 추정·하드게이트·랭킹 → 리포트 → HITL → 3종 세트 → 되먹임 로그. *실서빙 없음.*
- **Phase 2 (In)**: 인터뷰 → lock-set → 실서빙 trial-loop(절대 KV 클램프 수렴) → 검증된 3종 세트 + simlog 증거.
- **Out (명시적 제외)**: 품질/정확도 측정·랭킹(영구 밖) · 속도/레이턴시 벤치(=`adversarial-benchmark`) · `tensor-parallel-size` 축 자동탐색 · 멀티노드 2-node Ray 서빙(workflow S3).

## 8. 보조 파일

**Phase 1 스크립트**: `scripts/quant_table.sh` · `parse_model_config.sh` · `crosscheck_model_card.sh`(모델카드 교차검증 + 외부 HF API VRAM 이중검증 — 유일한 예외적 네트워크 호출) · `estimate_vram.sh` · `rank_recipes.sh` · `gen_recipe_set.sh` · `feedback_log.sh`.

**Phase 2 스크립트**: `scripts/parse_vllm_log.sh` · `functional_smoke.sh` · `sim_classify.sh` · `run_trial.sh` · `preload_ram_gate.sh` · `simlog(Rust `recipe_runtime::simlog`)`(+`vllm_logging_config.json`).

**오케스트레이터 / 입력**: `recipe.sh`(`estimate`/`generate`/`simulate`) · `config.example.yaml` · `config.yaml` · `lockset.json`.

**조건부 references(필요할 때만 연다)**
- `references/parse-and-crosscheck.md` — config 입력·결정론 경계표·parse/crosscheck/후보/rank/generate 상세.
- `references/phase2-interview.md` — lock/soft/free 인터뷰 질문지·파서 caveat·lock-set 스키마·UX 4항목.
- `references/kv-clamp.md` — 절대 KV 클램프·타겟-GPU 이식 예산·측정 vs 공식·인코딩 사전적재·MoE 백엔드·런타임 패치.
- `references/serving-closeout.md` — trial-loop 배선·참조-그라운디드 복구·마무리(lite/용처/hint) 시퀀스.

근거: `docs/plan/plan_2026060819_1`(Phase 1 승인본) · `plan_2026062121_1`(Phase 2) · Seed `seed_e02364cce49d`.
