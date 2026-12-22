# 01 · 실제 사용한 산출물과 재현 절차

## 1.1 적용 판정 표
> 기계가 적용 증거(빌드 원장 · 원장이 없으면 라벨된 재구성) × 파일 × 선언을 대사한 결과다. `artifacts/` 에는 재현 입력과 확인되지 않은 참고 형상도 포함될 수 있다. 파일별 검증 상태와 근거를 아래 표에서 확인한다.

<!-- FACT:slots -->
| 슬롯 | 실림 | 파일 | 신호 | 적용 증거 | 사유 |
|---|---|---|---|---|---|
| `build_patch_post` | 안 실림 | — | 1-signal | build-ledger:docker-image(main-local):sha256:1491a73b3a995cfa384661124e55b7c7d5dc00dbd0e2d9c142c95f25832f89fe:/opt/easy-vllm/build_ledger.json · 빌드 시 원장(후속 이미지 층은 별도 관측) | 적용 판정 없음 — 원장 관측(기계 파생) |
| `build_patch_pre` | 안 실림 | — | 1-signal | build-ledger:docker-image(main-local):sha256:1491a73b3a995cfa384661124e55b7c7d5dc00dbd0e2d9c142c95f25832f89fe:/opt/easy-vllm/build_ledger.json · 빌드 시 원장(후속 이미지 층은 별도 관측) | 적용 판정 없음 — 원장 관측(기계 파생) |
| `build_recipe` | 실림 | `artifacts/build_recipe/Dockerfile` · `artifacts/build_recipe/requirements.txt` | 3-signal | build-ledger:build-ledger.dockerfile | vLLM 0.35.0 공유 이미지의 레시피다. NGC 26.09 베이스에 릴리스 wheel 과 requirements 를 설치한다. 이 모델을 위한 줄은 없다. 이 탐색은 재빌드하지 않고 131K 셀과 같은 이미지를 썼다(testlog_26122223_뮤즈글리머15_1M_SD_탐색 머리말). |
| `compose` | 실림 | `artifacts/compose/.env.template` · `artifacts/compose/arm_patch.sh` · `artifacts/compose/docker-compose.yaml` | 2-signal | file:output/single/docker-compose.yaml | (a) 셀의 `<CONFIG_FILE>_patch.py` 가 있으면 purelib 에 `.pth` 한 줄을 써서 이후 뜨는 모든 파이썬 프로세스가 패치를 자동 로드하게 한다. 공유 빌딩블럭이며 이 모델의 요구가 아니다. (b) 위 런타임 패치를 무장하는 통로다(W1 · W5 · W6). (c) 발화했다. `[arm_patch] runtime patch armed` 가 측정 기동 로그 L29 에 있다. (d) 런타임 패치가 필요 없어지면 발화하지 않는다. purelib 에 쓸 수 없으면 경고만 내고 계속하므로(침묵은 아니다) 기동 뒤 서명을 확인해야 한다. · single 서빙 경로의 compose 와 프로젝트 env 형상(`NAS_MODEL_PATH` 등 마운트 변수)이다. 모델 고유의 수정은 없다. 불필… |
| `fork_pin` | 안 실림 | — | 1-signal | none:.claude/policies/arch_variant_ledger.json | 셀 env 에 VARIANT 줄 없음 = stock(workflow.md §변종 좌표의 거처)(기계 파생) |
| `runtime_patch` | 실림 | `artifacts/runtime_patch/muse-glimmer-15-30b-len1048576-dflash2_patch.py` | 3-signal | none:output/single/configs/muse-glimmer-15-30b-len1048576-dflash2_patch.py | 한 파일에 소스 hunk 세 개가 들어 있다. lazy meta-path finder 가 대상 모듈의 import 때 소스를 치환해 컴파일한다(이 방식은 자체 설계). 셋 다 측정 기동 로그에서 발화했다(`output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/lite_engine_head_muse-glimmer-15-30b-len1048576-dflash2.log` L30 · L44 · L65). |
| `triplet` | 실림 | `artifacts/triplet/.env.muse-glimmer-15-30b-len1048576-dflash2` · `artifacts/triplet/muse-glimmer-15-30b-len1048576-dflash2.sh` · `artifacts/triplet/muse-glimmer-15-30b-len1048576-dflash2.yaml` | 3-signal | file:output/single/configs/muse-glimmer-15-30b-len1048576-dflash2.yaml | 서빙 노브(1.3) · 러너(`--tool-call-parser muse_glimmer` · `--reasoning-parser muse_glimmer` · arm_patch source) · 셀 env(`IMAGE_TAG` · `CONFIG_FILE` · `SERVING_PORT`)다. 측정이 이 셀 config 로 돌았다(검증 = cell-run). explorer 의 자동 수렴이 아니라 손으로 쓴 설정이다(yaml 머리 주석 `hand-authored`). |

**레시피 경고 · 실린 리비전**(기계 관측 — 수신자 빌드가 여기서 갈라질 수 있다)

- `build_recipe` `output/single/Dockerfile` 실린 리비전: 리비전 미특정 · 선택 방법 `worktree(측정 이미지 docker history 의 RUN·COPY 와 전수 일치 · Dockerfile 전체 바이트는 미검증)` · docker history 대조 8/8 · 실린 바이트 `worktree` · 쓰인 바이트임을 관측으로 확인 아니오
- `build_recipe` `output/single/requirements.txt` 실린 리비전: 리비전 미특정 · 선택 방법 `worktree(빌드 원장 sha256 일치 — 쓰인 바이트 관측 확인 = 예)` · docker history 대조 없음 · 실린 바이트 `worktree` · 쓰인 바이트임을 관측으로 확인 예
- `compose` `.claude/skills/upstream-version-watch/assets/configs/arm_patch.sh` 실린 리비전: 커밋 `c8bb20e77e52` · 선택 방법 `worktree(mtime 2026-12-21T06:58:43Z ≤ 측정 2026-12-22T14:28:07Z(sweep_index.generated_utc) · 바이트 = 측정 전 마지막 커밋 c8bb20e77e52)` · docker history 대조 없음 · 실린 바이트 `worktree` · 근거 `mtime≤measured` · 쓰인 바이트임을 관측으로 확인 아니오
- `compose` `output/single/docker-compose.yaml` 실린 리비전: 커밋 `9674398e625f` · 선택 방법 `worktree(mtime 2026-12-21T07:37:50Z ≤ 측정 2026-12-22T14:28:07Z(sweep_index.generated_utc) · 바이트 = 측정 전 마지막 커밋 9674398e625f)` · docker history 대조 없음 · 실린 바이트 `worktree` · 근거 `mtime≤measured` · 쓰인 바이트임을 관측으로 확인 아니오

**싣지 않은 파일**(슬롯별 사유 — 빌드 때 skip 된 패치는 아래 적용 집합 표에 있다)

- `build_patch_post` known-non-patch 1건: `.gitkeep`
- `build_patch_pre` known-non-patch 1건: `.gitkeep`

