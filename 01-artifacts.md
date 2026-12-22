# 01 · 실제 사용한 산출물과 재현 절차

## 1.1 적용 판정 표
> 기계가 적용 증거(빌드 원장 · 원장이 없으면 라벨된 재구성) × 파일 × 선언을 대사한 결과다. `artifacts/` 에는 재현 입력과 확인되지 않은 참고 형상도 포함될 수 있다. 파일별 검증 상태와 근거를 아래 표에서 확인한다.

<!-- FACT:slots -->
| 슬롯 | 실림 | 파일 | 신호 | 적용 증거 | 사유 |
|---|---|---|---|---|---|
| `build_patch_post` | 안 실림 | — | 1-signal | build-ledger:docker-image(main-local):sha256:1491a73b3a995cfa384661124e55b7c7d5dc00dbd0e2d9c142c95f25832f89fe:/opt/easy-vllm/build_ledger.json · 빌드 시 원장(후속 이미지 층은 별도 관측) | 적용 판정 없음 — 원장 관측(기계 파생) |
| `build_patch_pre` | 안 실림 | — | 1-signal | build-ledger:docker-image(main-local):sha256:1491a73b3a995cfa384661124e55b7c7d5dc00dbd0e2d9c142c95f25832f89fe:/opt/easy-vllm/build_ledger.json · 빌드 시 원장(후속 이미지 층은 별도 관측) | 적용 판정 없음 — 원장 관측(기계 파생) |
| `build_recipe` | 실림 | `artifacts/build_recipe/Dockerfile` · `artifacts/build_recipe/requirements.txt` | 3-signal | build-ledger:build-ledger.dockerfile | vLLM 0.35.0 공유 이미지의 레시피다. NGC 26.09 베이스에 릴리스 wheel 과 requirements 를 설치한다. 이 모델을 위한 줄은 없고, 이 캠페인은 재빌드하지 않고 기존 이미지를 썼다(devlog_26122211_뮤즈글리머15_A단계 §결정). |
| `compose` | 실림 | `artifacts/compose/.env.template` · `artifacts/compose/arm_patch.sh` · `artifacts/compose/docker-compose.yaml` | 2-signal | file:output/single/docker-compose.yaml | (a) 셀의 `<CONFIG_FILE>_patch.py` 가 있으면 purelib 에 `.pth` 한 줄을 써서, 이후 뜨는 모든 파이썬 프로세스가 패치를 자동 로드하게 한다. 공유 빌딩블럭이며 이 모델의 요구가 아니다. (b) 런타임 패치를 무장하는 유일한 통로다. explorer 트라이얼이 이것을 부르지 않던 배선 누락이 W2 다. (c) 발화했다. `[arm_patch] runtime patch armed → /app/configs/muse-glimmer-15-30b_patch.py` 가 측정 기동 로그에 있다(`output/single/benchlog/sweep_muse-glimmer-15-30b/lite_engine_head_muse-glimmer-15-30b.log` L29). 바이트는 측정 전… |
| `fork_pin` | 안 실림 | — | 1-signal | none:.claude/policies/arch_variant_ledger.json | 셀 env 에 VARIANT 줄 없음 = stock(workflow.md §변종 좌표의 거처)(기계 파생) |
| `runtime_patch` | 실림 | `artifacts/runtime_patch/muse-glimmer-15-30b_patch.py` | 3-signal | none:output/single/configs/muse-glimmer-15-30b_patch.py | (a) vLLM 0.35.0 `muse_glimmer.py` 의 `embed_tokens = VocabParallelEmbedding(...)` 생성에 `quant_config=quant_config` 와 `prefix=maybe_prefix(prefix, "embed_tokens")` 두 인자를 넣는다. 업스트림 PR 75696(머지 `db427dc2`)의 텍스트 쪽 한 hunk 이고, 그 PR 의 비전·비디오·파서 변경은 이식하지 않았다. lazy meta-path finder 로 모듈 import 때 소스를 치환해 컴파일하며, 이 방식은 자체 설계다. (b) 빼면 4bit 로 패킹된 임베딩 가중치에 맞는 파라미터가 없어 로드가 형상 불일치로 막힐 것으로 판단했다(W1). 다만 stock 기동 실패는… |
| `triplet` | 실림 | `artifacts/triplet/.env.muse-glimmer-15-30b` · `artifacts/triplet/muse-glimmer-15-30b.sh` · `artifacts/triplet/muse-glimmer-15-30b.yaml` | 3-signal | file:output/single/configs/muse-glimmer-15-30b.yaml | 서빙 노브(1.3) · 러너(`--tool-call-parser muse_glimmer` · `--reasoning-parser muse_glimmer` · arm_patch source) · 셀 env(`IMAGE_TAG` · `CONFIG_FILE`)다. 측정이 이 셀 config 로 돌았다(검증 = cell-run). 노브 값의 지위는 1.3 이 정한다. |

**레시피 경고 · 실린 리비전**(기계 관측 — 수신자 빌드가 여기서 갈라질 수 있다)

- `build_recipe` `output/single/Dockerfile` 실린 리비전: 리비전 미특정 · 선택 방법 `worktree(측정 이미지 docker history 의 RUN·COPY 와 전수 일치 · Dockerfile 전체 바이트는 미검증)` · docker history 대조 8/8 · 실린 바이트 `worktree` · 쓰인 바이트임을 관측으로 확인 아니오
- `build_recipe` `output/single/requirements.txt` 실린 리비전: 리비전 미특정 · 선택 방법 `worktree(빌드 원장 sha256 일치 — 쓰인 바이트 관측 확인 = 예)` · docker history 대조 없음 · 실린 바이트 `worktree` · 쓰인 바이트임을 관측으로 확인 예
- `compose` `.claude/skills/upstream-version-watch/assets/configs/arm_patch.sh` 실린 리비전: 커밋 `c8bb20e77e52` · 선택 방법 `worktree(mtime 2026-12-21T06:58:43Z ≤ 측정 2026-12-22T07:53:10Z(sweep_index.generated_utc) · 바이트 = 측정 전 마지막 커밋 c8bb20e77e52)` · docker history 대조 없음 · 실린 바이트 `worktree` · 근거 `mtime≤measured` · 쓰인 바이트임을 관측으로 확인 아니오
- `compose` `output/single/docker-compose.yaml` 실린 리비전: 커밋 `9674398e625f` · 선택 방법 `worktree(mtime 2026-12-21T07:37:50Z ≤ 측정 2026-12-22T07:53:10Z(sweep_index.generated_utc) · 바이트 = 측정 전 마지막 커밋 9674398e625f)` · docker history 대조 없음 · 실린 바이트 `worktree` · 근거 `mtime≤measured` · 쓰인 바이트임을 관측으로 확인 아니오

**싣지 않은 파일**(슬롯별 사유 — 빌드 때 skip 된 패치는 아래 적용 집합 표에 있다)

- `build_patch_post` known-non-patch 1건: `.gitkeep`
- `build_patch_pre` known-non-patch 1건: `.gitkeep`

**파일별 검증 · 관련성**(`generated-unverified` = 실행 검증되지 않은 생성물 — 파일 첫 줄 경고 · PAYLOAD 파일 기록과 같은 표시 · 관련성 = ① 패치 선언 대상 × 모델 config ② 엔진 로그 발화 서명 — 둘 다 관측일 때만 required/inactive-inferred)

| 슬롯 | 파일 | 검증 | 검증 근거 | 관련성 | 관련성 근거 |
|---|---|---|---|---|---|
| `build_recipe` | `artifacts/build_recipe/Dockerfile` | `generated-unverified` · renderer | 실린 Dockerfile(worktree) · docker history RUN·COPY 8/8 일치 — Dockerfile 전체 원본 바이트의 동일성은 확인하지 못했다(_select_dockerfile · worktree(측정 이미지 docker history 의 RUN·COPY 와 전수 일치 · Dockerfile 전체 바이트는 미검증)) | `unknown` | 파일의 실행 당시 바이트가 확인되지 않았다(generated-unverified · 생성 renderer) — 이 표시만으로 경로 실행 여부나 필요 여부를 판정하지 않는다(참고 형상) |
| `build_recipe` | `artifacts/build_recipe/requirements.txt` | `verified` · cell-run | 쓰인 레시피(build-ledger.dockerfile) — 개정 선택 slots.build_recipe.evidence.selected_revisions | `required` | 재현 경로 입력(패치 아님 — 관련성 판정은 빌드 패치만 · 이 셀의 빌드·기동 경로가 읽는 파일) |
| `compose` | `artifacts/compose/.env.template` | `verified` · cell-run | 셀 서빙 경로 입력(측정 당시 개정 · slots.compose.evidence.selected_revisions · env 형상은 값 치환 사본) | `required` | 재현 경로 입력(패치 아님 — 관련성 판정은 빌드 패치만 · 이 셀의 빌드·기동 경로가 읽는 파일) |
| `compose` | `artifacts/compose/arm_patch.sh` | `generated-unverified` · renderer | arm_patch.sh: worktree(mtime 2026-12-21T06:58:43Z ≤ 측정 2026-12-22T07:53:10Z(sweep_index.generated_utc) · 바이트 = 측정 전 마지막 커밋 c8bb20e77e52) — 측정 당시 실행 바이트는 별도 관측되지 않았다 | `unknown` | 파일의 실행 당시 바이트가 확인되지 않았다(generated-unverified · 생성 renderer) — 이 표시만으로 경로 실행 여부나 필요 여부를 판정하지 않는다(참고 형상) |
| `compose` | `artifacts/compose/docker-compose.yaml` | `generated-unverified` · renderer | docker-compose.yaml: worktree(mtime 2026-12-21T07:37:50Z ≤ 측정 2026-12-22T07:53:10Z(sweep_index.generated_utc) · 바이트 = 측정 전 마지막 커밋 9674398e625f) — 측정 당시 실행 바이트는 별도 관측되지 않았다 | `unknown` | 파일의 실행 당시 바이트가 확인되지 않았다(generated-unverified · 생성 renderer) — 이 표시만으로 경로 실행 여부나 필요 여부를 판정하지 않는다(참고 형상) |
| `runtime_patch` | `artifacts/runtime_patch/muse-glimmer-15-30b_patch.py` | `verified` · cell-run | 셀 configs 의 런타임 패치(arming 관측 — 측정 기동 로그 output/single/benchlog/sweep_muse-glimmer-15-30b/lite_engine_head_muse-glimmer-15-30b.log:29 · output/single/benchlog/sweep_muse-glimmer-15-30b/lite_engine_muse-glimmer-15-30b.log:29 (`[arm_patch] runtime patch armed → /app/configs/muse-glimmer-15-30b_patch.py` = .pth 무장 · 패치 효과 자체는 별도 관측)) | `required` | 재현 경로 입력(패치 아님 — 관련성 판정은 빌드 패치만 · 이 셀의 빌드·기동 경로가 읽는 파일) |
| `triplet` | `artifacts/triplet/.env.muse-glimmer-15-30b` | `verified` · cell-run | 셀 트리플렛 — 측정이 이 셀 config 로 돌았다(스윕 색인) | `required` | 재현 경로 입력(패치 아님 — 관련성 판정은 빌드 패치만 · 이 셀의 빌드·기동 경로가 읽는 파일) |
| `triplet` | `artifacts/triplet/muse-glimmer-15-30b.sh` | `verified` · cell-run | 셀 트리플렛 — 측정이 이 셀 config 로 돌았다(스윕 색인) | `required` | 재현 경로 입력(패치 아님 — 관련성 판정은 빌드 패치만 · 이 셀의 빌드·기동 경로가 읽는 파일) |
| `triplet` | `artifacts/triplet/muse-glimmer-15-30b.yaml` | `verified` · cell-run | 셀 트리플렛 — 측정이 이 셀 config 로 돌았다(스윕 색인) | `required` | 재현 경로 입력(패치 아님 — 관련성 판정은 빌드 패치만 · 이 셀의 빌드·기동 경로가 읽는 파일) |
<!-- /FACT:slots -->

