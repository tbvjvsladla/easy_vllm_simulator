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

> **§0.0 진입 전제 — 테라포밍-완수 Flag 게이트**: 작업(estimate/generate/simulate) 전 `manifest_contract` 가 manifest 실재·`terraforming.complete/branch_verified`·HW 사실·`model_source`를 검사하고, `self_role: sub`이면 `terraforming.issued_by: sub`와 `terraforming.confirmed_by: main` + `confirmed_at`까지 fail-closed 로 요구한다. 미발급이면 **info-only**(개념 설명만 가능, 환경특정 deliverable 금지). SSH 가 endpoint 를 인증하며 unsigned Agent Card 는 discovery metadata 다. TP 는 manifest 에서만 파생한다(git 브랜치 폴백 ✗).

고정된 **한 모델**을 타깃 GPU 예산에 맞춰 두 페이즈로 탐색한다.

- **Phase 1 (추정·추천)**: `config.json` 결정론 파싱 → LLM 후보 생성 → 결정론 VRAM 추정·하드게이트·랭킹 → HITL 선택 → 3종 세트 생성 + 되먹임 로그(*실서빙 없음*).
- **Phase 2 (실서빙 검증)**: 멀티턴 인터뷰로 lock/soft/free lock-set 확정 → **실서빙 trial-loop**로 **절대 KV 클램프** 수렴 → 3종 세트 + `docs/simlog/` 증거(*`/health` + 기능 스모크 검증*).

> 설계 원칙: **결정·게이트·랭킹·분류는 결정론 스크립트**(`scripts/`, Rust ELF)가 책임지고 LLM 은 후보 탐색과 인터뷰만 한다. `whichllm` 패키지를 import 하지 않는다(값은 `rust/runtime/src/quant_table.rs` 에 벤더링).

## Contract

- **Goal** — 한 모델 × 이 하드웨어에서 실서빙되는 3종 세트(`.yaml`+`.sh`+`.env`)를 만들고, KV 를 측정 기반 절대 클램프로 고정해 이식 가능하게 한다.
- **When to invoke** — "이 모델 어떤 설정으로 띄울까" · VRAM 예산 맞춤 · KV/batch/파서/backend 튜닝 · 실서빙 검증 요청.
- **Inputs** — `config.yaml`(모델 경로·예산·`safety_margin`=`gate_margin`·`target_gpu.target_gmu`=`deploy_gmu`·`declared_axes`·serving 이름) · 모델 `config.json`+safetensors(NAS) · `output/<topology>/manifest.yaml` · Phase 2 `lockset.json`.
- **Outputs** — `output/<t>/configs/<name>.{yaml,sh}` + `envs/.env.<name>` · `feedback/.last_ranking.json` · Phase 2 `docs/simlog/<run_id>/` + 수렴 레시피 · 라이브 serve.
- **Mandatory procedural spine** — 아래 9단계(순서 고정).
- **State transitions** — serve `/health` 200 + 기능 스모크 통과로 `runtime-ready` 를 만든다. `evidence-complete`/`promotion-ready` 는 `policies/runtime/completion_gate.sh` 소유.
- **HITL/safety boundaries** — 모델 자동 다운로드 ✗ · 전부-FAIL 인피저블 단정 전 측정·외부검증 2단계 의무 · 정지 신호(`axes_exhausted`·`fingerprint_recurrence`·`vram_infeasible`·`host_kill_recurrence`·`unknown_unresolved`·`harness_deficit`)는 재개 가능 체크포인트와 함께 Model-C · per-trial teardown 필수.
- **Deterministic commands** — `recipe.sh {estimate,generate,simulate}` · `scripts/parse_model_config.sh` · `crosscheck_model_card.sh` · `estimate_vram.sh` · `rank_recipes.sh` · `gen_recipe_set.sh` · `run_trial.sh` · `sim_classify.sh` · `parse_vllm_log.sh` · `functional_smoke.sh` · `preload_ram_gate.sh` · `cleanup_docker.sh` · `escalation_predicate.sh` · `simlog`(`recipe_runtime::simlog`).
- **Handoff contract** — 입력 ← `terraforming_node`(Flag·TP·NAS) · 빌드 필요/버전 불가 → `upstream-version-watch`(native dep · §5.5 escalation) · 서빙 성공 → `adversarial-benchmark` lite(자동) / full(HITL).
- **Owns (state)** — `serving-triplet`(`<model>.{yaml,sh}` + `.env.<model>`) · `runtime-patch`(`<model>_patch.py`) · `kv-clamp` · `lockset.json` · `serve-lifecycle`.
- **3+1+1 소유 경계**(`rules/workflow.md` §3+1+1): **serve 시점에 성립하는 것**(트리플렛 3 단독 소유 + 런타임 패치; `policy:RUNTIME_PATCH_NO_CARRY_FORWARD`)은 이 스킬 소유다. 빌드 시점 산출물(`build_patches_src/`·`build_patches/`·포크 핀·변종 `IMAGE_TAG`)은 `upstream-version-watch` 소유이며 발견 시 §5.5 로 핸드오프만 한다.