**파일별 검증 · 관련성**(`generated-unverified` = 실행 검증되지 않은 생성물 — 파일 첫 줄 경고 · PAYLOAD 파일 기록과 같은 표시 · 관련성 = ① 패치 선언 대상 × 모델 config ② 엔진 로그 발화 서명 — 둘 다 관측일 때만 required/inactive-inferred)

| 슬롯 | 파일 | 검증 | 검증 근거 | 관련성 | 관련성 근거 |
|---|---|---|---|---|---|
| `build_recipe` | `artifacts/build_recipe/Dockerfile` | `generated-unverified` · renderer | 실린 Dockerfile(worktree) · docker history RUN·COPY 8/8 일치 — Dockerfile 전체 원본 바이트의 동일성은 확인하지 못했다(_select_dockerfile · worktree(측정 이미지 docker history 의 RUN·COPY 와 전수 일치 · Dockerfile 전체 바이트는 미검증)) | `unknown` | 파일의 실행 당시 바이트가 확인되지 않았다(generated-unverified · 생성 renderer) — 이 표시만으로 경로 실행 여부나 필요 여부를 판정하지 않는다(참고 형상) |
| `build_recipe` | `artifacts/build_recipe/requirements.txt` | `verified` · cell-run | 쓰인 레시피(build-ledger.dockerfile) — 개정 선택 slots.build_recipe.evidence.selected_revisions | `required` | 재현 경로 입력(패치 아님 — 관련성 판정은 빌드 패치만 · 이 셀의 빌드·기동 경로가 읽는 파일) |
| `compose` | `artifacts/compose/.env.template` | `verified` · cell-run | 셀 서빙 경로 입력(측정 당시 개정 · slots.compose.evidence.selected_revisions · env 형상은 값 치환 사본) | `required` | 재현 경로 입력(패치 아님 — 관련성 판정은 빌드 패치만 · 이 셀의 빌드·기동 경로가 읽는 파일) |
| `compose` | `artifacts/compose/arm_patch.sh` | `generated-unverified` · renderer | arm_patch.sh: worktree(mtime 2026-12-21T06:58:43Z ≤ 측정 2026-12-22T14:28:07Z(sweep_index.generated_utc) · 바이트 = 측정 전 마지막 커밋 c8bb20e77e52) — 측정 당시 실행 바이트는 별도 관측되지 않았다 | `unknown` | 파일의 실행 당시 바이트가 확인되지 않았다(generated-unverified · 생성 renderer) — 이 표시만으로 경로 실행 여부나 필요 여부를 판정하지 않는다(참고 형상) |
| `compose` | `artifacts/compose/docker-compose.yaml` | `generated-unverified` · renderer | docker-compose.yaml: worktree(mtime 2026-12-21T07:37:50Z ≤ 측정 2026-12-22T14:28:07Z(sweep_index.generated_utc) · 바이트 = 측정 전 마지막 커밋 9674398e625f) — 측정 당시 실행 바이트는 별도 관측되지 않았다 | `unknown` | 파일의 실행 당시 바이트가 확인되지 않았다(generated-unverified · 생성 renderer) — 이 표시만으로 경로 실행 여부나 필요 여부를 판정하지 않는다(참고 형상) |
| `runtime_patch` | `artifacts/runtime_patch/muse-glimmer-15-30b-len1048576-dflash2_patch.py` | `verified` · cell-run | 셀 configs 의 런타임 패치(arming 관측 — 측정 기동 로그 output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/lite_engine_head_muse-glimmer-15-30b-len1048576-dflash2.log:29 · output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/lite_engine_muse-glimmer-15-30b-len1048576-dflash2.log:29 (`[arm_patch] runtime patch armed → /app/configs/muse-glimmer-15-30b-len1048576-dflash2_patch.py` = .pth 무장 · 패치 효과 자체는 별도 관측)) | `required` | 재현 경로 입력(패치 아님 — 관련성 판정은 빌드 패치만 · 이 셀의 빌드·기동 경로가 읽는 파일) |
| `triplet` | `artifacts/triplet/.env.muse-glimmer-15-30b-len1048576-dflash2` | `verified` · cell-run | 셀 트리플렛 — 측정이 이 셀 config 로 돌았다(스윕 색인) | `required` | 재현 경로 입력(패치 아님 — 관련성 판정은 빌드 패치만 · 이 셀의 빌드·기동 경로가 읽는 파일) |
| `triplet` | `artifacts/triplet/muse-glimmer-15-30b-len1048576-dflash2.sh` | `verified` · cell-run | 셀 트리플렛 — 측정이 이 셀 config 로 돌았다(스윕 색인) | `required` | 재현 경로 입력(패치 아님 — 관련성 판정은 빌드 패치만 · 이 셀의 빌드·기동 경로가 읽는 파일) |
| `triplet` | `artifacts/triplet/muse-glimmer-15-30b-len1048576-dflash2.yaml` | `verified` · cell-run | 셀 트리플렛 — 측정이 이 셀 config 로 돌았다(스윕 색인) | `required` | 재현 경로 입력(패치 아님 — 관련성 판정은 빌드 패치만 · 이 셀의 빌드·기동 경로가 읽는 파일) |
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
| attestation | absent | output/single/benchlog/attestation_muse-glimmer-15-30b-len1048576-dflash2.json(부재) |
| local-image | observed | sha256:1491a73b3a995cfa384661124e55b7c7d5dc00dbd0e2d9c142c95f25832f89fe |
<!-- /FACT:applied_set -->

## 1.2 슬롯별 적용 사유
> 이 절이 답하는 질문: 실린 산출물 하나하나는 무엇을 고치며, 왜 이 셀에 필요했고, 이 셀에서 실제로 발화했으며, 언제 불필요해지는가?

### runtime_patch — `muse-glimmer-15-30b-len1048576-dflash2_patch.py`
한 파일에 소스 hunk 세 개가 들어 있다. lazy meta-path finder 가 대상 모듈의 import 때 소스를 치환해 컴파일한다(이 방식은 자체 설계). 셋 다 측정 기동 로그에서 발화했다(`output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/lite_engine_head_muse-glimmer-15-30b-len1048576-dflash2.log` L30 · L44 · L65).