<!-- FACT:applied_set -->
**적용 집합** — 상태 `observed` · 출처 `docker-image(main-local):sha256:1491a73b3a995cfa384661124e55b7c7d5dc00dbd0e2d9c142c95f25832f89fe:/opt/easy-vllm/build_ledger.json · 빌드 시 원장(후속 이미지 층은 별도 관측)`

| 단계 | 파일 | 결과 | 결과 출처 | 사유 | 실림 | model-trigger |
|---|---|---|---|---|---|---|
| inline | `has-opaque-type` | skipped | build-ledger | torch supports hoist / no opaque_object / file missing | 안 실림 | — |

**결과 출처 범례**

- `build-ledger` — 이미지 안 빌드 원장이 적용 결과를 기록했다(관측)

**판정 근거**(패치별 — artifacts 가 판정에 쓴 관측 · 스크립트 바이트 정체 = 실린 바이트가 측정 이미지에 구워진 바이트인가)

| 파일 | 스크립트 바이트 정체 | 이미지 사본 sha256 | 적용 표지(상태 찾음/선언) | 정적 규칙 | 원장 분류 |
|---|---|---|---|---|---|
| `has-opaque-type` | — | — | — | — | status-file |

**원장 탐침**(순위: attestation → 메인 로컬 이미지 → 재구성)

| 순위 | 결과 | 대상 |
|---|---|---|
| attestation | absent | output/single/benchlog/attestation_muse-glimmer-15-30b.json(부재) |
| local-image | observed | sha256:1491a73b3a995cfa384661124e55b7c7d5dc00dbd0e2d9c142c95f25832f89fe |
<!-- /FACT:applied_set -->

## 1.2 슬롯별 적용 사유
> 이 절이 답하는 질문: 실린 산출물 하나하나는 무엇을 고치며, 왜 이 셀에 필요했고, 이 셀에서 실제로 발화했으며, 언제 불필요해지는가?

### runtime_patch — `muse-glimmer-15-30b_patch.py`
(a) vLLM 0.35.0 `muse_glimmer.py` 의 `embed_tokens = VocabParallelEmbedding(...)` 생성에 `quant_config=quant_config` 와 `prefix=maybe_prefix(prefix, "embed_tokens")` 두 인자를 넣는다. 업스트림 PR 75696(머지 `db427dc2`)의 텍스트 쪽 한 hunk 이고, 그 PR 의 비전·비디오·파서 변경은 이식하지 않았다. lazy meta-path finder 로 모듈 import 때 소스를 치환해 컴파일하며, 이 방식은 자체 설계다. (b) 빼면 4bit 로 패킹된 임베딩 가중치에 맞는 파라미터가 없어 로드가 형상 불일치로 막힐 것으로 판단했다(W1). 다만 stock 기동 실패는 관측하지 않았다. (c) 발화했다. 측정 기동 로그에 `[muse_glimmer_patch] applied: embed_tokens quant_config (vllm#75696)` 가 있다(`output/single/benchlog/sweep_muse-glimmer-15-30b/lite_engine_head_muse-glimmer-15-30b.log` L43·L56). (d) 목표 vLLM 이 이 인자를 스스로 넘기면 불필요하다. 버전이 다르거나 대상 줄이 정확히 한 번 나오지 않으면 skip 하지 않고 import 에서 멈춘다.

> [원문] muse-glimmer-15-30b_patch.py §L37-42
> if found != _VLLM_VERSION:
> raise ImportError(f"[muse_glimmer_patch] written for vllm {_VLLM_VERSION}, found {found}")
> path = self.get_filename(fullname)
> source = self.get_data(path).decode("utf-8")
> if source.count(_OLD) != 1:
> raise ImportError("[muse_glimmer_patch] embed_tokens construction not found exactly once")

### compose — `arm_patch.sh` (`generated-unverified` · renderer · 측정 당시 실행 바이트 미관측)
(a) 셀의 `<CONFIG_FILE>_patch.py` 가 있으면 purelib 에 `.pth` 한 줄을 써서, 이후 뜨는 모든 파이썬 프로세스가 패치를 자동 로드하게 한다. 공유 빌딩블럭이며 이 모델의 요구가 아니다. (b) 런타임 패치를 무장하는 유일한 통로다. explorer 트라이얼이 이것을 부르지 않던 배선 누락이 W2 다. (c) 발화했다. `[arm_patch] runtime patch armed → /app/configs/muse-glimmer-15-30b_patch.py` 가 측정 기동 로그에 있다(`output/single/benchlog/sweep_muse-glimmer-15-30b/lite_engine_head_muse-glimmer-15-30b.log` L29). 바이트는 측정 전 마지막 커밋과 같다고 판정됐다(1.1). (d) 런타임 패치가 필요 없어지면 이 셀에서 발화하지 않는다. purelib 에 쓸 수 없으면 경고만 내고 계속한다(L29-L31 · 침묵은 아니다).

### compose — `docker-compose.yaml` · `.env.template` (`docker-compose.yaml` 은 `generated-unverified`)
single 서빙 경로의 compose 와 프로젝트 env 형상(`NAS_MODEL_PATH` 등 마운트 변수)이다. 모델 고유의 수정은 없고 측정 당시 커밋 판본이다(1.1). 불필요해지는 조건은 없다(재현 경로 입력).

### triplet — `muse-glimmer-15-30b.yaml` · `.sh` · `.env.muse-glimmer-15-30b`
서빙 노브(1.3) · 러너(`--tool-call-parser muse_glimmer` · `--reasoning-parser muse_glimmer` · arm_patch source) · 셀 env(`IMAGE_TAG` · `CONFIG_FILE`)다. 측정이 이 셀 config 로 돌았다(검증 = cell-run). 노브 값의 지위는 1.3 이 정한다.

### build_recipe — `Dockerfile`(`generated-unverified` · docker history RUN·COPY 8/8 일치) · `requirements.txt`(verified)
vLLM 0.35.0 공유 이미지의 레시피다. NGC 26.09 베이스에 릴리스 wheel 과 requirements 를 설치한다. 이 모델을 위한 줄은 없고, 이 캠페인은 재빌드하지 않고 기존 이미지를 썼다(devlog_26122211_뮤즈글리머15_A단계 §결정).

### 싣지 않은 슬롯
- `build_patch_pre` · `build_patch_post`: 실린 패치 없음(`.gitkeep` 만). 빌드 원장의 inline `has-opaque-type` 은 skipped 다(1.1 표 · 원장 관측). 이 모델은 빌드 시점 수정이 필요 없었다.
- `fork_pin`: 셀 env 에 `VARIANT` 줄이 없다 = stock.

## 1.3 값의 지위표
> 서빙 설정의 노브 **전부**와 기계가 모은 후보 지위다(lockset 출처 · yaml 주석 · 엔진 기본값). 최종 지위는 아래 `kind: value-status` 블록이 정한다. 표의 노브마다 블록이 정확히 하나 있어야 린터를 통과한다.

<!-- FACT:value_status -->
서빙 노브 6개 — 노브마다 `kind: value-status` 블록이 **정확히 1개** 있어야 한다(노브·값은 이 표의 글자 그대로 · 값 칸의 `\|` 는 `|` 로 적는다).

| 노브 | 값 | 후보 지위 | 후보 근거 | yaml 주석 | 출처 |
|---|---|---|---|---|---|
| `gpu-memory-utilization` | 0.95 | declared-requirement | lockset 출처 gmu_source=target_gmu · lockset provenance=explorer-phase2 | — | lockset.gmu_source=target_gmu |
| `max-model-len` | 131072 | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `max-num-seqs` | 16 | declared-requirement | lockset 출처 batch_source=declared-requirement · lockset provenance=explorer-phase2 | — | lockset.batch_source=declared-requirement |
| `kv-cache-memory-bytes` | 3227807269 | tuned | lockset 출처 kv_source=measured-clamp · lockset provenance=explorer-phase2 | — | lockset.kv_source=measured-clamp |
| `attention-backend` | TRITON_ATTN | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `language-model-only` | true | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
<!-- /FACT:value_status -->

> 이 절이 답하는 질문: 각 서빙 노브의 값은 이 셀에서 어떤 지위인가. 조정됐나, 승계됐나, 음성대조로 일부러 둔 것인가, 엔진 기본값인가, 필요조건인가?

```hint-event
id: V1
kind: value-status
노브: gpu-memory-utilization
값: 0.95
지위: inherited
근거: 셀 선언 target_gmu(사람 선언 계층)에서 파생 · 바꿔 잰 기록 없음 · 빼거나 바꿔서 실패가 관측된 적 없음(lockset 후보 declared-requirement 는 출처 꼬리표이지 실패 관측이 아니다)
출처: [testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §환경, muse-glimmer-15-30b.yaml]
```

```hint-event
id: V2
kind: value-status
노브: max-model-len
값: 131072
지위: inherited
근거: 계획이 정한 C1 형상(512K 컨텍스트는 범위 밖) · 이 값으로 KV 필요량을 산정했고 다른 값은 시도하지 않았다
출처: [plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §1. 질문과 목표, docs/simlog/2026122202_1_meta-models_Muse-Glimmer-1.5-30B-NVFP4/correction_history.jsonl]
```

```hint-event
id: V3
kind: value-status
노브: max-num-seqs
값: 16
지위: inherited
근거: 계획 C1 셀 설정의 손레버(--max-num-seqs 16) · explorer 가 선언 동시성 요구로 그대로 잠갔다(batch_source declared-requirement = 요구 ≤ KV-fit) · 스윕 기록 없음
출처: [plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §5. 실험 설계, docs/simlog/2026122202_1_meta-models_Muse-Glimmer-1.5-30B-NVFP4/correction_history.jsonl]
```

```hint-event
id: V4
kind: value-status
노브: kv-cache-memory-bytes
값: 3227807269
지위: tuned
근거: explorer 측정 트라이얼이 131072 토큰 필요량으로 산정한 절대 클램프(min(required, max_safe=6183249668)) · 기본 attention 백엔드 런에서는 3166900759 · TRITON_ATTN 런에서 3227807269 로 다시 수렴 · 엔진은 212,270 토큰으로 보고
출처: [testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §환경, docs/simlog/2026122201_1_meta-models_Muse-Glimmer-1.5-30B-NVFP4/correction_history.jsonl, docs/simlog/2026122202_1_meta-models_Muse-Glimmer-1.5-30B-NVFP4/correction_history.jsonl, output/single/benchlog/sweep_muse-glimmer-15-30b/lite_engine_head_muse-glimmer-15-30b.log]
```