## Mandatory procedural spine

1. **Flag 확인**(§0.0) — 미발급이면 info-only redirect 종료.
2. **parse** — `parse_model_config.sh`. 모델 부재면 다운로드 금지·비0 종료·중단.
3. **모델카드 교차검증** — `crosscheck_model_card.sh`. MISMATCH=비0 게이트, special-dep 경보는 분류 후 핸드오프(`references/parse-and-crosscheck.md` §3).
4. **후보 생성** — LLM 탐색(유일한 확률론 단계) 또는 `--auto` 결정론 그리드.
5. **rank + 하드게이트** → 리포트 → **HITL `recipe_id` 선택**. 전부 FAIL 이면 인피저블 단정 전 2단계 의무.
6. **generate**(Phase 1 종료 가능) — 3종 세트 emit (`max-num-seqs`·`kv-cache-memory-bytes` 는 측정 산물이라 여기서 미emit).
7. **Phase 2 인터뷰 → lock-set**(`references/phase2-interview.md`) — 타깃 GPU 0순위, soft 변수 `*_candidates` 채움.
8. **trial-loop**(`recipe.sh simulate`) — `preload_ram_gate.sh` → `run_trial.sh` → `sim_classify.sh` → 조정 반복(횟수 상한 없음, `explorer_search::EXPLORER_KNOBS` 기반 진행측도·정지 신호 종료). 최소 2-트라이얼 **2-위상**(언클램프 실측 → batch 산출 → 클램프+batch 고정 재검증)으로 절대 KV 클램프와 `max-num-seqs` 를 수렴한다(세부 산식 정본: `references/kv-clamp.md` §1·§3):
   - **`deploy_gmu` ≠ `gate_margin`**: `target_gpu.target_gmu`(배포 yaml·클램프 천장 승수, 미선언 exit 5)와 `safety_margin`(검증 게이트 승수)을 분리한다. host 흐름에서 선언 `vram_budget_gb` 가 노드 per_card 와 5% 초과 괴리면 exit 5.
   - **`max-num-seqs`**: `declared_axes` 요구가 있을 때만 엔진 보고 `kv_cache_tokens` 기반 `KV_fit` 과 비교해 산출·emit 한다(요구 없으면 미emit, 손레버 batch 미덮어쓰기).
   - **수렴 각인**: `--lockset-out`(기본 캠페인 셀 lockset)에 `provenance=explorer-phase2`·`batch_source`·`gmu_source`·`kv_source`·`trial_provenance` 를 기록한다(어휘 소유: `campaign_template_validator.sh`; 자체검사: `scripts/selftest_gmu_roles_batch.sh`, `verify_distribution.sh` 상시 실행).
9. **마무리**(`references/serving-closeout.md`) — lite 벤치 핸드오프 → opt-out 경고 → 유지/down 분기 → 용처 매뉴얼 → hint 제안.

## Failure → reference routing

| 실패 신호 | 라우팅 대상 (정확 경로) |
|---|---|
| trial 실패 class 판정(`vram_oom`/`functional`/`vram_infeasible`/`unknown`) | `skills/vllm-recipe-explorer/scripts/sim_classify.sh` |
| KV 불일치 · 클램프 산정 · 타겟-GPU 이식 예산 · MoE backend 즉사 | `skills/vllm-recipe-explorer/references/kv-clamp.md` |
| lock/soft 변수·파서명·backend 폴백 순서 재조정 | `skills/vllm-recipe-explorer/references/phase2-interview.md` |
| `functional`·`unknown` 복구 · 수렴 후 마무리 시퀀스 | `skills/vllm-recipe-explorer/references/serving-closeout.md` |
| 파싱·교차검증·랭킹 입력 의심(coarse quant·du 오염·`text_config`) | `skills/vllm-recipe-explorer/references/parse-and-crosscheck.md` |
| 기동 전 호스트 RAM 여유 부족 | `skills/vllm-recipe-explorer/scripts/preload_ram_gate.sh` |
| 모델 요구 native lib(DeepGEMM 류) — 빌드평면 소유 | `skills/upstream-version-watch/references/source-build.md` |