- **embed** — (a) `muse_glimmer.py` 의 `embed_tokens = VocabParallelEmbedding(...)` 에 `quant_config` 와 `prefix` 를 넘긴다. 업스트림 PR 75696(머지 `db427dc2`)의 텍스트 쪽 한 hunk 이고 비전·비디오·파서 변경은 이식하지 않았다. (b) 빼면 4bit 로 패킹된 임베딩에 맞는 파라미터가 없어 로드가 막힐 것으로 판단했다(W1 · stock 기동 실패는 관측하지 않았다). (c) 발화했다. 엔진 백엔드 표에도 임베딩이 `ModelOptNvFp4EmbeddingMethod` 로 나온다(같은 로그 L84). (d) 목표 vLLM 이 두 인자를 스스로 넘기면 불필요하다.
- **kvalign** — (a) `vllm/platforms/interface.py` 에서 공유 KV 페이지 크기를 첫 층의 백엔드 대신 FLASHINFER 백엔드로 계산하게 한다. 자체 수정이다. (b) 빼면 1M 요청의 KV 필요량이 7.04 GiB 로 계산돼 기동을 거부한다(W5). (c) 발화했고 KV 토큰 수가 1M 을 넘긴다(L122). (d) 그 계산이 층별 백엔드를 구분하게 되거나 0번 층이 FlashInfer 를 쓰면 불필요하다.
- **kvlen** — (a) `vllm/v1/attention/backends/flashinfer.py` 에서 다중 토큰 디코드의 KV 길이가 검증 행 수보다 짧으면 행 수로 올린다. 자체 수정이다. (b) 빼면 CUDA graph 캡처가 ValueError 로 죽는다(W6). (c) 적용 서명과 함께 그래프 캡처 더미(길이 1)에서 보정 줄이 네 번 찍혔다(L131-L134). (d) 캡처가 충분히 긴 더미를 넣거나 FA2 검사가 더미를 건너뛰면 불필요하다.

버전이 0.35.0 이 아니거나 대상 원문이 정확히 한 번 나오지 않으면 skip 하지 않고 import 에서 멈춘다.

> [원문] muse-glimmer-15-30b-len1048576-dflash2_patch.py §L83-94
>         found = version("vllm")
>         if found != _VLLM_VERSION:
>             raise ImportError(f"{_TAG} written for vllm {_VLLM_VERSION}, found {found}")
>         path = self.get_filename(fullname)
>         source = self.get_data(path).decode("utf-8")
>         for label, module, old, new in PATCHES:
>             if module != fullname:
>                 continue
>             if source.count(old) != 1:
>                 raise ImportError(f"{_TAG} source text not found exactly once: {label}")
>             source = source.replace(old, new)
>             print(f"{_TAG} applied: {label}", file=sys.stderr, flush=True)

### compose — `arm_patch.sh` (`generated-unverified` · renderer · 측정 당시 실행 바이트 미관측)
(a) 셀의 `<CONFIG_FILE>_patch.py` 가 있으면 purelib 에 `.pth` 한 줄을 써서 이후 뜨는 모든 파이썬 프로세스가 패치를 자동 로드하게 한다. 공유 빌딩블럭이며 이 모델의 요구가 아니다. (b) 위 런타임 패치를 무장하는 통로다(W1 · W5 · W6). (c) 발화했다. `[arm_patch] runtime patch armed` 가 측정 기동 로그 L29 에 있다. (d) 런타임 패치가 필요 없어지면 발화하지 않는다. purelib 에 쓸 수 없으면 경고만 내고 계속하므로(침묵은 아니다) 기동 뒤 서명을 확인해야 한다.

### compose — `docker-compose.yaml` · `.env.template` (`docker-compose.yaml` 은 `generated-unverified`)
single 서빙 경로의 compose 와 프로젝트 env 형상(`NAS_MODEL_PATH` 등 마운트 변수)이다. 모델 고유의 수정은 없다. 불필요해지는 조건은 없다(재현 경로 입력).

### triplet — `muse-glimmer-15-30b-len1048576-dflash2.yaml` · `.sh` · `.env.muse-glimmer-15-30b-len1048576-dflash2`
서빙 노브(1.3) · 러너(`--tool-call-parser muse_glimmer` · `--reasoning-parser muse_glimmer` · arm_patch source) · 셀 env(`IMAGE_TAG` · `CONFIG_FILE` · `SERVING_PORT`)다. 측정이 이 셀 config 로 돌았다(검증 = cell-run). explorer 의 자동 수렴이 아니라 손으로 쓴 설정이다(yaml 머리 주석 `hand-authored`).

### build_recipe — `Dockerfile`(`generated-unverified` · docker history RUN·COPY 8/8 일치) · `requirements.txt`(verified)
vLLM 0.35.0 공유 이미지의 레시피다. NGC 26.09 베이스에 릴리스 wheel 과 requirements 를 설치한다. 이 모델을 위한 줄은 없다. 이 탐색은 재빌드하지 않고 131K 셀과 같은 이미지를 썼다(testlog_26122223_뮤즈글리머15_1M_SD_탐색 머리말).

### 싣지 않은 슬롯
- `build_patch_pre` · `build_patch_post`: 실린 패치 없음(`.gitkeep` 만). 원장의 inline `has-opaque-type` 은 skipped 다(1.1 표). 빌드 시점 수정이 필요하다는 근거가 측정에서 나오지 않았다(R8).
- `fork_pin`: 셀 env 에 `VARIANT` 줄이 없다 = stock.

## 1.3 값의 지위표
> 서빙 설정의 노브 **전부**와 기계가 모은 후보 지위다(lockset 출처 · yaml 주석 · 엔진 기본값). 최종 지위는 아래 `kind: value-status` 블록이 정한다. 표의 노브마다 블록이 정확히 하나 있어야 린터를 통과한다.

<!-- FACT:value_status -->
서빙 노브 11개 — 노브마다 `kind: value-status` 블록이 **정확히 1개** 있어야 한다(노브·값은 이 표의 글자 그대로 · 값 칸의 `\|` 는 `|` 로 적는다).

| 노브 | 값 | 후보 지위 | 후보 근거 | yaml 주석 | 출처 |
|---|---|---|---|---|---|
| `gpu-memory-utilization` | 0.95 | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `max-model-len` | 1048576 | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `max-num-seqs` | 4 | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `language-model-only` | true | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `kv-cache-memory-bytes` | 4700000000 | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `max-num-batched-tokens` | 2048 | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `speculative-config` | {"method":"dflash","model":"/app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4-assistant","num_speculative_tokens":15,"attention_backend":"TRITON_ATTN","kv_cache_dtype":"bfloat16","draft_sample_method":"probabilistic","rejection_sample_method":"block"} | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `kv-cache-dtype` | nvfp4 | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `kv-cache-dtype-skip-layers` | ["sliding_window"] | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `block-size` | 256 | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `attention-config` | {"backend":"FLASHINFER","backend_per_kind":{"sliding_window":"TRITON_ATTN"}} | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
<!-- /FACT:value_status -->

> 이 절이 답하는 질문: 각 서빙 노브의 값은 이 셀에서 어떤 지위인가. 조정됐나, 승계됐나, 음성대조로 일부러 둔 것인가, 엔진 기본값인가, 필요조건인가?

```hint-event
id: V1
kind: value-status
노브: gpu-memory-utilization
값: 0.95
지위: inherited
근거: 131K 셀에서 승계 · 바꿔 잰 기록 없음 · KV 를 절대 바이트로 주면 엔진이 이 설정을 KV 산정에 쓰지 않는다(엔진 로그 L121)
출처: [testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §환경, docs/simlog/26122223_뮤즈글리머15_1M_SD_탐색/engine/engine_final_len1048576-dflash2.log]
```