```hint-event
id: V5
kind: value-status
노브: attention-backend
값: TRITON_ATTN
지위: tuned
근거: 기본(FLASH_ATTN) · TRITON_ATTN · 층별 혼합을 짧은 1회씩 비교해 디코드 54.8 · 동시성 16 출력 533 으로 채택(프리필 8K 는 약 4% 손해)
출처: [testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §튜닝, devlog_26122211_뮤즈글리머15_A단계 §결정]
```

```hint-event
id: V6
kind: value-status
노브: language-model-only
값: true
지위: inherited
근거: 계획이 이미지·비디오 입력을 범위 밖으로 두었고 런타임 패치 헤더가 비전 부분 미이식이라 이 플래그로 서빙하라고 적었다 · 빼고 띄운 시도는 없다(실패 관측 ✗)
출처: [plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §1. 질문과 목표, muse-glimmer-15-30b_patch.py]
```

복사하면 위험한 값은 `kv-cache-memory-bytes`(V4)다. 131072 토큰 필요량(엔진 보고 토큰당 KV 바이트 기준)으로 수렴했고 24 GiB 카드의 상한(max_safe)보다 작았다. attention 백엔드만 바꿔도 토큰당 바이트가 달라져 값이 달라졌다. VRAM·백엔드·컨텍스트가 다르면 반드시 다시 잰다. `max-num-seqs 16` · `max-model-len 131072` · `gpu-memory-utilization 0.95` 는 조정한 적이 없는 승계값이라 최적이라는 근거가 없다. `language-model-only` 는 필요조건이 관측된 값이 아니라 패치 범위가 정한 전제다. 비전 입력을 원하면 업스트림 정식 지원 버전으로 가야 한다(패치를 늘리는 것은 이 지도 밖).

## 1.4 재현 절차
> 셀 실행 기록에서 기계가 파생한 명령 순서와 단계별 소요다. 소요가 `미관측` 인 단계는 시각 기록이 없다는 뜻이다(0 이 아니다). 그 아래는 블랙박스 이벤트 원장에서 이 셀의 행을 기계가 뽑아 기동 시도로 묶은 것이고, 마지막은 측정한 실행의 엔진 로그가 echo 한 env 다(측정 당시 값의 정본).

<!-- FACT:reproduce -->
| 순서 | 단계 | 성공 판정 | 소요 | 관측 구간(UTC) | 소요 출처 | 명령 출처 |
|---|---|---|---|---|---|---|
| 1 | build | 빌드 OK · 이미지 실재 | 층 창 1분 32초(docker history 첫 층 → 끝 층 CreatedAt · 캐시 재사용 층 포함 — 빌드 소요 아님) | 2026-12-21T07:57:33Z → 2026-12-21T07:59:05Z (layer-window) | docker history --no-trunc --format '{{json .}}' sha256:1491a73b3a995cfa384661124e55b7c7d5dc00dbd0e2d9c142c95f25832f89fe · 우리 Dockerfile 층 11개의 CreatedAt 첫 층 → 끝 층(캐시 재사용 층은 이전 빌드 시각 — 빌드 소요 아님) | reconstructed(build-ledger build_args + compose build 선언/설정(실행 관측 아님)) |
| 2 | serve | health 200 + 추론 1회(스모크 판정) | ≤ 0분 34초(상한) | 2026-12-22T07:40:50Z → 2026-12-22T07:41:24Z (upper) | docs/logs/main/sessions/serve-muse-glimmer-15-30b-20261222T074050Z.json started_utc(측정을 포함하는 세션) → 첫 측정 시각(output/single/benchlog/sweep_muse-glimmer-15-30b/lite_raw_muse-glimmer-15-30b.json measured_utc(호스트 date -u · lite_bench.sh 가 cold 레그 직전에 찍는 측정 시작)) | derived(스모크 사용법) |
| 3 | bench | 리포트 발행(루브릭 권한 explicit ∧ PASS일 때만 full 인증서) | 11분 46초 | 2026-12-22T07:41:24Z → 2026-12-22T07:53:10Z (exact) | output/single/benchlog/sweep_muse-glimmer-15-30b/lite_raw_muse-glimmer-15-30b.json measured_utc(호스트 date -u · lite_bench.sh 가 cold 레그 직전에 찍는 측정 시작) → sweep_index.generated_utc(호스트 UTC · 두 끝 같은 시계) | reconstructed(bench json + 측정 도구 원문 lite 인자) |

**빌드 층 시각**(관측 · 소요가 아니라 층 창 — 캐시 재사용 층은 이전 빌드의 시각을 가진다)

- `build` 이미지 층 CreatedAt(docker history): 2026-12-21T07:57:33Z → 2026-12-21T07:59:05Z · 층 11개 · 출처 `docker history --no-trunc --format '{{json .}}' sha256:1491a73b3a995cfa384661124e55b7c7d5dc00dbd0e2d9c142c95f25832f89fe` — 우리 Dockerfile 층의 CreatedAt 범위 — 캐시 재사용 층은 이전 빌드 시각을 가진다(소요 아님)

**단계별 명령**(기계 파생 — `명령 출처`가 `derived(…)`이면 사용법에서 파생하고 `reconstructed(…)`이면 괄호 안에 명시된 관측, 파일 선언·설정 또는 추론을 조합해 재구성한다. 예를 들어 docker history와 bench JSON은 기록된 관측이며 compose 파일은 선언·설정이다. 설정만으로 과거 compose build 실행 여부는 알 수 없다. 어느 명령도 실행 원문(로그에 남은 줄)은 아니다)

**1. build**

```sh
# 실린 artifacts/build_recipe/Dockerfile(실린 개정: worktree — 이미지를 지은 바이트임을 관측으로 확인 못함(docker history RUN·COPY 8/8))를 output/single/Dockerfile 자리에 두는 재현 예시다(실제 빌드 컨텍스트 아님).
# 독립 재현용 태그를 지정한다. 측정 이미지와 동일한 바이트·후속 빌드 층까지 재현되는지는 별도 검증한다.
docker build -f output/single/Dockerfile \
  --build-arg RAY_REQUIREMENT=ray==2.48.0 \
  --build-arg VLLM_MANYLINUX=manylinux_2_28 \
  --build-arg VLLM_VERSION=0.35.0 \
  --build-arg VLLM_WHEEL_LOCAL= \
  -t "${REPRO_IMAGE_TAG:?set a separate reproduction image tag}" \
  output/single
# compose 빌드 사용법(실제 실행·재현 등치는 미검증): docker compose -f output/single/docker-compose.yaml --env-file output/single/envs/.env.muse-glimmer-15-30b build
```

**2. serve**

```sh
bash .claude/skills/upstream-version-watch/scripts/single_serve_up.sh muse-glimmer-15-30b
```

**3. bench**

```sh
# bench JSON 필드로 복원: backend · model_id→--model · tokenizer_id→--tokenizer · num_prompts · max_concurrency · request_rate · burstiness · 요청당 입출력 길이 = total_*_tokens ÷ completed(나누어떨어질 때만 — 평균이다 · 요청별 길이는 JSON 에 없다) · 나누어떨어지면 `--dataset-name random` 으로 추정했다(측정 도구가 그 꼴로 부른다 — 아래 도구 원문).
# JSON 에 없는 인자(--endpoint · --base-url · --ignore-eos · --num-warmups · --temperature · --seed · --random-range-ratio · --trust-remote-code)는 측정 도구가 정했다 — level_* = run_bench.sh · lite_cold/lite_warm = lite_bench.sh(.claude/skills/adversarial-benchmark/scripts/) · 셀 스윕 순서는 sweep_bench.sh.
# lite_cold/lite_warm 의 데이터셋 · 부하 인자 = 측정 시점 도구 원문 lite_bench.sh@71a9ed185ad8 L296-L302(리터럴 인자만 · `$변수` 인자는 도구가 값을 정하지 않아 JSON 필드로 채운다) — `total_*_tokens ÷ completed` 는 실측 토큰(chat 템플릿 포함)이지 인자가 아니다.
# output/single/benchlog/sweep_muse-glimmer-15-30b/lite_cold_muse-glimmer-15-30b.json (date 20261222-074135) · 실측 토큰(chat 템플릿 포함 · total ÷ completed · 인자 아님): 입력 663/1 = 663 · 출력 128/1 = 128
vllm bench serve --backend openai-chat --model Muse-Glimmer-1.5-30B --tokenizer /app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4 --trust-remote-code --dataset-name random --random-input-len 512 --random-output-len 128 --random-range-ratio 0 --ignore-eos --num-prompts 1 --max-concurrency 1 --request-rate inf
# output/single/benchlog/sweep_muse-glimmer-15-30b/lite_warm_muse-glimmer-15-30b.json (date 20261222-074152) · 실측 토큰(chat 템플릿 포함 · total ÷ completed · 인자 아님): 입력 1989/3 = 663 · 출력 384/3 = 128
vllm bench serve --backend openai-chat --model Muse-Glimmer-1.5-30B --tokenizer /app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4 --trust-remote-code --dataset-name random --random-input-len 512 --random-output-len 128 --random-range-ratio 0 --ignore-eos --num-prompts 3 --max-concurrency 1 --request-rate inf
```

**슬롯 → 재구성 예시 컨텍스트 매핑**(예시 위치 = `output/<토폴로지>/` · 원천 = 실린 Dockerfile 의 COPY · compose 설정; 실제 실행 경로는 별도 기록 확인)

| zip 경로 | 빌드 컨텍스트 자리 | 근거 |
|---|---|---|
| `artifacts/triplet/.env.muse-glimmer-15-30b` | `envs/.env.muse-glimmer-15-30b` | compose env_file envs/.env.${CONFIG_FILE}(셀 env) |
| `artifacts/triplet/muse-glimmer-15-30b.sh` | `configs/muse-glimmer-15-30b.sh` | compose volumes ./configs:/app/configs |
| `artifacts/triplet/muse-glimmer-15-30b.yaml` | `configs/muse-glimmer-15-30b.yaml` | compose volumes ./configs:/app/configs |
| `artifacts/runtime_patch/muse-glimmer-15-30b_patch.py` | `configs/muse-glimmer-15-30b_patch.py` | compose volumes ./configs:/app/configs |
| `artifacts/build_recipe/Dockerfile` | `Dockerfile` | compose build.dockerfile Dockerfile(리터럴) · build.context . |
| `artifacts/build_recipe/requirements.txt` | `requirements.txt` | Dockerfile COPY requirements.txt |
| `artifacts/compose/.env.template` | `.env` | compose 변수치환 프로젝트 .env(${…} 참조) |
| `artifacts/compose/arm_patch.sh` | `configs/arm_patch.sh` | compose volumes ./configs:/app/configs |
| `artifacts/compose/docker-compose.yaml` | `docker-compose.yaml` | compose 파일(빌드 컨텍스트 루트) |