## 3. 안전 (절대 규칙)

- **모델 자체 다운로드 금지.** NAS 부재 시 비0 중단. ephemeral 다운로드 승인 요청 시 사전추정 GiB 를 함께 제시한다.
- 결정론 스크립트는 `scripts/*.sh` → `rust/runtime` ELF 로 실행하며 호스트 `python3`·PyYAML·`whichllm` 을 쓰지 않는다.
- 로컬 config 파싱 스크립트는 무네트워크이나, **에이전트 전략수립의 외부 교차검증(HF 모델카드·vLLM GitHub)은 허용·의무**(모델획득 격리 한정, 외부접속 전반 차단 ✗).
- **Phase 2 teardown(필수)**: 트라이얼 종료마다 `cleanup_docker.sh` / `run_trial` `finally` 가 `docker rm -f` 로 컨테이너를 회수한다(통합메모리 잔류 OOM 방지).

## 5.5 escalation — "현 vLLM 불가" 발견 → upstream 핸드오프

> `upstream-version-watch` 의 native dep 보강과 별개 축으로, **vLLM 버전 자체가 모델을 못 받는** 예외 경로(공식 미지원·포크 필요·transformers-only; 절차 정본: `rules/workflow.md` §escalation 역루프). 매 서빙요청마다 외부리서치 ✗.

- **발견 술어(① ∧ ② 모두 필수)**: ① 구동불가 증상(`scripts/escalation_predicate.sh` 가 결정론 판정) ∧ ② 외부 교차검증 확증(HF 모델카드 포크 지목 + vLLM GitHub issue/release/PR).
- **호스트 사살 배제**: 호스트 평면 사인(`watchdog_kill_ack`·`thermal_kill_ack`·`earlyoom_kill`·`docker_kill`)은 ① 을 만들지 못하며 구간 내 집행된 사살이 있으면 `serve_init_immediate_death` 는 반증된다. 사살 어휘 소유는 `adversarial-benchmark/scripts/classify_cell.sh` 하나다.
- **핸드오프(recipe 소유 ✗)**: 사용자 명시 승인 후 `upstream-version-watch` §escalation 으로 증거와 함께 넘긴다(버전핀 변경·빌드 금지, carry-forward 금지 — 모델×HW 마다 재확정).
- **서브 주의**: `MODE:a2a-agent` 서브는 웹 검색 도구를 직접 갖고 `EGRESS_STATE` 에 따라 검색 이력을 `external_search[]` 로 회수한다(비-online egress 면 증상 상향 보고 후 메인 처방).

## 7. 범위 (Phase 1 / Phase 2)

- **In**: Phase 1(파싱→후보→VRAM 추정/게이트/랭킹→HITL→3종 세트→되먹임 로그) · Phase 2(인터뷰→lock-set→실서빙 trial-loop→절대 KV 클램프 수렴→simlog 증거).
- **Out**: 품질/정확도 랭킹 · 속도/레이턴시 벤치(`adversarial-benchmark`) · `tensor-parallel-size` 자동탐색 · 멀티노드 2-node Ray 서빙(workflow S3).

## 8. 보조 파일

- **Phase 1 스크립트**: `scripts/quant_table.sh` · `parse_model_config.sh` · `crosscheck_model_card.sh`(HF API VRAM 이중검증) · `estimate_vram.sh` · `rank_recipes.sh` · `gen_recipe_set.sh` · `feedback_log.sh`.
- **Phase 2 스크립트**: `scripts/parse_vllm_log.sh` · `functional_smoke.sh` · `sim_classify.sh` · `run_trial.sh` · `preload_ram_gate.sh` · `cleanup_docker.sh` · `escalation_predicate.sh` · `selftest_gmu_roles_batch.sh` · `simlog`(`recipe_runtime::simlog`, `vllm_logging_config.json`).
- **오케스트레이터 / 입력**: `recipe.sh`(`estimate`/`generate`/`simulate`) · `config.example.yaml` · `config.yaml` · `lockset.json`.
- **조건부 references**: `references/parse-and-crosscheck.md` · `references/phase2-interview.md` · `references/kv-clamp.md` · `references/serving-closeout.md`.