```hint-event
id: V2
kind: value-status
노브: max-model-len
값: 1048576
지위: inherited
근거: 모델 한도(max_position_embeddings)이자 사람이 정한 목표 · 손레버 · 1M 형상에서 다른 길이는 비교하지 않았다
출처: [plan_26122221_뮤즈글리머15_최대컨텍스트_서빙 §사실, plan_26122221_44_00_뮤즈글리머15_1M_SD_디코딩_탐색 §합격 기준]
```

```hint-event
id: V3
kind: value-status
노브: max-num-seqs
값: 4
지위: inherited
근거: 손레버 · k2·k3 에서 1 로 낮췄다가 k4 부터 4 로 되돌렸다 · 속도나 메모리로 비교해 고른 값이 아니다
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §기동 실패와 해소]
```

```hint-event
id: V4
kind: value-status
노브: language-model-only
값: true
지위: inherited
근거: 131K 셀에서 승계 · 런타임 패치가 텍스트 경로만 다룬다(비전 hunk 미이식) · 빼고 띄운 시도는 없다
출처: [testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §환경, muse-glimmer-15-30b-len1048576-dflash2_patch.py]
```

```hint-event
id: V5
kind: value-status
노브: kv-cache-memory-bytes
값: 4700000000
지위: tuned
근거: 기동 시도마다 4.4e9 · 4.2e9 · 4.6e9 · 4.7e9 로 바꿨고 이 값에서 엔진이 1,077,135 토큰(1M 요청 1.03배)을 보고 · kvalign 이 들어간 뒤 더 작은 값은 시험하지 않았으므로 최솟값이라는 뜻이 아니다
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §기동 실패와 해소, docs/simlog/26122223_뮤즈글리머15_1M_SD_탐색/engine/engine_final_len1048576-dflash2.log]
```

```hint-event
id: V6
kind: value-status
노브: max-num-batched-tokens
값: 2048
지위: inherited
근거: 손레버 · k1 부터 같은 값이고 바꿔 잰 기록 없음 · 엔진은 투기 디코딩에 최적이 아닐 수 있다고 경고한다(엔진 로그 L51)
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §최종 구성, docs/simlog/26122223_뮤즈글리머15_1M_SD_탐색/engine/engine_final_len1048576-dflash2.log]
```

```hint-event
id: V7
kind: value-status
노브: speculative-config
값: '{"method":"dflash","model":"/app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4-assistant","num_speculative_tokens":15,"attention_backend":"TRITON_ATTN","kv_cache_dtype":"bfloat16","draft_sample_method":"probabilistic","rejection_sample_method":"block"}'
지위: tuned
근거: 토큰 수 15·10·7 과 샘플 방식 넷을 비교해 골랐다(R1~R4) · 블록 검증의 추가 이득은 구분되지 않는다(R2) · attention_backend 와 kv_cache_dtype 은 비교 없이 예방으로 명시했다
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §실제 프롬프트 디코딩, plan_26122221_44_00_뮤즈글리머15_1M_SD_디코딩_탐색 §근거]
```

```hint-event
id: V8
kind: value-status
노브: kv-cache-dtype
값: nvfp4
지위: inherited
근거: 1M 을 24 GiB 카드에 담기 위해 계획에서 정한 값(모델 카드의 전역 층 KV 학습 형식) · 1M 에서 다른 dtype 으로 띄워 본 기록은 없다(Q4)
출처: [plan_26122221_44_00_뮤즈글리머15_1M_SD_디코딩_탐색 §근거]
```

```hint-event
id: V9
kind: value-status
노브: kv-cache-dtype-skip-layers
값: '["sliding_window"]'
지위: inherited
근거: 모델 카드가 로컬 39층 KV 를 BF16 으로 학습했다고 적어 슬라이딩 층을 4비트에서 뺐다 · 빼지 않고 띄운 기록은 없다
출처: [plan_26122221_44_00_뮤즈글리머15_1M_SD_디코딩_탐색 §근거]
```

```hint-event
id: V10
kind: value-status
노브: block-size
값: 256
지위: declared-requirement
근거: 지정하지 않으면(64) KV 배치 단언에서 죽는다(W4) · 256 보다 작은 다른 값은 시험하지 않았다
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §기동 실패와 해소, docs/simlog/26122223_뮤즈글리머15_1M_SD_탐색/engine/engine_x-k1.log]
```

```hint-event
id: V11
kind: value-status
노브: attention-config
값: '{"backend":"FLASHINFER","backend_per_kind":{"sliding_window":"TRITON_ATTN"}}'
지위: inherited
근거: nvfp4 KV 를 읽는 FlashInfer 를 전역 층에, FA2 가 느리다는 보고(vllm#75819) 때문에 Triton 을 슬라이딩 층에 둔 계획값 · k3 에서 기본 백엔드 표기를 바꿨지만 결과는 같았다 · 배치별 속도 비교 없음
출처: [plan_26122221_44_00_뮤즈글리머15_1M_SD_디코딩_탐색 §근거, testlog_26122223_뮤즈글리머15_1M_SD_탐색 §기동 실패와 해소]
```

복사하면 가장 위험한 값은 `kv-cache-memory-bytes`(V5)다. 24 GiB 카드에서 1M 요청 하나가 간신히 들어가도록 맞춘 값이고, 긴 입력 뒤 VRAM 여유는 81 MiB 뿐이었다. 카드·드래프터·컨텍스트가 다르면 다시 도출한다. `block-size`(V10)는 빼면 기동하지 않는다. `max-num-seqs`(V3) · `max-num-batched-tokens`(V6) · `gpu-memory-utilization`(V1)은 비교해 고른 값이 아니므로 최적이라는 근거가 없다. `speculative-config`(V7)에서 속도 근거가 있는 것은 확률적 드래프트와 토큰 수 15 이고, 블록 검증은 평균이 높아 골랐을 뿐이다. KV dtype 과 백엔드 배치(V8 · V9 · V11)는 런타임 패치 `kvalign` · `kvlen` 과 한 묶음이라 따로 떼어 옮기면 W5 · W6 이 다시 나온다.

## 1.4 재현 절차
> 셀 실행 기록에서 기계가 파생한 명령 순서와 단계별 소요다. 소요가 `미관측` 인 단계는 시각 기록이 없다는 뜻이다(0 이 아니다). 그 아래는 블랙박스 이벤트 원장에서 이 셀의 행을 기계가 뽑아 기동 시도로 묶은 것이고, 마지막은 측정한 실행의 엔진 로그가 echo 한 env 다(측정 당시 값의 정본).