**기동 성공 판정(관측 · 발행 자격)**: health 200 = true · 추론 1회 = true · 근거 `output/single/benchlog/sweep_muse-glimmer-15-30b/level_01/post_health_muse-glimmer-15-30b.json` · `output/single/benchlog/sweep_muse-glimmer-15-30b/level_01/guidellm_muse-glimmer-15-30b.json`
<!-- /FACT:reproduce -->

<!-- FACT:event_timeline -->
**블랙박스 이벤트 160행**(원장에서 이 셀 label·config 에 맞는 행과 그와 시간이 겹치는 같은 노드의 다른 라벨 창 · 시각순 · 기계 발췌 · 라벨 다름(같은 노드 · 창 밖 이 셀 행과 시간이 겹치는 다른 라벨 선언 창) 3행 — 셀 라벨 일치 집계에서 제외(세션·호출 기록의 귀속 확인과 별도))

> **캠페인 경계** 2026-12-22T01:37:22Z(`camp-261222-muse-glimmer-ab` · evidence.event_campaign_boundary): campaigns/camp-261222-muse-glimmer-ab/campaign.yaml declared_utc 2026-12-22T01:37:22Z · 이 발행이 묶인 측정을 서빙한 budget_declare 창 시작 2026-12-22T07:40:50Z → 경계 = 앞선 값 2026-12-22T01:37:22Z(이전 행 = 같은 셀 이름 · 앞선 캠페인)

> **원장 관측 범위**(노드별 첫 행 → 마지막 행 · evidence.event_ledger_spans): main = 2026-12-21T07:30:25Z → 2026-12-22T07:58:24Z(`docs/logs/main/events/2026-12.jsonl` · `docs/logs/main/events/thermal.jsonl` · `docs/logs/main/events/watchdog.jsonl`)