<!-- FACT:reproduce -->
| 순서 | 단계 | 성공 판정 | 소요 | 관측 구간(UTC) | 소요 출처 | 명령 출처 |
|---|---|---|---|---|---|---|
| 1 | build | 빌드 OK · 이미지 실재 | 층 창 1분 32초(docker history 첫 층 → 끝 층 CreatedAt · 캐시 재사용 층 포함 — 빌드 소요 아님) | 2026-12-21T07:57:33Z → 2026-12-21T07:59:05Z (layer-window) | docker history --no-trunc --format '{{json .}}' sha256:1491a73b3a995cfa384661124e55b7c7d5dc00dbd0e2d9c142c95f25832f89fe · 우리 Dockerfile 층 11개의 CreatedAt 첫 층 → 끝 층(캐시 재사용 층은 이전 빌드 시각 — 빌드 소요 아님) | reconstructed(build-ledger build_args + compose build 선언/설정(실행 관측 아님)) |
| 2 | serve | health 200 + 추론 1회(스모크 판정) | 미관측(관측 시각: 2026-12-22T14:25:03Z) | ? → 2026-12-22T14:25:03Z (none) | 미관측(이 측정을 포함하는 serve 세션 또는 단일 예산 창 후보 없음 — 과거 같은 셀 선언으로 대체하지 않음) | derived(스모크 사용법) |
| 3 | bench | 리포트 발행(루브릭 권한 explicit ∧ PASS일 때만 full 인증서) | 3분 4초 | 2026-12-22T14:25:03Z → 2026-12-22T14:28:07Z (exact) | output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/lite_raw_muse-glimmer-15-30b-len1048576-dflash2.json measured_utc(호스트 date -u · lite_bench.sh 가 cold 레그 직전에 찍는 측정 시작) → sweep_index.generated_utc(호스트 UTC · 두 끝 같은 시계) | reconstructed(bench json + 측정 도구 원문 lite 인자) |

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
# compose 빌드 사용법(실제 실행·재현 등치는 미검증): docker compose -f output/single/docker-compose.yaml --env-file output/single/envs/.env.muse-glimmer-15-30b-len1048576-dflash2 build
```

**2. serve**

```sh
bash .claude/skills/upstream-version-watch/scripts/single_serve_up.sh muse-glimmer-15-30b-len1048576-dflash2
```

**3. bench**

```sh
# bench JSON 필드로 복원: backend · model_id→--model · tokenizer_id→--tokenizer · num_prompts · max_concurrency · request_rate · burstiness · 요청당 입출력 길이 = total_*_tokens ÷ completed(나누어떨어질 때만 — 평균이다 · 요청별 길이는 JSON 에 없다) · 나누어떨어지면 `--dataset-name random` 으로 추정했다(측정 도구가 그 꼴로 부른다 — 아래 도구 원문).
# JSON 에 없는 인자(--endpoint · --base-url · --ignore-eos · --num-warmups · --temperature · --seed · --random-range-ratio · --trust-remote-code)는 측정 도구가 정했다 — level_* = run_bench.sh · lite_cold/lite_warm = lite_bench.sh(.claude/skills/adversarial-benchmark/scripts/) · 셀 스윕 순서는 sweep_bench.sh.
# lite_cold/lite_warm 의 데이터셋 · 부하 인자 = 측정 시점 도구 원문 lite_bench.sh@71a9ed185ad8 L296-L302(리터럴 인자만 · `$변수` 인자는 도구가 값을 정하지 않아 JSON 필드로 채운다) — `total_*_tokens ÷ completed` 는 실측 토큰(chat 템플릿 포함)이지 인자가 아니다.
# output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/lite_cold_muse-glimmer-15-30b-len1048576-dflash2.json (date 20261222-142511) · 실측 토큰(chat 템플릿 포함 · total ÷ completed · 인자 아님): 입력 663/1 = 663 · 출력 128/1 = 128 · spec_decode_acceptance_length 4.15625(이 레그 JSON)
vllm bench serve --backend openai-chat --model Muse-Glimmer-1.5-30B --tokenizer /app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4 --trust-remote-code --dataset-name random --random-input-len 512 --random-output-len 128 --random-range-ratio 0 --ignore-eos --num-prompts 1 --max-concurrency 1 --request-rate inf
# output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/lite_warm_muse-glimmer-15-30b-len1048576-dflash2.json (date 20261222-142523) · 실측 토큰(chat 템플릿 포함 · total ÷ completed · 인자 아님): 입력 1989/3 = 663 · 출력 384/3 = 128 · spec_decode_acceptance_length 3.54128(이 레그 JSON)
vllm bench serve --backend openai-chat --model Muse-Glimmer-1.5-30B --tokenizer /app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4 --trust-remote-code --dataset-name random --random-input-len 512 --random-output-len 128 --random-range-ratio 0 --ignore-eos --num-prompts 3 --max-concurrency 1 --request-rate inf
```

**슬롯 → 재구성 예시 컨텍스트 매핑**(예시 위치 = `output/<토폴로지>/` · 원천 = 실린 Dockerfile 의 COPY · compose 설정; 실제 실행 경로는 별도 기록 확인)

| zip 경로 | 빌드 컨텍스트 자리 | 근거 |
|---|---|---|
| `artifacts/triplet/.env.muse-glimmer-15-30b-len1048576-dflash2` | `envs/.env.muse-glimmer-15-30b-len1048576-dflash2` | compose env_file envs/.env.${CONFIG_FILE}(셀 env) |
| `artifacts/triplet/muse-glimmer-15-30b-len1048576-dflash2.sh` | `configs/muse-glimmer-15-30b-len1048576-dflash2.sh` | compose volumes ./configs:/app/configs |
| `artifacts/triplet/muse-glimmer-15-30b-len1048576-dflash2.yaml` | `configs/muse-glimmer-15-30b-len1048576-dflash2.yaml` | compose volumes ./configs:/app/configs |
| `artifacts/runtime_patch/muse-glimmer-15-30b-len1048576-dflash2_patch.py` | `configs/muse-glimmer-15-30b-len1048576-dflash2_patch.py` | compose volumes ./configs:/app/configs |
| `artifacts/build_recipe/Dockerfile` | `Dockerfile` | compose build.dockerfile Dockerfile(리터럴) · build.context . |
| `artifacts/build_recipe/requirements.txt` | `requirements.txt` | Dockerfile COPY requirements.txt |
| `artifacts/compose/.env.template` | `.env` | compose 변수치환 프로젝트 .env(${…} 참조) |
| `artifacts/compose/arm_patch.sh` | `configs/arm_patch.sh` | compose volumes ./configs:/app/configs |
| `artifacts/compose/docker-compose.yaml` | `docker-compose.yaml` | compose 파일(빌드 컨텍스트 루트) |

**기동 성공 판정(관측 · 발행 자격)**: health 200 = true · 추론 1회 = true · 근거 `output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/level_01/post_health_muse-glimmer-15-30b-len1048576-dflash2.json` · `output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/level_01/guidellm_muse-glimmer-15-30b-len1048576-dflash2.json`
<!-- /FACT:reproduce -->

<!-- FACT:event_timeline -->
**블랙박스 이벤트 31행**(원장에서 이 셀 label·config 에 맞는 행과 그와 시간이 겹치는 같은 노드의 다른 라벨 창 · 시각순 · 기계 발췌 · 라벨 다름(같은 노드 · 창 밖 이 셀 행과 시간이 겹치는 다른 라벨 선언 창) 3행 — 셀 라벨 일치 집계에서 제외(세션·호출 기록의 귀속 확인과 별도))

> **캠페인 경계 미관측** — 재생 모드(캠페인 camp-261222-muse-glimmer-ab 보존 · 이 셀은 그 캠페인에 미등록) — 캠페인 선언을 관측하지 못한다 · 경계 미관측 — 라벨(셀 이름)로 묶은 행 전부를 이 셀의 행으로 센다(같은 셀 이름의 앞선 캠페인 행이 섞였을 수 있다)

> **원장 관측 범위**(노드별 첫 행 → 마지막 행 · evidence.event_ledger_spans): main = 2026-12-21T07:30:25Z → 2026-12-22T15:21:12Z(`docs/logs/main/events/2026-12.jsonl` · `docs/logs/main/events/thermal.jsonl` · `docs/logs/main/events/watchdog.jsonl`)

| # | UTC | 노드 | kind | label | 내용 | 출처 |
|---|---|---|---|---|---|---|
| 1 | 2026-12-22T13:47:01Z | main | `budget_declare` | `serve-muse-glimmer-15-30b-x-pb` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=23026 · weights_mib=0 · kv_mib=0 · overhead_mib=8192 · mem_total_mib=31218(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 라벨 다름: `serve-muse-glimmer-15-30b-x-pb` — 같은 노드 · 이 셀 라벨(`muse-glimmer-15-30b-len1048576-dflash2`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) · budget_renew 1회 · 닫힘 budget_clear 2026-12-22T13:51:10Z(선언 후 4m09s) · measured_utc 2026-12-22T14:28:07Z 는 이 창 밖(측정 전) | docs/logs/main/events/2026-12.jsonl:435 |
| 2 | 2026-12-22T13:47:02Z | main | `budget_renew` | `serve-muse-glimmer-15-30b-x-pb` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7199 · 창 시작 2026-12-22T13:47:01Z 후 0m01s · 라벨 다름: `serve-muse-glimmer-15-30b-x-pb` — 같은 노드 · 이 셀 라벨(`muse-glimmer-15-30b-len1048576-dflash2`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/2026-12.jsonl:438 |
| 3 | 2026-12-22T13:51:10Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-muse-glimmer-15-30b-x-pb 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-22T13:47:01Z 후 4m09s) · 라벨 다름: `serve-muse-glimmer-15-30b-x-pb` — 같은 노드 · 이 셀 라벨(`muse-glimmer-15-30b-len1048576-dflash2`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/2026-12.jsonl:441 |
| 4 | 2026-12-22T13:51:10Z | main | `budget_declare` | `serve-muse-glimmer-15-30b-len1048576-dflash2` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=23026 · weights_mib=0 · kv_mib=0 · overhead_mib=8192 · mem_total_mib=31218(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 1/1: budget_renew 13회 · 닫힘 미관측(창이 열린 채 원장이 끝난다) · measured_utc 2026-12-22T14:28:07Z 가 이 창 안(이 측정의 기동) | docs/logs/main/events/2026-12.jsonl:443 |
| 5 | 2026-12-22T13:51:10Z | main | `share_declare` | `muse-glimmer-15-30b-len1048576-dflash2` | share_declare · weights_mib=0 · kv_mib=0 · mem_total_mib=31218 | docs/logs/main/events/2026-12.jsonl:444 |
| 6 | 2026-12-22T13:51:10Z | main | `serve_start` | — | serve_start · model=Muse-Glimmer-1.5-30B · tensor_parallel_size=1 · topology=single · session=serve-muse-glimmer-15-30b-len1048576-dflash2-20261222T135110Z | docs/logs/main/events/2026-12.jsonl:445 |
| 7 | 2026-12-22T13:51:11Z | main | `budget_honored` | `serve-muse-glimmer-15-30b-len1048576-dflash2` | budget_honored · floor_mib=23026 · arm_ceiling_mib=19954 · remaining_s=7199 · 창 시작 2026-12-22T13:51:11Z 후 0m00s | docs/logs/main/events/watchdog.jsonl:69 |
| 8 | 2026-12-22T13:51:12Z | main | `budget_renew` | `serve-muse-glimmer-15-30b-len1048576-dflash2` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7198 · 창 시작 2026-12-22T13:51:10Z 후 0m02s | docs/logs/main/events/2026-12.jsonl:446 |
| 9 | 2026-12-22T13:51:12Z | main | `share_renew` | `muse-glimmer-15-30b-len1048576-dflash2` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:447 |
| 10 | 2026-12-22T13:51:19Z | main | `engine_log_window_start` | — | 캡처된 엔진 로그의 첫 시각(꼬리 캡처일 수 있다 — 엔진 시작 시각이 아닐 수 있다) · 선언 2026-12-22T13:51:10Z 후 0m09s · 시계: 컨테이너 시각을 UTC 로 읽어 측정 창 [2026-12-22T13:51:10Z, 2026-12-22T14:28:07Z] 안에 드는 것을 확인 | output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/lite_engine_muse-glimmer-15-30b-len1048576-dflash2.log:35 |
| 11 | 2026-12-22T13:51:31Z | main | `engine_prefetch_disabled` | — | 가중치 auto-prefetch 꺼짐 줄 ×1 — filesystem EXT4(vLLM 로그 문구) | output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/lite_engine_muse-glimmer-15-30b-len1048576-dflash2.log:69 |
| 12 | 2026-12-22T13:51:36Z | main | `engine_weights_loaded` | — | 가중치 적재 완료 줄 ×2(rank·단계별) · 최장 3.08s · 이 행 = 마지막 줄 | output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/lite_engine_muse-glimmer-15-30b-len1048576-dflash2.log:96 |
| 13 | 2026-12-22T13:51:36Z | main | `engine_model_loaded` | — | 모델 적재 완료 줄 ×1(rank 별) · 마지막 줄 16.88 GiB · 6.7s | output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/lite_engine_muse-glimmer-15-30b-len1048576-dflash2.log:104 |
| 14 | 2026-12-22T13:51:38Z | main | `engine_kv_cache_sized` | — | GPU KV cache 1,077,135 tokens · 요청당 1,048,576 tokens 기준 최대 동시성 1.03x | output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/lite_engine_muse-glimmer-15-30b-len1048576-dflash2.log:122 |
| 15 | 2026-12-22T13:51:41Z | main | `engine_init_done` | — | 엔진 초기화(profile·KV 할당·warmup) 4.64s | output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/lite_engine_muse-glimmer-15-30b-len1048576-dflash2.log:140 |
| 16 | 2026-12-22T13:51:42Z | main | `server_starting` | — | API 서버 기동 — 이 측정 창 선언 2026-12-22T13:51:10Z 후 0m32s · 캡처 로그 첫 시각 2026-12-22T13:51:19Z 후 0m23s | output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/lite_engine_muse-glimmer-15-30b-len1048576-dflash2.log:148 |
| 17 | 2026-12-22T14:21:12Z | main | `budget_renew` | `serve-muse-glimmer-15-30b-len1048576-dflash2` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-22T13:51:10Z 후 30m02s | docs/logs/main/events/2026-12.jsonl:448 |
| 18 | 2026-12-22T14:21:12Z | main | `share_renew` | `muse-glimmer-15-30b-len1048576-dflash2` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:449 |
| 19 | 2026-12-22T14:25:24Z | main | `budget_renew` | `serve-muse-glimmer-15-30b-len1048576-dflash2` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=6948 · 창 시작 2026-12-22T13:51:10Z 후 34m14s | docs/logs/main/events/2026-12.jsonl:450 |
| 20 | 2026-12-22T14:25:51Z | main | `budget_renew` | `serve-muse-glimmer-15-30b-len1048576-dflash2` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7173 · 창 시작 2026-12-22T13:51:10Z 후 34m41s | docs/logs/main/events/2026-12.jsonl:451 |
| 21 | 2026-12-22T14:26:13Z | main | `budget_renew` | `serve-muse-glimmer-15-30b-len1048576-dflash2` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7178 · 창 시작 2026-12-22T13:51:10Z 후 35m03s | docs/logs/main/events/2026-12.jsonl:452 |
| 22 | 2026-12-22T14:26:34Z | main | `budget_renew` | `serve-muse-glimmer-15-30b-len1048576-dflash2` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7179 · 창 시작 2026-12-22T13:51:10Z 후 35m24s | docs/logs/main/events/2026-12.jsonl:453 |
| 23 | 2026-12-22T14:26:51Z | main | `budget_renew` | `serve-muse-glimmer-15-30b-len1048576-dflash2` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7183 · 창 시작 2026-12-22T13:51:10Z 후 35m41s | docs/logs/main/events/2026-12.jsonl:454 |
| 24 | 2026-12-22T14:27:07Z | main | `budget_renew` | `serve-muse-glimmer-15-30b-len1048576-dflash2` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7184 · 창 시작 2026-12-22T13:51:10Z 후 35m57s | docs/logs/main/events/2026-12.jsonl:455 |
| 25 | 2026-12-22T14:27:24Z | main | `budget_renew` | `serve-muse-glimmer-15-30b-len1048576-dflash2` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7183 · 창 시작 2026-12-22T13:51:10Z 후 36m14s | docs/logs/main/events/2026-12.jsonl:456 |
| 26 | 2026-12-22T14:27:38Z | main | `budget_renew` | `serve-muse-glimmer-15-30b-len1048576-dflash2` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7186 · 창 시작 2026-12-22T13:51:10Z 후 36m28s | docs/logs/main/events/2026-12.jsonl:457 |
| 27 | 2026-12-22T14:27:52Z | main | `budget_renew` | `serve-muse-glimmer-15-30b-len1048576-dflash2` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=7186 · 창 시작 2026-12-22T13:51:10Z 후 36m42s | docs/logs/main/events/2026-12.jsonl:458 |
| 28 | 2026-12-22T14:51:12Z | main | `budget_renew` | `serve-muse-glimmer-15-30b-len1048576-dflash2` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=5800 · 창 시작 2026-12-22T13:51:10Z 후 1h00m02s | docs/logs/main/events/2026-12.jsonl:459 |
| 29 | 2026-12-22T14:51:12Z | main | `share_renew` | `muse-glimmer-15-30b-len1048576-dflash2` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:460 |
| 30 | 2026-12-22T15:21:12Z | main | `budget_renew` | `serve-muse-glimmer-15-30b-len1048576-dflash2` | budget_renew · floor_mib=23026 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-22T13:51:10Z 후 1h30m02s | docs/logs/main/events/2026-12.jsonl:461 |
| 31 | 2026-12-22T15:21:12Z | main | `share_renew` | `muse-glimmer-15-30b-len1048576-dflash2` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:462 |

**기동 시도**(예산 선언 `budget_declare` 마다 한 시도 · 같은 노드의 이어지는 행과 선언 없는 노드(엔진 로그)의 그 시각 행을 묶었다 · 사살 · 트립 · 거부는 닫힘과 따로 센다 · `measurement` 행은 측정 기록이라 시도로 세지 않는다(위 표에만) — 해석은 저작자 몫)

| 시도 | 노드 | label | 선언(UTC) | 갱신(renew) | 사살 · 트립 · 거부 | 닫힘 | 그 밖 행 |
|---|---|---|---|---|---|---|---|
| 1 | main | `serve-muse-glimmer-15-30b-x-pb`(라벨 다름 — 같은 노드 · 이 셀 라벨 아님) | 2026-12-22T13:47:01Z | 1회 · 첫 2026-12-22T13:47:02Z | 없음 | `budget_clear` 2026-12-22T13:51:10Z | 0 |
| 2 | main | `serve-muse-glimmer-15-30b-len1048576-dflash2` | 2026-12-22T13:51:10Z | 13회 · 첫 2026-12-22T13:51:12Z | 없음 | —(닫힘 행 없음) | 14 |
<!-- /FACT:event_timeline -->

<!-- FACT:measurement_env -->
_측정 실행의 env 관측 없음 — 측정 엔진 로그에서 env echo 줄(`<KEY> set by environment to <VALUE>` 등)을 찾지 못했다(evidence.measurement_env_observed · 부재 ≠ 미설정)._
<!-- /FACT:measurement_env -->

> 이 절이 답하는 질문: 수신자가 이 zip 만으로 이 셀을 다시 띄우려면 어떤 순서로 무엇을 하고, 각 단계의 성공을 무엇으로 판정하며, 얼마나 기다려야 하는가?

**(a) 사전 준비** — 타깃 `meta-models/Muse-Glimmer-1.5-30B-NVFP4`(17.40 GB)와 드래프터 `meta-models/Muse-Glimmer-1.5-30B-NVFP4-assistant`(1.9 GB) 두 체크포인트를 `<manifest.nas_model_path>/meta-models/` 아래에 둔다(plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §7. 단계와 게이트). compose 가 이 경로를 컨테이너 `/app/models` 로 마운트한다(`.env.template` · `docker-compose.yaml`). 노드 하나라 노드 간 스테이징은 없다. 필수 env 의 자리는 셀 env(`CONFIG_FILE` · `IMAGE_TAG` · `SERVING_MODEL_NAME` · `SERVING_PORT`)와 프로젝트 `.env`(마운트 경로)다. 측정 실행의 env echo 는 관측되지 않았다(위 표 · 부재 ≠ 미설정). 런타임 패치와 `arm_patch.sh` 는 `configs/` 에 둔다.

**(b) 빌드** — 노드 하나에서 위 표의 build 명령으로 만든다(`VLLM_VERSION=0.35.0` · `RAY_REQUIREMENT=ray==2.48.0` · `VLLM_MANYLINUX=manylinux_2_28`). 표의 층 창 1분 32초는 빌드 소요가 아니다. 이 탐색은 기존 이미지를 썼고 빌드 소요를 기록하지 않았다.

**(c) 기동과 판정** — `single_serve_up.sh muse-glimmer-15-30b-len1048576-dflash2` 로 기동한다. 이 셀을 띄울 때 실제로 준 인자(호스트 상주 예산 · VRAM 감시 예산)는 devlog_26122223_뮤즈글리머15_1M_SD_탐색 §상태 에 있다. 예산 선언부터 API 서버 기동 줄까지 32초였고(위 이벤트 표 16행), 그중 모델 적재는 16.88 GiB · 6.7초였다(L104). 총 기동 소요는 단계 표에서 미관측이다. 성공 판정은 health 200 + 추론 1회와 로그 서명 네 줄이다: `[arm_patch] runtime patch armed`(L29) 와 `[muse_glimmer_patch] applied:` 의 kvalign(L30) · embed_tokens(L44) · kvlen(L65). KV 토큰 수가 1,048,576 을 넘는지도 본다(L122). 기동 시도 표는 두 행이다. 1행은 라벨이 다르고(탐색 때의 이름 `x-pb` · 설정은 같다), 이 셀의 기동은 2행 하나다(사살·트립 없음 · 닫힘 행이 없는 것은 원장 끝까지 서버가 떠 있었기 때문이다). 측정은 기동 약 34분 뒤, 긴 입력 시험을 거친 같은 서버에서 했다.

**(d) 호스트 메모리 예산** — 원장 선언(선언값)은 floor_mib 23026 · overhead_mib 8192 · weights_mib 0 · kv_mib 0 이고, mem_total_mib 31218 은 러너가 잰 실측이다. 앞선 계획의 산식은 가중치 16596 + 기동 여유 8192 + 밴드 4096 = 28884 MiB 였다(plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §9. 위험). 8192 는 가설값이다(Q7). 측정 시점 호스트 RAM 점유는 7.5 GiB(25%)였다(bench_report_26122223_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0 §lite 지표 · 기동 피크 아님).

**(e) 측정 명령** — 위 표의 bench 단계 명령은 bench JSON 에서 재구성한 lite 레그이지 실행 원문이 아니다. 스윕 레그는 GuideLLM 0.8.1 이고 인자 원문은 03 §3.4 에 있다.

**(f) 엔진이 고른 경로** — 어텐션은 39층 TRITON_ATTN · 13층 FLASHINFER(`kv_cache=nvfp4`), 선형층은 261개가 Marlin NVFP4 커널이다(L80-L85). FlashInfer 의 디코드 백엔드는 `flashinfer-native` · `arch=sm89` 로 찍혔다(L125). `enforce-eager` 를 두지 않아 CUDA graph 를 캡처했다(2초 · 0.46 GiB · L138). 단일 GPU 라 통신 백엔드 선택은 없다. 기동·측정을 막지 않은 경고는 다음과 같다. 스케줄 토큰 2048 이 투기 디코딩에 최적이 아닐 수 있음(L51), reasoning token ID 자동 초기화 실패(L52), Marlin 이 활성값을 비양자화로 처리(L64), GPU 에 FP4 네이티브 지원이 없음(L79), 드래프터 적재 직후의 `CUDACachingAllocator … memory allocation failed with OOM`(L97 · 약 212 MiB 할당 실패 · 이 탐색의 엔진 로그 13개 전부에 한 번씩 있고 성공한 기동에도 나온다. 이 줄만 보고 메모리 부족으로 판단해 KV 나 컨텍스트를 줄이지 않는다), KV 패딩 층 추가(L108), `kvlen` 보정(L131-L134), 모델의 `generation_config.json` 이 기본 샘플링을 덮음(L146), chat template 의 system 순서(L147), 추론 중 Triton JIT 컴파일(L198 · 첫 요청의 지연 스파이크가 될 수 있다). 위 줄 번호는 모두 `output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/lite_engine_head_muse-glimmer-15-30b-len1048576-dflash2.log` 의 것이다.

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
- 타깃 `meta-models/Muse-Glimmer-1.5-30B-NVFP4` · 리비전 `10be8b0abc62ea899ac715f7d9ad29517b203604` · 17.40 GB(plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §2. 확인한 사실).
- 드래프터 `meta-models/Muse-Glimmer-1.5-30B-NVFP4-assistant` · 리비전 `29586efd3008f8df8f0c6fd573ec283e3cd85e43`(testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §환경) · 1.9 GB(plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §7. 단계와 게이트). 이 셀에는 둘 다 필요하다.
- 획득 모드는 특정 경로 저장 + 마운트이고 **다운로드는 사람 승인 게이트**다. 받은 뒤 SHA-256 대조를 통과했다(testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §환경). 노드가 하나라 한 번만 받는다.
- 받는 스크립트의 원문은 `docs/simlog/26122211_뮤즈글리머15_A기준선/scripts/fetch_model.sh` 다(페이로드에는 싣지 않았다). 사용법은 `fetch_model.sh <repo> <dest> <metadata.json> [expected_revision]` 이고, 리비전을 고정해 `https://huggingface.co/<repo>/resolve/<revision>/<file>` 을 curl 로 받은 뒤 LFS 파일의 SHA-256 을 대조한다. 실제로 넘긴 인자 줄은 확인하지 못했다. 위 저장소·리비전과 `<manifest.nas_model_path>/meta-models/` 아래 경로를 넣는 것은 추론이다. 스크립트가 없는 수신자는 다른 도구로 받아도 되지만 리비전 고정과 SHA-256 대조는 지킨다.