| # | UTC | 노드 | kind | label | 내용 | 출처 |
|---|---|---|---|---|---|---|
| 1 | 2026-12-22T01:47:50Z | main | `budget_declare` | `serve-muse-glimmer-15-30b` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=23026 · weights_mib=0 · kv_mib=0 · overhead_mib=8192 · mem_total_mib=31218(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 1/13: budget_renew 1회 · 닫힘 budget_clear 2026-12-22T01:51:35Z(선언 후 3m45s) · measured_utc 2026-12-22T07:53:10Z 는 이 창 밖(다른 기동 · 측정 전) | docs/logs/main/events/2026-12.jsonl:58 |
| 2 | 2026-12-22T01:47:50Z | main | `share_declare` | `muse-glimmer-15-30b` | share_declare · weights_mib=0 · kv_mib=0 · mem_total_mib=31218 | docs/logs/main/events/2026-12.jsonl:59 |
| 3 | 2026-12-22T01:47:50Z | main | `serve_start` | — | serve_start · model=Muse-Glimmer-1.5-30B · tensor_parallel_size=1 · topology=single · session=serve-muse-glimmer-15-30b-20261222T014750Z | docs/logs/main/events/2026-12.jsonl:60 |
| 4 | 2026-12-22T01:47:50Z | main | `budget_honored` | `serve-muse-glimmer-15-30b` | budget_honored · floor_mib=23026 · arm_ceiling_mib=19954 · remaining_s=7200 · 창 시작 2026-12-22T01:47:50Z 후 0m00s | docs/logs/main/events/watchdog.jsonl:21 |
| 5 | 2026-12-22T01:47:51Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7199 · 창 시작 2026-12-22T01:47:50Z 후 0m01s | docs/logs/main/events/2026-12.jsonl:61 |
| 6 | 2026-12-22T01:47:51Z | main | `share_renew` | `muse-glimmer-15-30b` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:62 |
| 7 | 2026-12-22T01:51:35Z | main | `share_clear` | `muse-glimmer-15-30b` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:63 |
| 8 | 2026-12-22T01:51:35Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-muse-glimmer-15-30b 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-22T01:47:50Z 후 3m45s) | docs/logs/main/events/2026-12.jsonl:64 |
| 9 | 2026-12-22T01:51:35Z | main | `serve_stop` | — | serve_stop · model=Muse-Glimmer-1.5-30B · duration_s=225 · session=serve-muse-glimmer-15-30b-20261222T014750Z | docs/logs/main/events/2026-12.jsonl:65 |
| 10 | 2026-12-22T01:51:35Z | main | `budget_declare` | `serve-muse-glimmer-15-30b` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=23026 · weights_mib=0 · kv_mib=0 · overhead_mib=8192 · mem_total_mib=31218(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 2/13: budget_renew 1회 · 닫힘 budget_clear 2026-12-22T01:54:45Z(선언 후 3m10s) · measured_utc 2026-12-22T07:53:10Z 는 이 창 밖(다른 기동 · 측정 전) | docs/logs/main/events/2026-12.jsonl:66 |
| 11 | 2026-12-22T01:51:35Z | main | `share_declare` | `muse-glimmer-15-30b` | share_declare · weights_mib=0 · kv_mib=0 · mem_total_mib=31218 | docs/logs/main/events/2026-12.jsonl:67 |
| 12 | 2026-12-22T01:51:35Z | main | `serve_start` | — | serve_start · model=Muse-Glimmer-1.5-30B · tensor_parallel_size=1 · topology=single · session=serve-muse-glimmer-15-30b-20261222T015135Z | docs/logs/main/events/2026-12.jsonl:68 |
| 13 | 2026-12-22T01:51:37Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7198 · 창 시작 2026-12-22T01:51:35Z 후 0m02s | docs/logs/main/events/2026-12.jsonl:69 |
| 14 | 2026-12-22T01:51:37Z | main | `share_renew` | `muse-glimmer-15-30b` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:70 |
| 15 | 2026-12-22T01:54:45Z | main | `share_clear` | `muse-glimmer-15-30b` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:71 |
| 16 | 2026-12-22T01:54:45Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-muse-glimmer-15-30b 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-22T01:51:35Z 후 3m10s) | docs/logs/main/events/2026-12.jsonl:72 |
| 17 | 2026-12-22T01:54:45Z | main | `serve_stop` | — | serve_stop · model=Muse-Glimmer-1.5-30B · duration_s=190 · session=serve-muse-glimmer-15-30b-20261222T015135Z | docs/logs/main/events/2026-12.jsonl:73 |
| 18 | 2026-12-22T01:54:46Z | main | `budget_declare` | `serve-muse-glimmer-15-30b` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=23026 · weights_mib=0 · kv_mib=0 · overhead_mib=8192 · mem_total_mib=31218(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 3/13: budget_renew 1회 · 닫힘 budget_clear 2026-12-22T01:57:09Z(선언 후 2m23s) · measured_utc 2026-12-22T07:53:10Z 는 이 창 밖(다른 기동 · 측정 전) | docs/logs/main/events/2026-12.jsonl:74 |
| 19 | 2026-12-22T01:54:46Z | main | `share_declare` | `muse-glimmer-15-30b` | share_declare · weights_mib=0 · kv_mib=0 · mem_total_mib=31218 | docs/logs/main/events/2026-12.jsonl:75 |
| 20 | 2026-12-22T01:54:46Z | main | `serve_start` | — | serve_start · model=Muse-Glimmer-1.5-30B · tensor_parallel_size=1 · topology=single · session=serve-muse-glimmer-15-30b-20261222T015446Z | docs/logs/main/events/2026-12.jsonl:76 |
| 21 | 2026-12-22T01:54:47Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7199 · 창 시작 2026-12-22T01:54:46Z 후 0m01s | docs/logs/main/events/2026-12.jsonl:77 |
| 22 | 2026-12-22T01:54:47Z | main | `share_renew` | `muse-glimmer-15-30b` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:78 |
| 23 | 2026-12-22T01:57:09Z | main | `share_clear` | `muse-glimmer-15-30b` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:79 |
| 24 | 2026-12-22T01:57:09Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-muse-glimmer-15-30b 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-22T01:54:46Z 후 2m23s) | docs/logs/main/events/2026-12.jsonl:80 |
| 25 | 2026-12-22T01:57:09Z | main | `serve_stop` | — | serve_stop · model=Muse-Glimmer-1.5-30B · duration_s=143 · session=serve-muse-glimmer-15-30b-20261222T015446Z | docs/logs/main/events/2026-12.jsonl:81 |
| 26 | 2026-12-22T01:57:09Z | main | `budget_declare` | `serve-muse-glimmer-15-30b` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=23026 · weights_mib=0 · kv_mib=0 · overhead_mib=8192 · mem_total_mib=31218(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 4/13: budget_renew 1회 · 닫힘 budget_clear 2026-12-22T01:58:37Z(선언 후 1m28s) · measured_utc 2026-12-22T07:53:10Z 는 이 창 밖(다른 기동 · 측정 전) | docs/logs/main/events/2026-12.jsonl:82 |
| 27 | 2026-12-22T01:57:09Z | main | `share_declare` | `muse-glimmer-15-30b` | share_declare · weights_mib=0 · kv_mib=0 · mem_total_mib=31218 | docs/logs/main/events/2026-12.jsonl:83 |
| 28 | 2026-12-22T01:57:09Z | main | `serve_start` | — | serve_start · model=Muse-Glimmer-1.5-30B · tensor_parallel_size=1 · topology=single · session=serve-muse-glimmer-15-30b-20261222T015709Z | docs/logs/main/events/2026-12.jsonl:84 |
| 29 | 2026-12-22T01:57:11Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7198 · 창 시작 2026-12-22T01:57:09Z 후 0m02s | docs/logs/main/events/2026-12.jsonl:85 |
| 30 | 2026-12-22T01:57:11Z | main | `share_renew` | `muse-glimmer-15-30b` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:86 |
| 31 | 2026-12-22T01:58:37Z | main | `share_clear` | `muse-glimmer-15-30b` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:87 |
| 32 | 2026-12-22T01:58:37Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-muse-glimmer-15-30b 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-22T01:57:09Z 후 1m28s) | docs/logs/main/events/2026-12.jsonl:88 |
| 33 | 2026-12-22T01:58:37Z | main | `serve_stop` | — | serve_stop · model=Muse-Glimmer-1.5-30B · duration_s=88 · session=serve-muse-glimmer-15-30b-20261222T015709Z | docs/logs/main/events/2026-12.jsonl:89 |
| 34 | 2026-12-22T01:58:37Z | main | `budget_declare` | `serve-muse-glimmer-15-30b` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=23026 · weights_mib=0 · kv_mib=0 · overhead_mib=8192 · mem_total_mib=31218(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 5/13: budget_renew 1회 · 닫힘 budget_clear 2026-12-22T02:00:50Z(선언 후 2m13s) · measured_utc 2026-12-22T07:53:10Z 는 이 창 밖(다른 기동 · 측정 전) | docs/logs/main/events/2026-12.jsonl:90 |
| 35 | 2026-12-22T01:58:37Z | main | `share_declare` | `muse-glimmer-15-30b` | share_declare · weights_mib=0 · kv_mib=0 · mem_total_mib=31218 | docs/logs/main/events/2026-12.jsonl:91 |
| 36 | 2026-12-22T01:58:37Z | main | `serve_start` | — | serve_start · model=Muse-Glimmer-1.5-30B · tensor_parallel_size=1 · topology=single · session=serve-muse-glimmer-15-30b-20261222T015837Z | docs/logs/main/events/2026-12.jsonl:92 |
| 37 | 2026-12-22T01:58:37Z | main | `budget_none` | — | budget_none · arm_ceiling_mib=999999999 · 라벨 없음 → serve-muse-glimmer-15-30b 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-22T01:47:50Z 후 10m47s) | docs/logs/main/events/watchdog.jsonl:22 |
| 38 | 2026-12-22T01:58:38Z | main | `budget_honored` | `serve-muse-glimmer-15-30b` | budget_honored · floor_mib=23026 · arm_ceiling_mib=19954 · remaining_s=7199 · 창 시작 2026-12-22T01:58:38Z 후 0m00s | docs/logs/main/events/watchdog.jsonl:23 |
| 39 | 2026-12-22T01:58:39Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7198 · 창 시작 2026-12-22T01:58:37Z 후 0m02s | docs/logs/main/events/2026-12.jsonl:93 |
| 40 | 2026-12-22T01:58:39Z | main | `share_renew` | `muse-glimmer-15-30b` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:94 |
| 41 | 2026-12-22T02:00:50Z | main | `share_clear` | `muse-glimmer-15-30b` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:95 |
| 42 | 2026-12-22T02:00:50Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-muse-glimmer-15-30b 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-22T01:58:37Z 후 2m13s) | docs/logs/main/events/2026-12.jsonl:96 |
| 43 | 2026-12-22T02:00:50Z | main | `serve_stop` | — | serve_stop · model=Muse-Glimmer-1.5-30B · duration_s=133 · session=serve-muse-glimmer-15-30b-20261222T015837Z | docs/logs/main/events/2026-12.jsonl:97 |
| 44 | 2026-12-22T02:00:50Z | main | `budget_none` | — | budget_none · arm_ceiling_mib=999999999 · 라벨 없음 → serve-muse-glimmer-15-30b 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-22T01:58:38Z 후 2m12s) | docs/logs/main/events/watchdog.jsonl:24 |
| 45 | 2026-12-22T02:03:02Z | main | `budget_declare` | `serve-muse-glimmer-15-30b` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=23026 · weights_mib=0 · kv_mib=0 · overhead_mib=8192 · mem_total_mib=31218(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 6/13: budget_renew 1회 · 닫힘 budget_clear 2026-12-22T02:04:05Z(선언 후 1m03s) · measured_utc 2026-12-22T07:53:10Z 는 이 창 밖(다른 기동 · 측정 전) | docs/logs/main/events/2026-12.jsonl:103 |
| 46 | 2026-12-22T02:03:02Z | main | `share_declare` | `muse-glimmer-15-30b` | share_declare · weights_mib=0 · kv_mib=0 · mem_total_mib=31218 | docs/logs/main/events/2026-12.jsonl:104 |
| 47 | 2026-12-22T02:03:02Z | main | `serve_start` | — | serve_start · model=Muse-Glimmer-1.5-30B · tensor_parallel_size=1 · topology=single · session=serve-muse-glimmer-15-30b-20261222T020302Z | docs/logs/main/events/2026-12.jsonl:105 |
| 48 | 2026-12-22T02:03:02Z | main | `budget_honored` | `serve-muse-glimmer-15-30b` | budget_honored · floor_mib=23026 · arm_ceiling_mib=19954 · remaining_s=7200 · 창 시작 2026-12-22T02:03:02Z 후 0m00s | docs/logs/main/events/watchdog.jsonl:27 |
| 49 | 2026-12-22T02:03:03Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7199 · 창 시작 2026-12-22T02:03:02Z 후 0m01s | docs/logs/main/events/2026-12.jsonl:106 |
| 50 | 2026-12-22T02:03:03Z | main | `share_renew` | `muse-glimmer-15-30b` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:107 |
| 51 | 2026-12-22T02:04:05Z | main | `share_clear` | `muse-glimmer-15-30b` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:108 |
| 52 | 2026-12-22T02:04:05Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-muse-glimmer-15-30b 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-22T02:03:02Z 후 1m03s) | docs/logs/main/events/2026-12.jsonl:109 |
| 53 | 2026-12-22T02:04:05Z | main | `serve_stop` | — | serve_stop · model=Muse-Glimmer-1.5-30B · duration_s=63 · session=serve-muse-glimmer-15-30b-20261222T020302Z | docs/logs/main/events/2026-12.jsonl:110 |
| 54 | 2026-12-22T02:04:05Z | main | `budget_none` | — | budget_none · arm_ceiling_mib=999999999 · 라벨 없음 → serve-muse-glimmer-15-30b 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-22T02:03:02Z 후 1m03s) | docs/logs/main/events/watchdog.jsonl:28 |
| 55 | 2026-12-22T02:04:06Z | main | `budget_declare` | `serve-muse-glimmer-15-30b` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=23026 · weights_mib=0 · kv_mib=0 · overhead_mib=8192 · mem_total_mib=31218(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 7/13: budget_renew 1회 · 닫힘 budget_clear 2026-12-22T02:05:44Z(선언 후 1m38s) · measured_utc 2026-12-22T07:53:10Z 는 이 창 밖(다른 기동 · 측정 전) | docs/logs/main/events/2026-12.jsonl:111 |
| 56 | 2026-12-22T02:04:06Z | main | `share_declare` | `muse-glimmer-15-30b` | share_declare · weights_mib=0 · kv_mib=0 · mem_total_mib=31218 | docs/logs/main/events/2026-12.jsonl:112 |
| 57 | 2026-12-22T02:04:06Z | main | `serve_start` | — | serve_start · model=Muse-Glimmer-1.5-30B · tensor_parallel_size=1 · topology=single · session=serve-muse-glimmer-15-30b-20261222T020406Z | docs/logs/main/events/2026-12.jsonl:113 |
| 58 | 2026-12-22T02:04:06Z | main | `budget_honored` | `serve-muse-glimmer-15-30b` | budget_honored · floor_mib=23026 · arm_ceiling_mib=19954 · remaining_s=7200 · 창 시작 2026-12-22T02:04:06Z 후 0m00s | docs/logs/main/events/watchdog.jsonl:29 |
| 59 | 2026-12-22T02:04:07Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7199 · 창 시작 2026-12-22T02:04:06Z 후 0m01s | docs/logs/main/events/2026-12.jsonl:114 |
| 60 | 2026-12-22T02:04:07Z | main | `share_renew` | `muse-glimmer-15-30b` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:115 |
| 61 | 2026-12-22T02:05:44Z | main | `share_clear` | `muse-glimmer-15-30b` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:116 |
| 62 | 2026-12-22T02:05:44Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-muse-glimmer-15-30b 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-22T02:04:06Z 후 1m38s) | docs/logs/main/events/2026-12.jsonl:117 |
| 63 | 2026-12-22T02:05:44Z | main | `serve_stop` | — | serve_stop · model=Muse-Glimmer-1.5-30B · duration_s=98 · session=serve-muse-glimmer-15-30b-20261222T020406Z | docs/logs/main/events/2026-12.jsonl:118 |
| 64 | 2026-12-22T02:05:44Z | main | `budget_declare` | `serve-muse-glimmer-15-30b` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=23026 · weights_mib=0 · kv_mib=0 · overhead_mib=8192 · mem_total_mib=31218(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 8/13: budget_renew 17회 · 닫힘 budget_clear 2026-12-22T02:38:01Z(선언 후 32m17s) · measured_utc 2026-12-22T07:53:10Z 는 이 창 밖(다른 기동 · 측정 전) | docs/logs/main/events/2026-12.jsonl:119 |
| 65 | 2026-12-22T02:05:44Z | main | `share_declare` | `muse-glimmer-15-30b` | share_declare · weights_mib=0 · kv_mib=0 · mem_total_mib=31218 | docs/logs/main/events/2026-12.jsonl:120 |
| 66 | 2026-12-22T02:05:44Z | main | `serve_start` | — | serve_start · model=Muse-Glimmer-1.5-30B · tensor_parallel_size=1 · topology=single · session=serve-muse-glimmer-15-30b-20261222T020544Z | docs/logs/main/events/2026-12.jsonl:121 |
| 67 | 2026-12-22T02:05:46Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7198 · 창 시작 2026-12-22T02:05:44Z 후 0m02s | docs/logs/main/events/2026-12.jsonl:122 |
| 68 | 2026-12-22T02:05:46Z | main | `share_renew` | `muse-glimmer-15-30b` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:123 |
| 69 | 2026-12-22T02:06:45Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7141 · 창 시작 2026-12-22T02:05:44Z 후 1m01s | docs/logs/main/events/2026-12.jsonl:124 |
| 70 | 2026-12-22T02:08:26Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7099 · 창 시작 2026-12-22T02:05:44Z 후 2m42s | docs/logs/main/events/2026-12.jsonl:125 |
| 71 | 2026-12-22T02:10:01Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7105 · 창 시작 2026-12-22T02:05:44Z 후 4m17s | docs/logs/main/events/2026-12.jsonl:126 |
| 72 | 2026-12-22T02:11:35Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7106 · 창 시작 2026-12-22T02:05:44Z 후 5m51s | docs/logs/main/events/2026-12.jsonl:127 |
| 73 | 2026-12-22T02:12:27Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7148 · 창 시작 2026-12-22T02:05:44Z 후 6m43s | docs/logs/main/events/2026-12.jsonl:128 |
| 74 | 2026-12-22T02:13:19Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7148 · 창 시작 2026-12-22T02:05:44Z 후 7m35s | docs/logs/main/events/2026-12.jsonl:129 |
| 75 | 2026-12-22T02:14:12Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7147 · 창 시작 2026-12-22T02:05:44Z 후 8m28s | docs/logs/main/events/2026-12.jsonl:130 |
| 76 | 2026-12-22T02:14:45Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7167 · 창 시작 2026-12-22T02:05:44Z 후 9m01s | docs/logs/main/events/2026-12.jsonl:131 |
| 77 | 2026-12-22T02:15:19Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7166 · 창 시작 2026-12-22T02:05:44Z 후 9m35s | docs/logs/main/events/2026-12.jsonl:132 |
| 78 | 2026-12-22T02:15:53Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7166 · 창 시작 2026-12-22T02:05:44Z 후 10m09s | docs/logs/main/events/2026-12.jsonl:133 |
| 79 | 2026-12-22T02:16:17Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7176 · 창 시작 2026-12-22T02:05:44Z 후 10m33s | docs/logs/main/events/2026-12.jsonl:134 |
| 80 | 2026-12-22T02:16:42Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7175 · 창 시작 2026-12-22T02:05:44Z 후 10m58s | docs/logs/main/events/2026-12.jsonl:135 |
| 81 | 2026-12-22T02:17:06Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7176 · 창 시작 2026-12-22T02:05:44Z 후 11m22s | docs/logs/main/events/2026-12.jsonl:136 |
| 82 | 2026-12-22T02:17:26Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7180 · 창 시작 2026-12-22T02:05:44Z 후 11m42s | docs/logs/main/events/2026-12.jsonl:137 |
| 83 | 2026-12-22T02:17:46Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7180 · 창 시작 2026-12-22T02:05:44Z 후 12m02s | docs/logs/main/events/2026-12.jsonl:138 |
| 84 | 2026-12-22T02:18:06Z | 미관측 | `measurement` | `measurement (budget window recorded)` | 같은 셀의 다른 측정(측정 노드 축 main) · 시각 = 측정 조립(sweep generated_utc = 인증서 measured_utc · 시작 시각 미기록) · 이 발행의 측정 2026-12-22T07:53:10Z 전 · 출력 평면에 보존된 같은 셀의 다른 측정 · 원장: 이 셀 선언 창 안: serve-muse-glimmer-15-30b 2026-12-22T02:05:44Z~2026-12-22T02:38:01Z (docs/logs/main/events/2026-12.jsonl:119) · serve-muse-glimmer-15-30b 2026-12-22T02:04:06Z~2026-12-22T02:38:01Z (docs/logs/main/events/watchdog.jsonl:29) · 직전 예산 행 budget_renew(serve-muse-glimmer-15-30b) 2026-12-22T02:17:46Z(docs/logs/main/events/2026-12.jsonl:138) · 직후 예산 행 budget_renew(serve-muse-glimmer-15-30b) 2026-12-22T02:35:46Z(docs/logs/main/events/2026-12.jsonl:139) | output/single/benchlog/sweep_muse-glimmer-15-30b_A_gpu_locked/sweep_index.json:4 |
| 85 | 2026-12-22T02:35:46Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=6120 · 창 시작 2026-12-22T02:05:44Z 후 30m02s | docs/logs/main/events/2026-12.jsonl:139 |
| 86 | 2026-12-22T02:35:46Z | main | `share_renew` | `muse-glimmer-15-30b` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:140 |
| 87 | 2026-12-22T02:38:01Z | main | `share_clear` | `muse-glimmer-15-30b` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:141 |
| 88 | 2026-12-22T02:38:01Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-muse-glimmer-15-30b 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-22T02:05:44Z 후 32m17s) | docs/logs/main/events/2026-12.jsonl:142 |
| 89 | 2026-12-22T02:38:01Z | main | `serve_stop` | — | serve_stop · model=Muse-Glimmer-1.5-30B · duration_s=1937 · session=serve-muse-glimmer-15-30b-20261222T020544Z | docs/logs/main/events/2026-12.jsonl:143 |
| 90 | 2026-12-22T02:38:01Z | main | `budget_declare` | `serve-muse-glimmer-15-30b-dflash2` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=23026 · weights_mib=0 · kv_mib=0 · overhead_mib=8192 · mem_total_mib=31218(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 라벨 다름: `serve-muse-glimmer-15-30b-dflash2` — 같은 노드 · 이 셀 라벨(`muse-glimmer-15-30b`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) · budget_renew 1회 · 닫힘 budget_clear 2026-12-22T02:44:48Z(선언 후 6m47s) · measured_utc 2026-12-22T07:53:10Z 는 이 창 밖(측정 전) | docs/logs/main/events/2026-12.jsonl:144 |
| 91 | 2026-12-22T02:38:03Z | main | `budget_renew` | `serve-muse-glimmer-15-30b-dflash2` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7198 · 창 시작 2026-12-22T02:38:01Z 후 0m02s · 라벨 다름: `serve-muse-glimmer-15-30b-dflash2` — 같은 노드 · 이 셀 라벨(`muse-glimmer-15-30b`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/2026-12.jsonl:147 |
| 92 | 2026-12-22T02:44:48Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-muse-glimmer-15-30b-dflash2 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-22T02:38:01Z 후 6m47s) · 라벨 다름: `serve-muse-glimmer-15-30b-dflash2` — 같은 노드 · 이 셀 라벨(`muse-glimmer-15-30b`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/2026-12.jsonl:150 |
| 93 | 2026-12-22T02:44:48Z | main | `budget_declare` | `serve-muse-glimmer-15-30b` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=23026 · weights_mib=0 · kv_mib=0 · overhead_mib=8192 · mem_total_mib=31218(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 9/13: budget_renew 1회 · 닫힘 budget_clear 2026-12-22T02:47:35Z(선언 후 2m47s) · measured_utc 2026-12-22T07:53:10Z 는 이 창 밖(다른 기동 · 측정 전) | docs/logs/main/events/2026-12.jsonl:152 |
| 94 | 2026-12-22T02:44:48Z | main | `share_declare` | `muse-glimmer-15-30b` | share_declare · weights_mib=0 · kv_mib=0 · mem_total_mib=31218 | docs/logs/main/events/2026-12.jsonl:153 |
| 95 | 2026-12-22T02:44:48Z | main | `serve_start` | — | serve_start · model=Muse-Glimmer-1.5-30B · tensor_parallel_size=1 · topology=single · session=serve-muse-glimmer-15-30b-20261222T024448Z | docs/logs/main/events/2026-12.jsonl:154 |
| 96 | 2026-12-22T02:44:50Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7198 · 창 시작 2026-12-22T02:44:48Z 후 0m02s | docs/logs/main/events/2026-12.jsonl:155 |
| 97 | 2026-12-22T02:44:50Z | main | `share_renew` | `muse-glimmer-15-30b` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:156 |
| 98 | 2026-12-22T02:47:35Z | main | `share_clear` | `muse-glimmer-15-30b` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:157 |
| 99 | 2026-12-22T02:47:35Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-muse-glimmer-15-30b 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-22T02:44:48Z 후 2m47s) | docs/logs/main/events/2026-12.jsonl:158 |
| 100 | 2026-12-22T02:47:35Z | main | `serve_stop` | — | serve_stop · model=Muse-Glimmer-1.5-30B · duration_s=167 · session=serve-muse-glimmer-15-30b-20261222T024448Z | docs/logs/main/events/2026-12.jsonl:159 |
| 101 | 2026-12-22T06:54:55Z | main | `budget_declare` | `serve-muse-glimmer-15-30b` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=23026 · weights_mib=0 · kv_mib=0 · overhead_mib=8192 · mem_total_mib=31218(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 10/13: budget_renew 1회 · 닫힘 budget_clear 2026-12-22T07:12:23Z(선언 후 17m28s) · measured_utc 2026-12-22T07:53:10Z 는 이 창 밖(다른 기동 · 측정 전) | docs/logs/main/events/2026-12.jsonl:163 |
| 102 | 2026-12-22T06:54:55Z | main | `share_declare` | `muse-glimmer-15-30b` | share_declare · weights_mib=0 · kv_mib=0 · mem_total_mib=31218 | docs/logs/main/events/2026-12.jsonl:164 |
| 103 | 2026-12-22T06:54:55Z | main | `serve_start` | — | serve_start · model=Muse-Glimmer-1.5-30B · tensor_parallel_size=1 · topology=single · session=serve-muse-glimmer-15-30b-20261222T065455Z | docs/logs/main/events/2026-12.jsonl:165 |
| 104 | 2026-12-22T06:54:55Z | main | `budget_honored` | `serve-muse-glimmer-15-30b` | budget_honored · floor_mib=23026 · arm_ceiling_mib=19954 · remaining_s=7200 · 창 시작 2026-12-22T06:54:55Z 후 0m00s | docs/logs/main/events/watchdog.jsonl:37 |
| 105 | 2026-12-22T06:54:57Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7198 · 창 시작 2026-12-22T06:54:55Z 후 0m02s | docs/logs/main/events/2026-12.jsonl:166 |
| 106 | 2026-12-22T06:54:57Z | main | `share_renew` | `muse-glimmer-15-30b` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:167 |
| 107 | 2026-12-22T07:12:23Z | main | `share_clear` | `muse-glimmer-15-30b` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:171 |
| 108 | 2026-12-22T07:12:23Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-muse-glimmer-15-30b 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-22T06:54:55Z 후 17m28s) | docs/logs/main/events/2026-12.jsonl:172 |
| 109 | 2026-12-22T07:12:23Z | main | `serve_stop` | — | serve_stop · model=Muse-Glimmer-1.5-30B · duration_s=1048 · session=serve-muse-glimmer-15-30b-20261222T065455Z | docs/logs/main/events/2026-12.jsonl:173 |
| 110 | 2026-12-22T07:12:23Z | main | `budget_declare` | `serve-muse-glimmer-15-30b` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=23026 · weights_mib=0 · kv_mib=0 · overhead_mib=8192 · mem_total_mib=31218(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 11/13: budget_renew 1회 · 닫힘 budget_clear 2026-12-22T07:13:39Z(선언 후 1m16s) · measured_utc 2026-12-22T07:53:10Z 는 이 창 밖(다른 기동 · 측정 전) | docs/logs/main/events/2026-12.jsonl:174 |
| 111 | 2026-12-22T07:12:23Z | main | `share_declare` | `muse-glimmer-15-30b` | share_declare · weights_mib=0 · kv_mib=0 · mem_total_mib=31218 | docs/logs/main/events/2026-12.jsonl:175 |
| 112 | 2026-12-22T07:12:23Z | main | `serve_start` | — | serve_start · model=Muse-Glimmer-1.5-30B · tensor_parallel_size=1 · topology=single · session=serve-muse-glimmer-15-30b-20261222T071223Z | docs/logs/main/events/2026-12.jsonl:176 |
| 113 | 2026-12-22T07:12:25Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7198 · 창 시작 2026-12-22T07:12:23Z 후 0m02s | docs/logs/main/events/2026-12.jsonl:177 |
| 114 | 2026-12-22T07:12:25Z | main | `share_renew` | `muse-glimmer-15-30b` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:178 |
| 115 | 2026-12-22T07:13:39Z | main | `share_clear` | `muse-glimmer-15-30b` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:179 |
| 116 | 2026-12-22T07:13:39Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-muse-glimmer-15-30b 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-22T07:12:23Z 후 1m16s) | docs/logs/main/events/2026-12.jsonl:180 |
| 117 | 2026-12-22T07:13:39Z | main | `serve_stop` | — | serve_stop · model=Muse-Glimmer-1.5-30B · duration_s=76 · session=serve-muse-glimmer-15-30b-20261222T071223Z | docs/logs/main/events/2026-12.jsonl:181 |
| 118 | 2026-12-22T07:13:40Z | main | `budget_declare` | `serve-muse-glimmer-15-30b` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=23026 · weights_mib=0 · kv_mib=0 · overhead_mib=8192 · mem_total_mib=31218(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 12/13: budget_renew 1회 · 닫힘 budget_clear 2026-12-22T07:15:02Z(선언 후 1m22s) · measured_utc 2026-12-22T07:53:10Z 는 이 창 밖(다른 기동 · 측정 전) | docs/logs/main/events/2026-12.jsonl:182 |
| 119 | 2026-12-22T07:13:40Z | main | `share_declare` | `muse-glimmer-15-30b` | share_declare · weights_mib=0 · kv_mib=0 · mem_total_mib=31218 | docs/logs/main/events/2026-12.jsonl:183 |
| 120 | 2026-12-22T07:13:40Z | main | `serve_start` | — | serve_start · model=Muse-Glimmer-1.5-30B · tensor_parallel_size=1 · topology=single · session=serve-muse-glimmer-15-30b-20261222T071340Z | docs/logs/main/events/2026-12.jsonl:184 |
| 121 | 2026-12-22T07:13:40Z | main | `budget_none` | — | budget_none · arm_ceiling_mib=999999999 · 라벨 없음 → serve-muse-glimmer-15-30b 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-22T06:54:55Z 후 18m45s) | docs/logs/main/events/watchdog.jsonl:38 |
| 122 | 2026-12-22T07:13:41Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7199 · 창 시작 2026-12-22T07:13:40Z 후 0m01s | docs/logs/main/events/2026-12.jsonl:185 |
| 123 | 2026-12-22T07:13:41Z | main | `share_renew` | `muse-glimmer-15-30b` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:186 |
| 124 | 2026-12-22T07:13:41Z | main | `budget_honored` | `serve-muse-glimmer-15-30b` | budget_honored · floor_mib=23026 · arm_ceiling_mib=19954 · remaining_s=7199 · 창 시작 2026-12-22T07:13:41Z 후 0m00s | docs/logs/main/events/watchdog.jsonl:39 |
| 125 | 2026-12-22T07:15:02Z | main | `share_clear` | `muse-glimmer-15-30b` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:187 |
| 126 | 2026-12-22T07:15:02Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-muse-glimmer-15-30b 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-22T07:13:40Z 후 1m22s) | docs/logs/main/events/2026-12.jsonl:188 |
| 127 | 2026-12-22T07:15:02Z | main | `serve_stop` | — | serve_stop · model=Muse-Glimmer-1.5-30B · duration_s=82 · session=serve-muse-glimmer-15-30b-20261222T071340Z | docs/logs/main/events/2026-12.jsonl:189 |
| 128 | 2026-12-22T07:15:02Z | main | `budget_none` | — | budget_none · arm_ceiling_mib=999999999 · 라벨 없음 → serve-muse-glimmer-15-30b 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-22T07:13:41Z 후 1m21s) | docs/logs/main/events/watchdog.jsonl:40 |
| 129 | 2026-12-22T07:40:50Z | main | `budget_declare` | `serve-muse-glimmer-15-30b` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=23026 · weights_mib=0 · kv_mib=0 · overhead_mib=8192 · mem_total_mib=31218(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 13/13: budget_renew 16회 · 닫힘 budget_clear 2026-12-22T07:53:36Z(선언 후 12m46s) · measured_utc 2026-12-22T07:53:10Z 가 이 창 안(이 측정의 기동) | docs/logs/main/events/2026-12.jsonl:190 |
| 130 | 2026-12-22T07:40:50Z | main | `share_declare` | `muse-glimmer-15-30b` | share_declare · weights_mib=0 · kv_mib=0 · mem_total_mib=31218 | docs/logs/main/events/2026-12.jsonl:191 |
| 131 | 2026-12-22T07:40:50Z | main | `serve_start` | — | serve_start · model=Muse-Glimmer-1.5-30B · tensor_parallel_size=1 · topology=single · session=serve-muse-glimmer-15-30b-20261222T074050Z | docs/logs/main/events/2026-12.jsonl:192 |
| 132 | 2026-12-22T07:40:50Z | main | `budget_honored` | `serve-muse-glimmer-15-30b` | budget_honored · floor_mib=23026 · arm_ceiling_mib=19954 · remaining_s=7200 · 창 시작 2026-12-22T07:40:50Z 후 0m00s | docs/logs/main/events/watchdog.jsonl:41 |
| 133 | 2026-12-22T07:40:52Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7198 · 창 시작 2026-12-22T07:40:50Z 후 0m02s | docs/logs/main/events/2026-12.jsonl:193 |
| 134 | 2026-12-22T07:40:52Z | main | `share_renew` | `muse-glimmer-15-30b` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:194 |
| 135 | 2026-12-22T07:41:00Z | main | `engine_log_window_start` | — | 캡처된 엔진 로그의 첫 시각(꼬리 캡처일 수 있다 — 엔진 시작 시각이 아닐 수 있다) · 선언 2026-12-22T07:40:50Z 후 0m10s · 시계: 컨테이너 시각을 UTC 로 읽어 측정 창 [2026-12-22T07:40:50Z, 2026-12-22T07:53:36Z] 안에 드는 것을 확인 | output/single/benchlog/sweep_muse-glimmer-15-30b/lite_engine_muse-glimmer-15-30b.log:34 |
| 136 | 2026-12-22T07:41:11Z | main | `engine_prefetch_disabled` | — | 가중치 auto-prefetch 꺼짐 줄 ×1 — filesystem EXT4(vLLM 로그 문구) | output/single/benchlog/sweep_muse-glimmer-15-30b/lite_engine_muse-glimmer-15-30b.log:62 |
| 137 | 2026-12-22T07:41:14Z | main | `engine_weights_loaded` | — | 가중치 적재 완료 줄 ×1(rank·단계별) · 최장 3.07s · 이 행 = 마지막 줄 | output/single/benchlog/sweep_muse-glimmer-15-30b/lite_engine_muse-glimmer-15-30b.log:71 |
| 138 | 2026-12-22T07:41:14Z | main | `engine_model_loaded` | — | 모델 적재 완료 줄 ×1(rank 별) · 마지막 줄 15.07 GiB · 4.6s | output/single/benchlog/sweep_muse-glimmer-15-30b/lite_engine_muse-glimmer-15-30b.log:78 |
| 139 | 2026-12-22T07:41:16Z | main | `engine_kv_cache_sized` | — | GPU KV cache 212,270 tokens · 요청당 131,072 tokens 기준 최대 동시성 1.62x | output/single/benchlog/sweep_muse-glimmer-15-30b/lite_engine_muse-glimmer-15-30b.log:87 |
| 140 | 2026-12-22T07:41:17Z | main | `engine_init_done` | — | 엔진 초기화(profile·KV 할당·warmup) 3.10s | output/single/benchlog/sweep_muse-glimmer-15-30b/lite_engine_muse-glimmer-15-30b.log:96 |
| 141 | 2026-12-22T07:41:20Z | main | `server_starting` | — | API 서버 기동 — 이 측정 창 선언 2026-12-22T07:40:50Z 후 0m30s · 캡처 로그 첫 시각 2026-12-22T07:41:00Z 후 0m20s | output/single/benchlog/sweep_muse-glimmer-15-30b/lite_engine_muse-glimmer-15-30b.log:106 |
| 142 | 2026-12-22T07:41:53Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7139 · 창 시작 2026-12-22T07:40:50Z 후 1m03s | docs/logs/main/events/2026-12.jsonl:195 |
| 143 | 2026-12-22T07:43:32Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7101 · 창 시작 2026-12-22T07:40:50Z 후 2m42s | docs/logs/main/events/2026-12.jsonl:196 |
| 144 | 2026-12-22T07:45:06Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7106 · 창 시작 2026-12-22T07:40:50Z 후 4m16s | docs/logs/main/events/2026-12.jsonl:197 |
| 145 | 2026-12-22T07:46:40Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7106 · 창 시작 2026-12-22T07:40:50Z 후 5m50s | docs/logs/main/events/2026-12.jsonl:198 |
| 146 | 2026-12-22T07:47:32Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7148 · 창 시작 2026-12-22T07:40:50Z 후 6m42s | docs/logs/main/events/2026-12.jsonl:199 |
| 147 | 2026-12-22T07:48:24Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7148 · 창 시작 2026-12-22T07:40:50Z 후 7m34s | docs/logs/main/events/2026-12.jsonl:200 |
| 148 | 2026-12-22T07:49:16Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7148 · 창 시작 2026-12-22T07:40:50Z 후 8m26s | docs/logs/main/events/2026-12.jsonl:201 |
| 149 | 2026-12-22T07:49:49Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7167 · 창 시작 2026-12-22T07:40:50Z 후 8m59s | docs/logs/main/events/2026-12.jsonl:202 |
| 150 | 2026-12-22T07:50:23Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7166 · 창 시작 2026-12-22T07:40:50Z 후 9m33s | docs/logs/main/events/2026-12.jsonl:203 |
| 151 | 2026-12-22T07:50:57Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7166 · 창 시작 2026-12-22T07:40:50Z 후 10m07s | docs/logs/main/events/2026-12.jsonl:204 |
| 152 | 2026-12-22T07:51:21Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7176 · 창 시작 2026-12-22T07:40:50Z 후 10m31s | docs/logs/main/events/2026-12.jsonl:205 |
| 153 | 2026-12-22T07:51:46Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7175 · 창 시작 2026-12-22T07:40:50Z 후 10m56s | docs/logs/main/events/2026-12.jsonl:206 |
| 154 | 2026-12-22T07:52:10Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7176 · 창 시작 2026-12-22T07:40:50Z 후 11m20s | docs/logs/main/events/2026-12.jsonl:207 |
| 155 | 2026-12-22T07:52:30Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7180 · 창 시작 2026-12-22T07:40:50Z 후 11m40s | docs/logs/main/events/2026-12.jsonl:208 |
| 156 | 2026-12-22T07:52:50Z | main | `budget_renew` | `serve-muse-glimmer-15-30b` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7180 · 창 시작 2026-12-22T07:40:50Z 후 12m00s | docs/logs/main/events/2026-12.jsonl:209 |
| 157 | 2026-12-22T07:53:36Z | main | `share_clear` | `muse-glimmer-15-30b` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:210 |
| 158 | 2026-12-22T07:53:36Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-muse-glimmer-15-30b 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-22T07:40:50Z 후 12m46s) | docs/logs/main/events/2026-12.jsonl:211 |
| 159 | 2026-12-22T07:53:36Z | main | `serve_stop` | — | serve_stop · model=Muse-Glimmer-1.5-30B · duration_s=766 · session=serve-muse-glimmer-15-30b-20261222T074050Z | docs/logs/main/events/2026-12.jsonl:212 |
| 160 | 2026-12-22T07:53:37Z | main | `budget_none` | — | budget_none · arm_ceiling_mib=999999999 · 라벨 없음 → serve-muse-glimmer-15-30b 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-22T07:40:50Z 후 12m47s) | docs/logs/main/events/watchdog.jsonl:42 |

**기동 시도**(예산 선언 `budget_declare` 마다 한 시도 · 같은 노드의 이어지는 행과 선언 없는 노드(엔진 로그)의 그 시각 행을 묶었다 · 사살 · 트립 · 거부는 닫힘과 따로 센다 · `measurement` 행은 측정 기록이라 시도로 세지 않는다(위 표에만) — 해석은 저작자 몫)

| 시도 | 노드 | label | 선언(UTC) | 갱신(renew) | 사살 · 트립 · 거부 | 닫힘 | 그 밖 행 |
|---|---|---|---|---|---|---|---|
| 1 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T01:47:50Z | 1회 · 첫 2026-12-22T01:47:51Z | 없음 | `budget_clear` 2026-12-22T01:51:35Z | 6 |
| 2 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T01:51:35Z | 1회 · 첫 2026-12-22T01:51:37Z | 없음 | `budget_clear` 2026-12-22T01:54:45Z | 5 |
| 3 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T01:54:46Z | 1회 · 첫 2026-12-22T01:54:47Z | 없음 | `budget_clear` 2026-12-22T01:57:09Z | 5 |
| 4 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T01:57:09Z | 1회 · 첫 2026-12-22T01:57:11Z | 없음 | `budget_clear` 2026-12-22T01:58:37Z | 5 |
| 5 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T01:58:37Z | 1회 · 첫 2026-12-22T01:58:39Z | 없음 | `budget_clear` 2026-12-22T02:00:50Z | 8 |
| 6 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T02:03:02Z | 1회 · 첫 2026-12-22T02:03:03Z | 없음 | `budget_clear` 2026-12-22T02:04:05Z | 7 |
| 7 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T02:04:06Z | 1회 · 첫 2026-12-22T02:04:07Z | 없음 | `budget_clear` 2026-12-22T02:05:44Z | 6 |
| 8 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T02:05:44Z | 17회 · 첫 2026-12-22T02:05:46Z | 없음 | `budget_clear` 2026-12-22T02:38:01Z | 6 |
| 9 | main | `serve-muse-glimmer-15-30b-dflash2`(라벨 다름 — 같은 노드 · 이 셀 라벨 아님) | 2026-12-22T02:38:01Z | 1회 · 첫 2026-12-22T02:38:03Z | 없음 | `budget_clear` 2026-12-22T02:44:48Z | 0 |
| 10 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T02:44:48Z | 1회 · 첫 2026-12-22T02:44:50Z | 없음 | `budget_clear` 2026-12-22T02:47:35Z | 5 |
| 11 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T06:54:55Z | 1회 · 첫 2026-12-22T06:54:57Z | 없음 | `budget_clear` 2026-12-22T07:12:23Z | 6 |
| 12 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T07:12:23Z | 1회 · 첫 2026-12-22T07:12:25Z | 없음 | `budget_clear` 2026-12-22T07:13:39Z | 5 |
| 13 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T07:13:40Z | 1회 · 첫 2026-12-22T07:13:41Z | 없음 | `budget_clear` 2026-12-22T07:15:02Z | 8 |
| 14 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T07:40:50Z | 16회 · 첫 2026-12-22T07:40:52Z | 없음 | `budget_clear` 2026-12-22T07:53:36Z | 14 |
<!-- /FACT:event_timeline -->