### PLE · 기타 스테이징
해당 없음 — 이 모델 config 에 PLE 키가 없다(00 §0.9 후보 표의 관측). 서빙 yaml 의 `model:` 과 드래프터 경로는 마운트 경로를 그대로 읽는다.

### 네트워크가 필요한 단계
- 가중치 두 벌 다운로드(HF) — 오프라인 대체 = 미리 받아 `<manifest.nas_model_path>` 에 둔다.
- 이미지 빌드 시 NGC 베이스 `nvcr.io/nvidia/pytorch:26.09-py3` pull · vLLM wheel · requirements 설치(Dockerfile) — 오프라인 대체 = 빌드된 이미지를 미리 준비한다.
- 측정 시 GuideLLM 0.8.1 이미지 — 앞선 셀에서 이미지가 없는 버전을 골라 측정이 멈춘 적이 있다(devlog_26122211_뮤즈글리머15_A단계 §시행착오). 미리 받아 둔다.
- 호스트 gpu-unlock 은 빌드 때 외부 바이너리를 받는 비공식 제3자 커널 모듈이다(plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §9. 위험). 수신자가 같은 호스트 상태를 원할 때만 해당하며 사람 검토 대상이다. 이 셀의 기동 조건은 아니다(꺼진 호스트에서 이 셀을 띄운 기록은 없다).