<!-- FACT:measurement_env -->
_측정 실행의 env 관측 없음 — 측정 엔진 로그에서 env echo 줄(`<KEY> set by environment to <VALUE>` 등)을 찾지 못했다(evidence.measurement_env_observed · 부재 ≠ 미설정)._
<!-- /FACT:measurement_env -->

> 이 절이 답하는 질문: 수신자가 이 zip 만으로 이 셀을 다시 띄우려면 어떤 순서로 무엇을 하고, 각 단계의 성공을 무엇으로 판정하며, 얼마나 기다려야 하는가?

**(a) 사전 준비** — 가중치 `meta-models/Muse-Glimmer-1.5-30B-NVFP4`(17.40 GB · 리비전 `10be8b0abc62ea899ac715f7d9ad29517b203604` · plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §2. 확인한 사실)를 `<manifest.nas_model_path>/meta-models/Muse-Glimmer-1.5-30B-NVFP4` 에 두고, compose 가 `NAS_MODEL_PATH` 를 컨테이너 `/app/models` 로 마운트한다(`.env.template` · `docker-compose.yaml`). 단일 노드라 노드 간 스테이징은 없다. 필수 env 의 자리는 셀 env `.env.muse-glimmer-15-30b`(`CONFIG_FILE` · `IMAGE_TAG` · `SERVING_MODEL_NAME` · `SERVING_PORT`)와 프로젝트 `.env`(마운트 경로)다. 측정 실행의 env echo 는 관측되지 않았다(위 표 · 부재 ≠ 미설정). 런타임 패치 `muse-glimmer-15-30b_patch.py` 와 `arm_patch.sh` 는 `configs/` 에 둔다.
**(b) 빌드** — 메인 노드 하나에서 위 표의 build 명령(`Dockerfile` · `VLLM_VERSION=0.35.0` · `RAY_REQUIREMENT=ray==2.48.0` · `VLLM_MANYLINUX=manylinux_2_28`)으로 만든다. 표의 층 창 1분 32초는 빌드 소요가 아니다(캐시 재사용 층 포함). 이 캠페인은 기존 이미지를 썼고 빌드 소요를 기록하지 않았다.
**(c) 기동과 판정** — `single_serve_up.sh muse-glimmer-15-30b` 로 기동한다. 측정 기동은 세션 시작부터 첫 측정까지 34초 이내(상한)였고, 그중 가중치 로드는 15.07 GiB · 4.64초였다(엔진 로그 `output/single/benchlog/sweep_muse-glimmer-15-30b/lite_engine_head_muse-glimmer-15-30b.log` L78 · 실측). 판정은 health 200 + 추론 1회와 로그 서명 `[arm_patch] runtime patch armed`(L29) · `[muse_glimmer_patch] applied`(L43·L56)다. 원장에는 이 셀 라벨의 기동이 13회, 자매 셀 라벨이 1회 있다(위 시도 표 14행). 계보는 이를 A 튜닝·트라이얼·cold 재기동 비교·full 벤치 기동으로 쓴다고 적었지만, 행마다 어느 측정인지는 기록하지 않았다. B 냉부팅(06:49:08 UTC · testlog_26122216_뮤즈글리머15_B언락 §환경) 뒤의 시도 11~13 은 B 의 cold 재기동 비교 3회와 수가 맞는다(시각 대응은 추론). 마지막 시도 14 가 이 측정이다(갱신 16회 · 사살·트립 없음).
**(d) 호스트 메모리 예산** — 원장 선언(선언값)은 floor_mib 23026 · overhead_mib 8192 · weights_mib 0 · kv_mib 0 이고, mem_total_mib 31218 은 러너가 잰 실측이다. 계획 산식은 가중치 16596 + 기동 여유 8192 + 밴드 4096 = 28884 MiB 였다(plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §9. 위험). 엔진 실측 로드는 VRAM 15.07 GiB 이고 기동이 끝난 뒤 lite 측정 시점의 호스트 RAM 점유는 5.6 GiB(18%)였다(기동 피크 아님)(bench_report_26122216_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0 §lite 지표). 8192 는 가설값으로 남아 있다(testlog_26122216_뮤즈글리머15_B언락 §한계).
**(e) 측정 명령** — 위 표의 bench 단계 명령은 bench JSON 에서 재구성한 것이지 실행 원문이 아니다. 스윕 레그는 GuideLLM 0.8.1 이다(03 §3.3·§3.4).
**(f) 엔진이 고른 경로** — attention 은 설정으로 `TRITON_ATTN` 을 명시했다. CUDA graph 는 PIECEWISE 7개와 FULL 5개를 캡처했다(L92·L93 · eager 아님). 단일 GPU 라 NCCL·분산 경로는 없다. 이 측정의 기동 로그(lite_engine_head)에는 `WARNING` 수준 줄이 7개 있다. 내용은 Marlin NVFP4 커널 안내(L58), 'GPU 에 FP4 네이티브 지원이 없어 weight-only FP4 로 돈다'(L72), reasoning token ID 자동 초기화 실패(L47·L98), generation_config 가 기본 샘플링을 덮음(L104), chat template 의 system 순서(L105), 추론 중 Triton `kernel_unified_attention` JIT 컴파일 지연(L154)이다. 기동과 측정을 막은 것은 없지만, 마지막 줄은 첫 요청들의 지연 스파이크 원인이 될 수 있다. 오류 0 · torch 경고 4줄은 B 정확성 시험 세션의 엔진 로그 기록이다(testlog_26122216_뮤즈글리머15_B언락 §H4 정확성).

## 1.5 서브 레시피 해설
<!-- FACT:sub_recipe -->
해당 없음 — single 토폴로지(서브 노드 · Ray worker 없음).
<!-- /FACT:sub_recipe -->

<!-- FACT:measurement_env_nodes -->
해당 없음 — single 토폴로지의 단일 측정 노드에는 노드 간 비교 대상이 없다.
<!-- /FACT:measurement_env_nodes -->

> 해당 없음 — 이 절의 조건 `topology=multi` 이 이 셀에서 성립하지 않는다(`topology=single`).

## 1.6 재현 절차에서 사람이 할 기동 전 준비
> 1.4 의 명령을 치기 **전에** 사람이 손으로 해야 하는 것이다. 가중치 획득 · 스테이징 생성 · 네트워크가 필요한 단계. 에이전트가 대신 할 수 없는 자리(다운로드 승인 · 물리 경로 · 외부 계정)가 여기 모인다.

> 이 절이 답하는 질문: 이 셀을 기동하기 전에 사람이 준비해야 하는 것은 무엇이며, 각각을 어떤 명령으로 만들고, 그 절차의 출처는 어디인가?

### 가중치 획득
- 체크포인트 `meta-models/Muse-Glimmer-1.5-30B-NVFP4` · 리비전 `10be8b0abc62ea899ac715f7d9ad29517b203604` · 17.40 GB · 공개 · Apache-2.0(plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §2. 확인한 사실). 획득 모드는 특정 경로 저장 + 마운트다(`<manifest.nas_model_path>` 아래 · 계획 단계 P1 · **다운로드는 사람 승인 게이트** · plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §7. 단계와 게이트). 받은 뒤 SHA-256 대조를 통과했다(testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §환경).
- 받는 명령은 계보에 원문이 없다 — 추론 — 실행 검증 ✗: `huggingface-cli download meta-models/Muse-Glimmer-1.5-30B-NVFP4 --revision 10be8b0abc62ea899ac715f7d9ad29517b203604 --local-dir <manifest.nas_model_path>/meta-models/Muse-Glimmer-1.5-30B-NVFP4`
- 단일 노드라 노드마다 받을 필요가 없다. 자매 셀 C2 의 드래프터(1.9 GB)는 이 셀에 필요 없다.

### PLE · 기타 스테이징
해당 없음 — 이 모델 config 에 PLE 키가 없다(00 §0.9 후보 표의 관측). 서빙 yaml 의 `model:` 은 마운트 경로를 그대로 읽는다.

### 네트워크가 필요한 단계
- 가중치 다운로드(HF) — 오프라인 대체 = 미리 받아 `<manifest.nas_model_path>` 에 둔다.
- 이미지 빌드 시 NGC 베이스 `nvcr.io/nvidia/pytorch:26.09-py3` pull · vLLM wheel · requirements pip 설치(Dockerfile) — 오프라인 대체 = 빌드된 이미지를 미리 준비한다.
- 측정 시 GuideLLM 0.8.1 이미지 — 0.9.0 은 이 노드에 이미지가 없어 측정이 멈춘 적이 있다(W4). 미리 받아 둔다.
- 호스트 gpu-unlock 은 빌드 때 외부 바이너리를 받는다(plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §9. 위험 6) — 수신자가 같은 호스트 상태를 원할 때만 해당하며 사람 검토 대상이다.
