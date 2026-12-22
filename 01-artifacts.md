# 01 · 실제 사용한 산출물과 재현 절차

## 1.1 적용 판정 표
> 기계가 적용 증거(빌드 원장 · 원장이 없으면 라벨된 재구성) × 파일 × 선언을 대사한 결과다. `artifacts/` 에는 재현 입력과 확인되지 않은 참고 형상도 포함될 수 있다. 파일별 검증 상태와 근거를 아래 표에서 확인한다.

<!-- FACT:slots -->
| 슬롯 | 실림 | 파일 | 신호 | 적용 증거 | 사유 |
|---|---|---|---|---|---|
| `build_patch_post` | 안 실림 | — | 1-signal | build-ledger:docker-image(main-local):sha256:0b2c656c76b461782bb1cb50d89fdbb4b8f6bc57a46409432efe22a018f265ef:/opt/easy-vllm/build_ledger.json · 빌드 시 원장(후속 이미지 층은 별도 관측) | 적용 판정 없음 — 원장 관측(기계 파생) |
| `build_patch_pre` | 안 실림 | — | 2-signal | build-ledger:docker-image(main-local):sha256:0b2c656c76b461782bb1cb50d89fdbb4b8f6bc57a46409432efe22a018f265ef:/opt/easy-vllm/build_ledger.json · 빌드 시 원장(후속 이미지 층은 별도 관측) | 기본 이미지 원장에는 적용된 사전·사후 패치가 관측되지 않았고, 셀 이름의 런타임 패치 파일도 없다. 이는 파생 이미지에 적용이 없다는 증명이 아니다. |
| `build_recipe` | 실림 | `artifacts/build_recipe/Dockerfile.source-build` · `artifacts/build_recipe/requirements.txt` · `artifacts/build_recipe/derivative-0/Dockerfile` · `artifacts/build_recipe/derivative-0/build_patches_src/10-inkling.sh` · `artifacts/build_recipe/derivative-0/build_patches_src/gb10.patch` · `artifacts/build_recipe/derivative-notice-0/LICENSE` · `artifacts/build_recipe/derivative-notice-1/NOTICE.md` | 3-signal | build-ledger:build-ledger.dockerfile | 기본 source-build Dockerfile은 이미지 이력과 전수 일치하지 않는 참고 형상이다. 파생 Dockerfile도 후보이며 원본 정체는 미확인이다. 파생 컨텍스트의 스크립트와 패치는 이미지 내부 사본과 바이트가 일치하지만 이 사실만으로 빌드에서 실행되었거나 필요한지는 확정할 수 없다. |
| `compose` | 실림 | `artifacts/compose/.env.template` · `artifacts/compose/docker-compose.yaml` | 1-signal | file:output/single/docker-compose.yaml | single 서빙 경로의 compose · 러너 · env 형상 후보 — 파일별 측정 당시 바이트 확인 여부와 선택 근거는 검증 표 참조(기계 파생) |
| `fork_pin` | 안 실림 | — | 1-signal | none:.claude/policies/arch_variant_ledger.json | 셀 env 에 VARIANT 줄 없음 = stock(workflow.md §변종 좌표의 거처)(기계 파생) |
| `runtime_patch` | 안 실림 | — | 1-signal | none:output/single/configs/inkling-combo_patch.py | output/single/configs/inkling-combo_patch.py 없음 — arm_patch.sh 는 no-op(런타임 패치 불해당)(기계 파생) |
| `triplet` | 실림 | `artifacts/triplet/.env.inkling-combo` · `artifacts/triplet/inkling-combo.sh` · `artifacts/triplet/inkling-combo.yaml` | 3-signal | file:output/single/configs/inkling-combo.yaml | 트리플렛은 현재 작업트리의 해당 셀 설정·런처·환경 사본이며 측정 당시의 사용 바이트와 일치하는지는 확인되지 않았다. compose도 측정 당시 실행 바이트가 확인되지 않은 참고 형상이다. 수신자는 모델 경로와 메모리 설정을 자기 환경에서 다시 해소해야 한다. |

**레시피 경고 · 실린 리비전**(기계 관측 — 수신자 빌드가 여기서 갈라질 수 있다)

- ⚠ `build_recipe` `output/multi/Dockerfile.source-build` — 실린 바이트(git:ff145454f35cbc7e865ce6b3d21e1979491b9a24)가 측정 이미지 docker history 의 RUN·COPY 와 전수 일치하지 않는다(16/19)(이미지 Created 2026-12-18T04:25:17Z · 실린 개정 커밋 2026-12-09T21:02:58Z · 이 체크아웃 통로 `output/single/Dockerfile.source-build` 의 파일이 아니다)
- ⚠ `build_recipe` `output/single/requirements.txt` — 이미지 안 COPY 대상 바이트가 실린 작업트리 바이트와 다르다(일치하는 개정 없음)(이미지 Created 2026-12-18T04:25:17Z · 마지막 커밋 2026-12-09T05:25:17Z)
- `build_recipe` `output/multi/Dockerfile.source-build`(이 체크아웃 통로 `output/single/Dockerfile.source-build` 대신) 실린 리비전: 커밋 `ff145454f35c` · 선택 방법 `git log --all -- output/*/Dockerfile.source-build · ff145454f35c:output/multi/Dockerfile.source-build 가 docker history RUN·COPY 와 가장 잘 맞는 이력 개정(16/19 · 전수 일치 개정 없음 · 불일치 레시피에만: RUN echo "ERROR: source-build key (26.09-py3 x vLLM 0.35.0) has NO validated patch set." && echo " -> this is UNVALIDATE \| 이미지에만: RUN cd /workspace/vllm-src && bash /opt/inkling/10-inkling.sh \| 이미지에만: COPY build_patches_src/ /opt/inkling/ · 작업트리 14/21) — 이 체크아웃 통로(output/single/Dockerfile.source-build) 밖 — 이 개정의 바이트를 싣는다(git cat-file)` · docker history 대조 16/19 · 실린 바이트 `git:ff145454f35cbc7e865ce6b3d21e1979491b9a24` · 쓰인 바이트임을 관측으로 확인 아니오
- `build_recipe` `output/single/requirements.txt` 실린 리비전: 리비전 미특정 · 선택 방법 `worktree(이미지 안 바이트와 다르고 이미지 Created 이전 개정도 같지 않다 — recipe_vs_image 경고 · 이미지 sha256 74a244e16e40d83c)` · docker history 대조 없음 · 실린 바이트 `worktree` · 쓰인 바이트임을 관측으로 확인 아니오
- `compose` `output/single/docker-compose.yaml` 실린 리비전: 리비전 미특정 · 선택 방법 `worktree(mtime 2026-12-17T05:00:22Z ≤ 측정 2026-12-18T05:13:56Z(sweep_index.generated_utc) · 측정 전 마지막 커밋 24868afe377a 와 다르다 — 측정 당시 바이트는 미검증)` · docker history 대조 없음 · 실린 바이트 `worktree` · 근거 `mtime≤measured` · 쓰인 바이트임을 관측으로 확인 아니오

**싣지 않은 파일**(슬롯별 사유 — 빌드 때 skip 된 패치는 아래 적용 집합 표에 있다)

- `build_patch_post` known-non-patch 1건: `.gitkeep`
- `build_patch_pre` known-non-patch 1건: `.gitkeep`
- `compose` `arm_patch.sh` — `not-armed(output/single/configs/inkling-combo_patch.py 없음(CONFIG_FILE) — arm_patch.sh 는 no-op · arm_patch.sh 측정 당시 개정(c8bb20e77e52) `_cfg=` 키 체인 RUNTIME_PATCH_STEM > CONFIG_FILE > 'default')`

**파일별 검증 · 관련성**(`generated-unverified` = 실행 검증되지 않은 생성물 — 파일 첫 줄 경고 · PAYLOAD 파일 기록과 같은 표시 · 관련성 = ① 패치 선언 대상 × 모델 config ② 엔진 로그 발화 서명 — 둘 다 관측일 때만 required/inactive-inferred)

| 슬롯 | 파일 | 검증 | 검증 근거 | 관련성 | 관련성 근거 |
|---|---|---|---|---|---|
| `build_recipe` | `artifacts/build_recipe/Dockerfile.source-build` | `generated-unverified` · renderer | 실린 Dockerfile.source-build(git:ff145454f35cbc7e865ce6b3d21e1979491b9a24) · docker history RUN·COPY 16/19 일치 — Dockerfile 전체 원본 바이트의 동일성은 확인하지 못했다(_select_dockerfile · git log --all -- output/*/Dockerfile.source-build · ff145454f35c:output/multi/Dockerfile.source-build 가 docker history RUN·COPY 와 가장 잘 맞는 이력 개정(16/19 · 전수 일치 개정 없음 · 불일치 레시피에만: RUN echo "ERROR: source-build key (26.09-py3 x vLLM 0.35.0) has NO validated patch set." && echo " -> this is UNVALIDATE \| 이미지에만: RUN cd /workspace/vllm-src && bash /opt/inkling/10-inkling.sh \| 이미지에만: COPY build_patches_src/ /opt/inkling/ · 작업트리 14/21) — 이 체크아웃 통로(output/single/Dockerfile.source-build) 밖 — 이 개정의 바이트를 싣는다(git cat-file)) | `unknown` | 파일의 실행 당시 바이트가 확인되지 않았다(generated-unverified · 생성 renderer) — 이 표시만으로 경로 실행 여부나 필요 여부를 판정하지 않는다(참고 형상) |
| `build_recipe` | `artifacts/build_recipe/requirements.txt` | `generated-unverified` · renderer | 실린 requirements.txt(worktree · sha256 347ce61d3390a2cb)이 측정 이미지 안 COPY 대상 바이트와 다르다 — 이 이미지를 지은 바이트임을 관측으로 확인하지 못했다(참고 형상)(_select_copied · worktree(이미지 안 바이트와 다르고 이미지 Created 이전 개정도 같지 않다 — recipe_vs_image 경고 · 이미지 sha256 74a244e16e40d83c)) | `unknown` | 파일의 실행 당시 바이트가 확인되지 않았다(generated-unverified · 생성 renderer) — 이 표시만으로 경로 실행 여부나 필요 여부를 판정하지 않는다(참고 형상) |
| `build_recipe` | `artifacts/build_recipe/derivative-0/Dockerfile` | `generated-unverified` · renderer | 사람이 지정한 파생 Dockerfile 후보 — 측정 당시 빌드 원본 여부는 미확인 | `unknown` | 파생 빌드 후보 또는 이미지 안 파일 사본 — 바이트 일치는 해당 빌드에서의 실행·필요성을 증명하지 않는다 |
| `build_recipe` | `artifacts/build_recipe/derivative-0/build_patches_src/10-inkling.sh` | `verified` · renderer | 측정 이미지 /opt/inkling/10-inkling.sh 추출 바이트와 일치; 빌드 입력 경로 및 실행 여부는 미확인 | `unknown` | 파생 빌드 후보 또는 이미지 안 파일 사본 — 바이트 일치는 해당 빌드에서의 실행·필요성을 증명하지 않는다 |
| `build_recipe` | `artifacts/build_recipe/derivative-0/build_patches_src/gb10.patch` | `verified` · renderer | 측정 이미지 /opt/inkling/gb10.patch 추출 바이트와 일치; 빌드 입력 경로 및 실행 여부는 미확인 | `unknown` | 파생 빌드 후보 또는 이미지 안 파일 사본 — 바이트 일치는 해당 빌드에서의 실행·필요성을 증명하지 않는다 |
| `build_recipe` | `artifacts/build_recipe/derivative-notice-0/LICENSE` | `verified` · renderer | 명시된 고지 원본과 바이트 일치; 이미지 바이트나 빌드 실행 여부는 미확인 | `unknown` | 명시된 고지 원본과 일치 — 이미지 바이트나 빌드 실행 여부는 미확인 |
| `build_recipe` | `artifacts/build_recipe/derivative-notice-1/NOTICE.md` | `verified` · renderer | 명시된 고지 원본과 바이트 일치; 이미지 바이트나 빌드 실행 여부는 미확인 | `unknown` | 명시된 고지 원본과 일치 — 이미지 바이트나 빌드 실행 여부는 미확인 |
| `compose` | `artifacts/compose/.env.template` | `generated-unverified` · renderer | 환경값을 치환한 형상 사본이며 측정 시 실행된 파일 바이트는 확인되지 않았다 | `unknown` | 파일의 실행 당시 바이트가 확인되지 않았다(generated-unverified · 생성 renderer) — 이 표시만으로 경로 실행 여부나 필요 여부를 판정하지 않는다(참고 형상) |
| `compose` | `artifacts/compose/docker-compose.yaml` | `generated-unverified` · renderer | docker-compose.yaml: worktree(mtime 2026-12-17T05:00:22Z ≤ 측정 2026-12-18T05:13:56Z(sweep_index.generated_utc) · 측정 전 마지막 커밋 24868afe377a 와 다르다 — 측정 당시 바이트는 미검증) — 측정 당시 실행 바이트는 별도 관측되지 않았다 | `unknown` | 파일의 실행 당시 바이트가 확인되지 않았다(generated-unverified · 생성 renderer) — 이 표시만으로 경로 실행 여부나 필요 여부를 판정하지 않는다(참고 형상) |
| `triplet` | `artifacts/triplet/.env.inkling-combo` | `generated-unverified` · renderer | 셀 이름의 측정 기록은 이 파일의 당시 바이트를 증명하지 않는다 | `unknown` | 파일의 실행 당시 바이트가 확인되지 않았다(generated-unverified · 생성 renderer) — 이 표시만으로 경로 실행 여부나 필요 여부를 판정하지 않는다(참고 형상) |
| `triplet` | `artifacts/triplet/inkling-combo.sh` | `generated-unverified` · renderer | 셀 이름의 측정 기록은 이 파일의 당시 바이트를 증명하지 않는다 | `unknown` | 파일의 실행 당시 바이트가 확인되지 않았다(generated-unverified · 생성 renderer) — 이 표시만으로 경로 실행 여부나 필요 여부를 판정하지 않는다(참고 형상) |
| `triplet` | `artifacts/triplet/inkling-combo.yaml` | `generated-unverified` · renderer | 셀 이름의 측정 기록은 이 파일의 당시 바이트를 증명하지 않는다 | `unknown` | 파일의 실행 당시 바이트가 확인되지 않았다(generated-unverified · 생성 renderer) — 이 표시만으로 경로 실행 여부나 필요 여부를 판정하지 않는다(참고 형상) |
<!-- /FACT:slots -->

<!-- FACT:applied_set -->
**적용 집합** — 상태 `observed` · 출처 `docker-image(main-local):sha256:0b2c656c76b461782bb1cb50d89fdbb4b8f6bc57a46409432efe22a018f265ef:/opt/easy-vllm/build_ledger.json · 빌드 시 원장(후속 이미지 층은 별도 관측)`

| 단계 | 파일 | 결과 | 결과 출처 | 사유 | 실림 | model-trigger |
|---|---|---|---|---|---|---|
| inline | `strip-hoist` | skipped | build-ledger | register_opaque_type accepts hoist / opaque_object 부재 | 안 실림 | — |

**결과 출처 범례**

- `build-ledger` — 이미지 안 빌드 원장이 적용 결과를 기록했다(관측)

**판정 근거**(패치별 — artifacts 가 판정에 쓴 관측 · 스크립트 바이트 정체 = 실린 바이트가 측정 이미지에 구워진 바이트인가)

| 파일 | 스크립트 바이트 정체 | 이미지 사본 sha256 | 적용 표지(상태 찾음/선언) | 정적 규칙 | 원장 분류 |
|---|---|---|---|---|---|
| `strip-hoist` | — | — | — | — | status-file |

**원장 탐침**(순위: attestation → 메인 로컬 이미지 → 재구성)

| 순위 | 결과 | 대상 |
|---|---|---|
| attestation | absent | output/single/benchlog/attestation_inkling-combo.json(부재) |
| local-image | observed | sha256:0b2c656c76b461782bb1cb50d89fdbb4b8f6bc57a46409432efe22a018f265ef |
<!-- /FACT:applied_set -->

## 1.2 슬롯별 적용 사유
> 이 절이 답하는 질문: 실린 산출물 하나하나는 무엇을 고치며, 왜 이 셀에 필요했고, 이 셀에서 실제로 발화했으며, 언제 불필요해지는가?

### build_recipe

기본 source-build Dockerfile은 이미지 이력과 전수 일치하지 않는 참고 형상이다. 파생 Dockerfile도 후보이며 원본 정체는 미확인이다. 파생 컨텍스트의 스크립트와 패치는 이미지 내부 사본과 바이트가 일치하지만 이 사실만으로 빌드에서 실행되었거나 필요한지는 확정할 수 없다.

Inkling 패치는 vLLM PR 70154와 sxuff의 Apache-2.0 구현을 이식한 것으로 개발 기록에 기재되어 있다. LICENSE와 NOTICE는 별도로 지정한 원본 파일의 바이트를 보존하여 실었다. 이 고지 파일이 이미지에 포함됐거나 빌드에서 실행됐다는 뜻은 아니다. 버전이 달라지면 고정 소스와 패치의 적용 가능성을 다시 점검한다.

### build_patch_pre · build_patch_post · runtime_patch

기본 이미지 원장에는 적용된 사전·사후 패치가 관측되지 않았고, 셀 이름의 런타임 패치 파일도 없다. 이는 파생 이미지에 적용이 없다는 증명이 아니다.

### triplet · compose

트리플렛은 현재 작업트리의 해당 셀 설정·런처·환경 사본이며 측정 당시의 사용 바이트와 일치하는지는 확인되지 않았다. compose도 측정 당시 실행 바이트가 확인되지 않은 참고 형상이다. 수신자는 모델 경로와 메모리 설정을 자기 환경에서 다시 해소해야 한다.

## 1.3 값의 지위표
> 서빙 설정의 노브 **전부**와 기계가 모은 후보 지위다(lockset 출처 · yaml 주석 · 엔진 기본값). 최종 지위는 아래 `kind: value-status` 블록이 정한다. 표의 노브마다 블록이 정확히 하나 있어야 린터를 통과한다.

<!-- FACT:value_status -->
서빙 노브 10개 — 노브마다 `kind: value-status` 블록이 **정확히 1개** 있어야 한다(노브·값은 이 표의 글자 그대로 · 값 칸의 `\|` 는 `|` 로 적는다).

| 노브 | 값 | 후보 지위 | 후보 근거 | yaml 주석 | 출처 |
|---|---|---|---|---|---|
| `gpu-memory-utilization` | 0.85 | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `max-model-len` | 1048576 | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `max-num-seqs` | 1 | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `kv-cache-memory-bytes` | 64424509440 | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `dtype` | bfloat16 | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `kv-cache-dtype` | bfloat16 | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `max-num-batched-tokens` | 4096 | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `speculative-config` | {"method":"dspark","num_speculative_tokens":7,"draft_sample_method":"probabilistic","kv_cache_dtype":"bfloat16"} | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `safetensors-load-strategy` | eager | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `moe-backend` | humming | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
<!-- /FACT:value_status -->

> 이 절이 답하는 질문: 각 서빙 노브의 값은 이 셀에서 어떤 지위인가. 조정됐나, 승계됐나, 음성대조로 일부러 둔 것인가, 엔진 기본값인가, 필요조건인가?

```hint-event
id: V1
kind: value-status
노브: gpu-memory-utilization
값: 0.85
지위: inherited
근거: 현재 YAML 주석에 gmu_source=hand로 기재됐다. 당시 사용 바이트와 독립 조정 이력은 확인되지 않았다.
출처: [artifacts/triplet/inkling-combo.yaml]
```

```hint-event
id: V2
kind: value-status
노브: max-model-len
값: 1048576
지위: inherited
근거: 계획에서 1M을 시도했고 현재 기준·최적화 설정이 같은 값을 보인다. 당시 파일 바이트는 미확인이다.
출처: [plan_26121813_Inkling_단일노드_최적화 §Inkling 2 Mini 단일 GB10 비교]
```

```hint-event
id: V3
kind: value-status
노브: max-num-seqs
값: 1
지위: inherited
근거: 계획에서 동시 요청 1을 기준으로 정했고 현재 기준·최적화 설정도 같은 값을 보인다. 필요조건인지는 확인하지 못했다.
출처: [plan_26121813_Inkling_단일노드_최적화 §Inkling 2 Mini 단일 GB10 비교]
```

```hint-event
id: V4
kind: value-status
노브: kv-cache-memory-bytes
값: 64424509440
지위: inherited
근거: 현재 기준·최적화 설정이 같은 KV 바이트를 보인다. 측정 당시 파일 바이트와 값별 조정 이력은 미확인이다.
출처: [artifacts/triplet/inkling-combo.yaml]
```

```hint-event
id: V5
kind: value-status
노브: dtype
값: bfloat16
지위: inherited
근거: 현재 기준·최적화 설정이 같은 dtype을 보인다. 체크포인트의 혼합 정밀도와 계산 dtype을 구분하며 당시 파일 바이트는 미확인이다.
출처: [artifacts/triplet/inkling-combo.yaml]
```

```hint-event
id: V6
kind: value-status
노브: kv-cache-dtype
값: bfloat16
지위: inherited
근거: 계획에서 BF16 KV를 기준으로 정했고 현재 기준·최적화 설정도 같은 값을 보인다. 당시 파일 바이트는 미확인이다.
출처: [plan_26121813_Inkling_단일노드_최적화 §Inkling 2 Mini 단일 GB10 비교]
```

```hint-event
id: V7
kind: value-status
노브: max-num-batched-tokens
값: 4096
지위: inherited
근거: 현재 기준·최적화 설정이 같은 배치 토큰 값을 보인다. 측정 당시 파일 바이트와 값별 조정 이력은 미확인이다.
출처: [artifacts/triplet/inkling-combo.yaml]
```

```hint-event
id: V8
kind: value-status
노브: speculative-config
값: '{"method":"dspark","num_speculative_tokens":7,"draft_sample_method":"probabilistic","kv_cache_dtype":"bfloat16"}'
지위: inherited
근거: 계획은 DSpark 제안 7개를 기준으로 삼았고 현재 기준·최적화 설정도 이를 보인다. 당시 설정 파일 전체 바이트는 미확인이다.
출처: [plan_26121813_Inkling_단일노드_최적화 §Inkling 2 Mini 단일 GB10 비교]
```

```hint-event
id: V9
kind: value-status
노브: safetensors-load-strategy
값: eager
지위: inherited
근거: 기동 오류 뒤 eager 적재와 compat 경로를 함께 사용했다는 기록이 있다(W1). 단독 효과는 분리되지 않았고 현재 설정 파일의 당시 바이트는 미확인이다.
출처: [testlog_26121817_Inkling_단일노드_검증 §Inkling 2 Mini 검증]
```

```hint-event
id: V10
kind: value-status
노브: moe-backend
값: humming
지위: tuned
근거: 기준 설정과 Humming 선택을 분리 평가한 기록이 있다.
출처: [devlog_26121817_Inkling_최적화 §Inkling 2 Mini 서빙과 최적화]
```

위 값은 현재 설정 후보와 기존 계획·관측 기록을 연결한 것이다. 설정 파일 바이트의 측정 당시 일치는 미확인이며, 승계 분류는 개별 조정 이력과 필요성이 입증됐다는 뜻이 아니다. 용량과 배치 값은 호스트 메모리와 부하에 따라 재산정한다. Humming, 타일 및 초안 연산은 분리 평가되었지만 이 블록은 해당 값의 단독 인과를 주장하지 않는다.

## 1.4 재현 절차
> 셀 실행 기록에서 기계가 파생한 명령 순서와 단계별 소요다. 소요가 `미관측` 인 단계는 시각 기록이 없다는 뜻이다(0 이 아니다). 그 아래는 블랙박스 이벤트 원장에서 이 셀의 행을 기계가 뽑아 기동 시도로 묶은 것이고, 마지막은 측정한 실행의 엔진 로그가 echo 한 env 다(측정 당시 값의 정본).

<!-- FACT:reproduce -->
| 순서 | 단계 | 성공 판정 | 소요 | 관측 구간(UTC) | 소요 출처 | 명령 출처 |
|---|---|---|---|---|---|---|
| 1 | build | 빌드 OK · 이미지 실재 | 층 창 68시간 48분 24초(docker history 첫 층 → 끝 층 CreatedAt · 캐시 재사용 층 포함 — 빌드 소요 아님) | 2026-12-15T07:36:53Z → 2026-12-18T04:25:17Z (layer-window) | docker history --no-trunc --format '{{json .}}' sha256:0b2c656c76b461782bb1cb50d89fdbb4b8f6bc57a46409432efe22a018f265ef · 이미지 history 최신순 비교 범위 27개의 CreatedAt 범위(전체 Dockerfile 층으로 단정하지 않음 · 캐시 재사용 층은 이전 빌드 시각 — 빌드 소요 아님) | reconstructed(build-ledger build_args + compose build 선언/설정(실행 관측 아님)) |
| 2 | serve | health 200 + 추론 1회(스모크 판정) | ≤ 7분 34초(상한)(끝 = 최종 스윕 첫 측정 · 그 전 요청 40건 — 소요 출처 칸) | 2026-12-18T04:59:32Z → 2026-12-18T05:07:06Z (upper) | docs/logs/main/sessions/serve-inkling-combo-20261218T045932Z.json started_utc(측정을 포함하는 세션) → 첫 측정 시각(output/single/benchlog/sweep_261218_inkling-combo/lite_raw_inkling-combo.json measured_utc(호스트 date -u · lite_bench.sh 가 cold 레그 직전에 찍는 측정 시작)) · ⚠ 최종 스윕 기준 — 관측된 serve 세션 경계 안 첫 측정 전 completions 요청 40건 관측(상한 시각 2026-12-18T05:01:56Z~2026-12-18T05:06:38Z · 스모크 최소 추론 1회 초과(요청 목적·앞선 벤치 여부는 미관측) · 세션 docs/logs/main/sessions/serve-inkling-combo-20261218T045932Z.json · 출처 output/single/benchlog/sweep_261218_inkling-combo/lite_engine_head_inkling-combo.log · output/single/benchlog/sweep_261218_inkling-combo/lite_engine_inkling-combo.log 의 POST 접근 줄 × 전후 vLLM 시각 줄(컨테이너 시계 UTC 가정 · 구간을 확인한 요청만, 세션 전체 요청 수 아님)) | derived(스모크 사용법) |
| 3 | bench | 리포트 발행(루브릭 권한 explicit ∧ PASS일 때만 full 인증서) | 6분 50초(최종 스윕 기준 · 그 전 요청 40건 — 소요 출처 칸) | 2026-12-18T05:07:06Z → 2026-12-18T05:13:56Z (exact) | output/single/benchlog/sweep_261218_inkling-combo/lite_raw_inkling-combo.json measured_utc(호스트 date -u · lite_bench.sh 가 cold 레그 직전에 찍는 측정 시작) → sweep_index.generated_utc(호스트 UTC · 두 끝 같은 시계) · ⚠ 최종 스윕 기준 — 관측된 serve 세션 경계 안 첫 측정 전 completions 요청 40건 관측(상한 시각 2026-12-18T05:01:56Z~2026-12-18T05:06:38Z · 스모크 최소 추론 1회 초과(요청 목적·앞선 벤치 여부는 미관측) · 세션 docs/logs/main/sessions/serve-inkling-combo-20261218T045932Z.json · 출처 output/single/benchlog/sweep_261218_inkling-combo/lite_engine_head_inkling-combo.log · output/single/benchlog/sweep_261218_inkling-combo/lite_engine_inkling-combo.log 의 POST 접근 줄 × 전후 vLLM 시각 줄(컨테이너 시계 UTC 가정 · 구간을 확인한 요청만, 세션 전체 요청 수 아님)) | reconstructed(bench json + 측정 도구 원문 lite 인자) |

**빌드 층 시각**(관측 · 소요가 아니라 층 창 — 캐시 재사용 층은 이전 빌드의 시각을 가진다)

- `build` 이미지 층 CreatedAt(docker history): 2026-12-15T07:36:53Z → 2026-12-18T04:25:17Z · 층 27개 · 출처 `docker history --no-trunc --format '{{json .}}' sha256:0b2c656c76b461782bb1cb50d89fdbb4b8f6bc57a46409432efe22a018f265ef` — 측정 이미지 history 최신순에서 후보 단계와 일치한 가장 깊은 층까지의 비교 범위 — 전체 Dockerfile 층이라는 뜻이 아니다 · 캐시 재사용 층은 이전 빌드 시각을 가진다(소요 아님)

**단계별 명령**(기계 파생 — `명령 출처`가 `derived(…)`이면 사용법에서 파생하고 `reconstructed(…)`이면 괄호 안에 명시된 관측, 파일 선언·설정 또는 추론을 조합해 재구성한다. 예를 들어 docker history와 bench JSON은 기록된 관측이며 compose 파일은 선언·설정이다. 설정만으로 과거 compose build 실행 여부는 알 수 없다. 어느 명령도 실행 원문(로그에 남은 줄)은 아니다)

**1. build**

```sh
# 실린 artifacts/build_recipe/Dockerfile.source-build(실린 개정: git:ff145454f35cbc7e865ce6b3d21e1979491b9a24(output/multi/Dockerfile.source-build) — 이미지를 지은 바이트임을 관측으로 확인 못함(docker history RUN·COPY 16/19))를 output/single/Dockerfile.source-build 자리에 두는 재현 예시다(실제 빌드 컨텍스트 아님).
# 독립 재현용 태그를 지정한다. 측정 이미지와 동일한 바이트·후속 빌드 층까지 재현되는지는 별도 검증한다.
mkdir -p output/single/build_patches_src output/single/build_patches   # 빌드 원장 context_inventory.build_patch_pre = ['.gitkeep'] · 빌드 원장 context_inventory.build_patch_post = ['.gitkeep']
docker build -f output/single/Dockerfile.source-build \
  --build-arg BUILD_JOBS=4 \
  --build-arg RAY_REQUIREMENT=ray==2.48.0 \
  --build-arg SM12X_PORT=0 \
  --build-arg SRC_DEPS_AUTHORITY=0 \
  --build-arg TORCH_CUDA_ARCH=12.1 \
  --build-arg VLLM_PRETEND_VERSION=0.35.0 \
  --build-arg VLLM_REF=v0.35.0 \
  --build-arg VLLM_REPO=https://github.com/vllm-project/vllm.git \
  -t "${REPRO_IMAGE_TAG:?set a separate reproduction image tag}" \
  output/single
# 실린 레시피의 이력 출처는 output/multi다. 이 zip 재현 예시는 현재 토폴로지 통로 output/single/를 사용하며 실제 빌드 경로와 동등 여부는 별도 확인한다. 실린 compose 파일만 단독 사용하고 override가 없을 때의 설정을 확인하라. 실제 원본·후속층 실행 경로는 별도 실행 기록에서 확인한다.
```

**2. serve**

```sh
bash .claude/skills/upstream-version-watch/scripts/single_serve_up.sh inkling-combo
```

**3. bench**

```sh
# bench JSON 필드로 복원: backend · model_id→--model · tokenizer_id→--tokenizer · num_prompts · max_concurrency · request_rate · burstiness · 요청당 입출력 길이 = total_*_tokens ÷ completed(나누어떨어질 때만 — 평균이다 · 요청별 길이는 JSON 에 없다) · 나누어떨어지면 `--dataset-name random` 으로 추정했다(측정 전 Git 스냅샷의 코드 형상 기준 · 실제 실행 바이트 미확인).
# JSON 에 없는 인자(--endpoint · --base-url · --ignore-eos · --num-warmups · --temperature · --seed · --random-range-ratio · --trust-remote-code)는 측정 전 Git 스냅샷 코드에서 확인한 후보이며 당시 워킹트리 실행 바이트와 실제 인자는 미확인이다 — level_* = run_bench.sh · lite_cold/lite_warm = lite_bench.sh(.claude/skills/adversarial-benchmark/scripts/) · 셀 스윕 순서 후보는 sweep_bench.sh.
# lite_cold/lite_warm 의 데이터셋 · 부하 인자 후보 = 측정 전 Git 스냅샷 lite_bench.sh@71a9ed185ad8 L296-L302(리터럴 인자만 · 당시 워킹트리 실행 바이트 미확인 · `$변수` 인자는 JSON 필드로 채운다) — `total_*_tokens ÷ completed` 는 실측 토큰(chat 템플릿 포함)이지 인자가 아니다.
# output/single/benchlog/sweep_261218_inkling-combo/lite_cold_inkling-combo.json (date 20261218-050722) · 실측 토큰(chat 템플릿 포함 · total ÷ completed · 인자 아님): 입력 527/1 = 527 · 출력 128/1 = 128 · spec_decode_acceptance_length 2.08065(이 레그 JSON) · 스냅샷 기반 후보(실행 당시 바이트 미확인): warmup=0: lite_bench.sh@71a9ed185ad8 L349 · endpoint: lite_bench.sh@71a9ed185ad8 L189 · base-url: 스냅샷 single Docker 컨테이너 내부 주소 후보
vllm bench serve --backend openai-chat --model Inkling-2-Mini --tokenizer /app/models/Inkling-2-Mini --num-warmups 0 --endpoint /v1/chat/completions --base-url http://localhost:8000 --trust-remote-code --dataset-name random --random-input-len 512 --random-output-len 128 --random-range-ratio 0 --ignore-eos --num-prompts 1 --max-concurrency 1 --request-rate inf
# output/single/benchlog/sweep_261218_inkling-combo/lite_warm_inkling-combo.json (date 20261218-050745) · 실측 토큰(chat 템플릿 포함 · total ÷ completed · 인자 아님): 입력 1581/3 = 527 · 출력 384/3 = 128 · spec_decode_acceptance_length 2.03665(이 레그 JSON) · 스냅샷 기반 후보(실행 당시 바이트 미확인): warmup=1: lite_bench.sh@71a9ed185ad8 L352 · endpoint: lite_bench.sh@71a9ed185ad8 L189 · base-url: 스냅샷 single Docker 컨테이너 내부 주소 후보
vllm bench serve --backend openai-chat --model Inkling-2-Mini --tokenizer /app/models/Inkling-2-Mini --num-warmups 1 --endpoint /v1/chat/completions --base-url http://localhost:8000 --trust-remote-code --dataset-name random --random-input-len 512 --random-output-len 128 --random-range-ratio 0 --ignore-eos --num-prompts 3 --max-concurrency 1 --request-rate inf
```

**슬롯 → 재구성 예시 컨텍스트 매핑**(예시 위치 = `output/<토폴로지>/` · 원천 = 실린 Dockerfile 의 COPY · compose 설정; 실제 실행 경로는 별도 기록 확인) — 재구성 예시 통로 `artifacts/build_recipe/derivative-0/` · `output/single/`(실제 원본·후속층의 빌드 경로 증명 아님 · 별도 실행 기록 확인)

| zip 경로 | 빌드 컨텍스트 자리 | 근거 |
|---|---|---|
| `artifacts/triplet/.env.inkling-combo` | `envs/.env.inkling-combo` | compose env_file envs/.env.${CONFIG_FILE}(셀 env) |
| `artifacts/triplet/inkling-combo.sh` | `configs/inkling-combo.sh` | compose volumes ./configs:/app/configs |
| `artifacts/triplet/inkling-combo.yaml` | `configs/inkling-combo.yaml` | compose volumes ./configs:/app/configs |
| `artifacts/build_recipe/Dockerfile.source-build` | `output/single/Dockerfile.source-build` | 이 zip 재현 예시: docker build -f output/single/Dockerfile.source-build · 컨텍스트 output/single(현재 토폴로지 통로; 실린 바이트 이력 출처 output/multi/Dockerfile.source-build). 실린 compose 파일만 단독 사용하고 override가 없는 구성은 output/single/의 기본 통로와 대조한다. 실제 원본·후속층 실행 경로는 별도 실행 기록에서 확인한다. |
| `artifacts/build_recipe/requirements.txt` | `output/single/requirements.txt` | Dockerfile.source-build COPY requirements.txt |
| `artifacts/build_recipe/derivative-0/Dockerfile` | `artifacts/build_recipe/derivative-0/Dockerfile` | 명시적 파생 Dockerfile 후보 기반 재현 예시; 원래 빌드 컨텍스트 정체는 미확인 |
| `artifacts/build_recipe/derivative-0/build_patches_src/10-inkling.sh` | `artifacts/build_recipe/derivative-0/build_patches_src/10-inkling.sh` | 명시적 파생 Dockerfile 후보 기반 재현 예시; 원래 빌드 컨텍스트 정체는 미확인 |
| `artifacts/build_recipe/derivative-0/build_patches_src/gb10.patch` | `artifacts/build_recipe/derivative-0/build_patches_src/gb10.patch` | 명시적 파생 Dockerfile 후보 기반 재현 예시; 원래 빌드 컨텍스트 정체는 미확인 |
| `artifacts/build_recipe/derivative-notice-0/LICENSE` | — | 빌드 컨텍스트 입력 아님(Dockerfile COPY · compose 참조 밖) |
| `artifacts/build_recipe/derivative-notice-1/NOTICE.md` | — | 빌드 컨텍스트 입력 아님(Dockerfile COPY · compose 참조 밖) |
| `artifacts/compose/.env.template` | `.env` | compose 변수치환 프로젝트 .env(${…} 참조) |
| `artifacts/compose/docker-compose.yaml` | `docker-compose.yaml` | compose 파일(빌드 컨텍스트 루트) |
| (실린 파일 없음 — 빈 디렉터리 생성) | `output/single/build_patches_src/` | Dockerfile.source-build COPY build_patches_src/ · 실린 패치 없음 — 빈 디렉터리를 만든다(없으면 COPY 단계에서 빌드가 멈춘다) · 빌드 원장 context_inventory.build_patch_pre = ['.gitkeep'] |
| (실린 파일 없음 — 빈 디렉터리 생성) | `output/single/build_patches/` | Dockerfile.source-build COPY build_patches/ · 실린 패치 없음 — 빈 디렉터리를 만든다(없으면 COPY 단계에서 빌드가 멈춘다) · 빌드 원장 context_inventory.build_patch_post = ['.gitkeep'] |

**기동 성공 판정(관측 · 발행 자격)**: health 200 = true · 추론 1회 = true · 근거 `output/single/benchlog/sweep_261218_inkling-combo/level_01/post_health_inkling-combo.json` · `output/single/benchlog/sweep_261218_inkling-combo/level_01/guidellm_inkling-combo.json`
<!-- /FACT:reproduce -->

<!-- FACT:event_timeline -->
**블랙박스 이벤트 90행**(원장에서 이 셀 label·config 에 맞는 행과 그와 시간이 겹치는 같은 노드의 다른 라벨 창 · 시각순 · 기계 발췌 · 라벨 다름(같은 노드 · 창 밖 이 셀 행과 시간이 겹치는 다른 라벨 선언 창) 13행 — 셀 라벨 일치 집계에서 제외(세션·호출 기록의 귀속 확인과 별도))

> **캠페인 경계 미관측** — 재생 모드(캠페인 밖 측정(측정 시점 ACTIVE=_bootstrap · 이 측정의 캠페인 인스턴스 없음)) — 캠페인 선언을 관측하지 못한다 · 경계 미관측 — 라벨(셀 이름)로 묶은 행 전부를 이 셀의 행으로 센다(같은 셀 이름의 앞선 캠페인 행이 섞였을 수 있다)

> **원장 관측 범위**(노드별 첫 행 → 마지막 행 · evidence.event_ledger_spans): main = 2026-12-15T06:49:27Z → 2026-12-22T12:37:35Z(`docs/logs/main/events/2026-12.jsonl` · `docs/logs/main/events/thermal.jsonl` · `docs/logs/main/events/watchdog.jsonl`)

| # | UTC | 노드 | kind | label | 내용 | 출처 |
|---|---|---|---|---|---|---|
| 1 | 2026-12-18T04:59:32Z | main | `budget_declare` | `serve-inkling-combo` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=30147 · weights_mib=18621 · kv_mib=61440 · overhead_mib=14336 · mem_total_mib=124544(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 1/6: budget_renew 4회 · 닫힘 budget_clear 2026-12-18T05:14:26Z(선언 후 14m54s) · measured_utc 2026-12-18T05:13:56Z 가 이 창 안(이 측정의 기동) | docs/logs/main/events/2026-12.jsonl:626 |
| 2 | 2026-12-18T04:59:32Z | main | `share_declare` | `inkling-combo` | share_declare · weights_mib=18621 · kv_mib=61440 · mem_total_mib=124544 | docs/logs/main/events/2026-12.jsonl:627 |
| 3 | 2026-12-18T04:59:32Z | main | `serve_start` | — | serve_start · model=Inkling-2-Mini · tensor_parallel_size=1 · topology=single · session=serve-inkling-combo-20261218T045932Z | docs/logs/main/events/2026-12.jsonl:628 |
| 4 | 2026-12-18T04:59:33Z | main | `budget_renew` | `serve-inkling-combo` | budget_renew · floor_mib=30147 · ttl_s=7200 · remaining_before_s=7199 · 창 시작 2026-12-18T04:59:32Z 후 0m01s | docs/logs/main/events/2026-12.jsonl:629 |
| 5 | 2026-12-18T04:59:33Z | main | `share_renew` | `inkling-combo` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:630 |
| 6 | 2026-12-18T04:59:33Z | main | `budget_honored` | `serve-inkling-combo` | budget_honored · floor_mib=30147 · arm_ceiling_mib=27075 · remaining_s=7200 · 창 시작 2026-12-18T04:59:33Z 후 0m00s | docs/logs/main/events/watchdog.jsonl:167 |
| 7 | 2026-12-18T04:59:44Z | main | `engine_log_window_start` | — | 캡처된 엔진 로그의 첫 시각(꼬리 캡처일 수 있다 — 엔진 시작 시각이 아닐 수 있다) · 선언 2026-12-18T04:59:32Z 후 0m12s · 시계: 컨테이너 시각을 UTC 로 읽어 측정 창 [2026-12-18T04:59:32Z, 2026-12-18T05:14:26Z] 안에 드는 것을 확인 | output/single/benchlog/sweep_261218_inkling-combo/lite_engine_inkling-combo.log:45 |
| 8 | 2026-12-18T05:00:16Z | main | `engine_weights_loaded` | — | 가중치 적재 완료 줄 ×2(rank·단계별) · 최장 15.31s · 이 행 = 마지막 줄 | output/single/benchlog/sweep_261218_inkling-combo/lite_engine_inkling-combo.log:104 |
| 9 | 2026-12-18T05:00:17Z | main | `engine_model_loaded` | — | 모델 적재 완료 줄 ×1(rank 별) · 마지막 줄 20.19 GiB · 20.0s | output/single/benchlog/sweep_261218_inkling-combo/lite_engine_inkling-combo.log:111 |
| 10 | 2026-12-18T05:00:42Z | main | `engine_kv_cache_sized` | — | GPU KV cache 1,414,155 tokens · 요청당 1,048,576 tokens 기준 최대 동시성 1.35x | output/single/benchlog/sweep_261218_inkling-combo/lite_engine_inkling-combo.log:121 |
| 11 | 2026-12-18T05:00:43Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=61565 · rate_mib_s=31022 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-inkling-combo 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-18T04:59:32Z 후 1m11s) | docs/logs/main/events/watchdog.jsonl:168 |
| 12 | 2026-12-18T05:01:47Z | main | `engine_init_done` | — | 엔진 초기화(profile·KV 할당·warmup) 90.79s | output/single/benchlog/sweep_261218_inkling-combo/lite_engine_inkling-combo.log:140 |
| 13 | 2026-12-18T05:01:48Z | main | `server_starting` | — | API 서버 기동 — 이 측정 창 선언 2026-12-18T04:59:32Z 후 2m16s · 캡처 로그 첫 시각 2026-12-18T04:59:44Z 후 2m04s | output/single/benchlog/sweep_261218_inkling-combo/lite_engine_inkling-combo.log:146 |
| 14 | 2026-12-18T05:07:45Z | main | `budget_renew` | `serve-inkling-combo` | budget_renew · floor_mib=30147 · ttl_s=7200 · remaining_before_s=6708 · 창 시작 2026-12-18T04:59:32Z 후 8m13s | docs/logs/main/events/2026-12.jsonl:631 |
| 15 | 2026-12-18T05:09:54Z | main | `budget_renew` | `serve-inkling-combo` | budget_renew · floor_mib=30147 · ttl_s=7200 · remaining_before_s=7071 · 창 시작 2026-12-18T04:59:32Z 후 10m22s | docs/logs/main/events/2026-12.jsonl:632 |
| 16 | 2026-12-18T05:11:52Z | main | `budget_renew` | `serve-inkling-combo` | budget_renew · floor_mib=30147 · ttl_s=7200 · remaining_before_s=7082 · 창 시작 2026-12-18T04:59:32Z 후 12m20s | docs/logs/main/events/2026-12.jsonl:633 |
| 17 | 2026-12-18T05:14:26Z | main | `share_clear` | `inkling-combo` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:634 |
| 18 | 2026-12-18T05:14:26Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-inkling-combo 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-18T04:59:32Z 후 14m54s) | docs/logs/main/events/2026-12.jsonl:635 |
| 19 | 2026-12-18T05:14:26Z | main | `serve_stop` | — | serve_stop · model=Inkling-2-Mini · duration_s=894 · session=serve-inkling-combo-20261218T045932Z | docs/logs/main/events/2026-12.jsonl:636 |
| 20 | 2026-12-18T05:14:26Z | main | `budget_declare` | `serve-inkling-base` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=30147 · weights_mib=18621 · kv_mib=61440 · overhead_mib=14336 · mem_total_mib=124544(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 라벨 다름: `serve-inkling-base` — 같은 노드 · 이 셀 라벨(`inkling-combo`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) · budget_renew 1회 · 닫힘 budget_clear 2026-12-18T05:18:44Z(선언 후 4m18s) · measured_utc 2026-12-18T05:13:56Z 는 이 창 밖(측정 뒤) | docs/logs/main/events/2026-12.jsonl:637 |
| 21 | 2026-12-18T05:14:27Z | main | `budget_renew` | `serve-inkling-base` | budget_renew · floor_mib=30147 · ttl_s=7200 · remaining_before_s=7199 · 창 시작 2026-12-18T05:14:26Z 후 0m01s · 라벨 다름: `serve-inkling-base` — 같은 노드 · 이 셀 라벨(`inkling-combo`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/2026-12.jsonl:640 |
| 22 | 2026-12-18T05:18:44Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-inkling-base 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-18T05:14:26Z 후 4m18s) · 라벨 다름: `serve-inkling-base` — 같은 노드 · 이 셀 라벨(`inkling-combo`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/2026-12.jsonl:643 |
| 23 | 2026-12-18T05:18:45Z | main | `budget_declare` | `serve-inkling-combo` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=30147 · weights_mib=18621 · kv_mib=61440 · overhead_mib=14336 · mem_total_mib=124544(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 2/6: budget_renew 1회 · 닫힘 budget_clear 2026-12-18T05:22:48Z(선언 후 4m03s) · measured_utc 2026-12-18T05:13:56Z 는 이 창 밖(다른 기동 · 측정 뒤 — 이 측정과 무관할 수 있다) | docs/logs/main/events/2026-12.jsonl:645 |
| 24 | 2026-12-18T05:18:45Z | main | `share_declare` | `inkling-combo` | share_declare · weights_mib=18621 · kv_mib=61440 · mem_total_mib=124544 | docs/logs/main/events/2026-12.jsonl:646 |
| 25 | 2026-12-18T05:18:45Z | main | `serve_start` | — | serve_start · model=Inkling-2-Mini · tensor_parallel_size=1 · topology=single · session=serve-inkling-combo-20261218T051845Z | docs/logs/main/events/2026-12.jsonl:647 |
| 26 | 2026-12-18T05:18:46Z | main | `budget_renew` | `serve-inkling-combo` | budget_renew · floor_mib=30147 · ttl_s=7200 · remaining_before_s=7199 · 창 시작 2026-12-18T05:18:45Z 후 0m01s | docs/logs/main/events/2026-12.jsonl:648 |
| 27 | 2026-12-18T05:18:46Z | main | `share_renew` | `inkling-combo` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:649 |
| 28 | 2026-12-18T05:18:46Z | main | `budget_honored` | `serve-inkling-combo` | budget_honored · floor_mib=30147 · arm_ceiling_mib=27075 · remaining_s=7200 · 창 시작 2026-12-18T05:18:46Z 후 0m00s | docs/logs/main/events/watchdog.jsonl:172 |
| 29 | 2026-12-18T05:20:07Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=38239 · rate_mib_s=48095 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-inkling-combo 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-18T05:18:45Z 후 1m22s) | docs/logs/main/events/watchdog.jsonl:173 |
| 30 | 2026-12-18T05:22:48Z | main | `share_clear` | `inkling-combo` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:650 |
| 31 | 2026-12-18T05:22:48Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-inkling-combo 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-18T05:18:45Z 후 4m03s) | docs/logs/main/events/2026-12.jsonl:651 |
| 32 | 2026-12-18T05:22:48Z | main | `serve_stop` | — | serve_stop · model=Inkling-2-Mini · duration_s=243 · session=serve-inkling-combo-20261218T051845Z | docs/logs/main/events/2026-12.jsonl:652 |
| 33 | 2026-12-18T05:22:48Z | main | `budget_none` | — | budget_none · arm_ceiling_mib=999999999 · 귀속 불명(선언 창 경계 또는 관측 공백) | docs/logs/main/events/watchdog.jsonl:174 |
| 34 | 2026-12-18T05:22:49Z | main | `budget_honored` | `serve-inkling-base` | budget_honored · floor_mib=30147 · arm_ceiling_mib=27075 · remaining_s=7200 · 창 시작 2026-12-18T05:22:49Z 후 0m00s · 라벨 다름: `serve-inkling-base` — 같은 노드 · 이 셀 라벨(`inkling-combo`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/watchdog.jsonl:175 |
| 35 | 2026-12-18T05:24:08Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=40635 · rate_mib_s=48990 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-inkling-base 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-18T05:22:49Z 후 1m19s) · 라벨 다름: `serve-inkling-base` — 같은 노드 · 이 셀 라벨(`inkling-combo`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/watchdog.jsonl:176 |
| 36 | 2026-12-18T05:28:43Z | main | `budget_declare` | `serve-inkling-combo` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=30147 · weights_mib=18621 · kv_mib=61440 · overhead_mib=14336 · mem_total_mib=124544(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 3/6: budget_renew 1회 · 닫힘 budget_clear 2026-12-18T05:34:03Z(선언 후 5m20s) · measured_utc 2026-12-18T05:13:56Z 는 이 창 밖(다른 기동 · 측정 뒤 — 이 측정과 무관할 수 있다) | docs/logs/main/events/2026-12.jsonl:661 |
| 37 | 2026-12-18T05:28:43Z | main | `share_declare` | `inkling-combo` | share_declare · weights_mib=18621 · kv_mib=61440 · mem_total_mib=124544 | docs/logs/main/events/2026-12.jsonl:662 |
| 38 | 2026-12-18T05:28:43Z | main | `serve_start` | — | serve_start · model=Inkling-2-Mini · tensor_parallel_size=1 · topology=single · session=serve-inkling-combo-20261218T052843Z | docs/logs/main/events/2026-12.jsonl:663 |
| 39 | 2026-12-18T05:28:44Z | main | `budget_renew` | `serve-inkling-combo` | budget_renew · floor_mib=30147 · ttl_s=7200 · remaining_before_s=7199 · 창 시작 2026-12-18T05:28:43Z 후 0m01s | docs/logs/main/events/2026-12.jsonl:664 |
| 40 | 2026-12-18T05:28:44Z | main | `share_renew` | `inkling-combo` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:665 |
| 41 | 2026-12-18T05:30:06Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=52445 · rate_mib_s=40238 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-inkling-combo 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-18T05:28:43Z 후 1m23s) | docs/logs/main/events/watchdog.jsonl:177 |
| 42 | 2026-12-18T05:34:03Z | main | `share_clear` | `inkling-combo` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:666 |
| 43 | 2026-12-18T05:34:03Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-inkling-combo 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-18T05:28:43Z 후 5m20s) | docs/logs/main/events/2026-12.jsonl:667 |
| 44 | 2026-12-18T05:34:03Z | main | `serve_stop` | — | serve_stop · model=Inkling-2-Mini · duration_s=320 · session=serve-inkling-combo-20261218T052843Z | docs/logs/main/events/2026-12.jsonl:668 |
| 45 | 2026-12-18T05:34:03Z | main | `budget_declare` | `serve-inkling-base` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=30147 · weights_mib=18621 · kv_mib=61440 · overhead_mib=14336 · mem_total_mib=124544(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 라벨 다름: `serve-inkling-base` — 같은 노드 · 이 셀 라벨(`inkling-combo`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) · budget_renew 1회 · 닫힘 budget_clear 2026-12-18T05:44:21Z(선언 후 10m18s) · measured_utc 2026-12-18T05:13:56Z 는 이 창 밖(측정 뒤) | docs/logs/main/events/2026-12.jsonl:669 |
| 46 | 2026-12-18T05:34:04Z | main | `budget_renew` | `serve-inkling-base` | budget_renew · floor_mib=30147 · ttl_s=7200 · remaining_before_s=7199 · 창 시작 2026-12-18T05:34:03Z 후 0m01s · 라벨 다름: `serve-inkling-base` — 같은 노드 · 이 셀 라벨(`inkling-combo`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/2026-12.jsonl:672 |
| 47 | 2026-12-18T05:44:21Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-inkling-base 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-18T05:34:03Z 후 10m18s) · 라벨 다름: `serve-inkling-base` — 같은 노드 · 이 셀 라벨(`inkling-combo`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/2026-12.jsonl:675 |
| 48 | 2026-12-18T05:44:22Z | main | `budget_declare` | `serve-inkling-combo` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=30147 · weights_mib=18621 · kv_mib=61440 · overhead_mib=14336 · mem_total_mib=124544(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 4/6: budget_renew 1회 · 닫힘 budget_clear 2026-12-18T05:53:34Z(선언 후 9m12s) · measured_utc 2026-12-18T05:13:56Z 는 이 창 밖(다른 기동 · 측정 뒤 — 이 측정과 무관할 수 있다) | docs/logs/main/events/2026-12.jsonl:677 |
| 49 | 2026-12-18T05:44:22Z | main | `share_declare` | `inkling-combo` | share_declare · weights_mib=18621 · kv_mib=61440 · mem_total_mib=124544 | docs/logs/main/events/2026-12.jsonl:678 |
| 50 | 2026-12-18T05:44:22Z | main | `serve_start` | — | serve_start · model=Inkling-2-Mini · tensor_parallel_size=1 · topology=single · session=serve-inkling-combo-20261218T054422Z | docs/logs/main/events/2026-12.jsonl:679 |
| 51 | 2026-12-18T05:44:22Z | main | `budget_renew` | `serve-inkling-combo` | budget_renew · floor_mib=30147 · ttl_s=7200 · remaining_before_s=7200 · 창 시작 2026-12-18T05:44:22Z 후 0m00s | docs/logs/main/events/2026-12.jsonl:680 |
| 52 | 2026-12-18T05:44:22Z | main | `share_renew` | `inkling-combo` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:681 |
| 53 | 2026-12-18T05:44:22Z | main | `budget_honored` | `serve-inkling-combo` | budget_honored · floor_mib=30147 · arm_ceiling_mib=27075 · remaining_s=7200 · 창 시작 2026-12-18T05:44:22Z 후 0m00s | docs/logs/main/events/watchdog.jsonl:181 |
| 54 | 2026-12-18T05:44:59Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=98777 · rate_mib_s=19421 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-inkling-combo 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-18T05:44:22Z 후 0m37s) | docs/logs/main/events/watchdog.jsonl:182 |
| 55 | 2026-12-18T05:45:44Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=62900 · rate_mib_s=29207 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-inkling-combo 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-18T05:44:22Z 후 1m22s) | docs/logs/main/events/watchdog.jsonl:183 |
| 56 | 2026-12-18T05:53:34Z | main | `share_clear` | `inkling-combo` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:682 |
| 57 | 2026-12-18T05:53:34Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-inkling-combo 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-18T05:44:22Z 후 9m12s) | docs/logs/main/events/2026-12.jsonl:683 |
| 58 | 2026-12-18T05:53:34Z | main | `serve_stop` | — | serve_stop · model=Inkling-2-Mini · duration_s=552 · session=serve-inkling-combo-20261218T054422Z | docs/logs/main/events/2026-12.jsonl:684 |
| 59 | 2026-12-18T05:53:34Z | main | `budget_none` | — | budget_none · arm_ceiling_mib=999999999 · 귀속 불명(선언 창 경계 또는 관측 공백) | docs/logs/main/events/watchdog.jsonl:184 |
| 60 | 2026-12-18T05:53:35Z | main | `budget_honored` | `serve-inkling-base` | budget_honored · floor_mib=30147 · arm_ceiling_mib=27075 · remaining_s=7200 · 창 시작 2026-12-18T05:53:35Z 후 0m00s · 라벨 다름: `serve-inkling-base` — 같은 노드 · 이 셀 라벨(`inkling-combo`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/watchdog.jsonl:185 |
| 61 | 2026-12-18T05:54:54Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=32309 · rate_mib_s=48742 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-inkling-base 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-18T05:53:35Z 후 1m19s) · 라벨 다름: `serve-inkling-base` — 같은 노드 · 이 셀 라벨(`inkling-combo`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/watchdog.jsonl:186 |
| 62 | 2026-12-18T06:16:55Z | main | `budget_declare` | `serve-inkling-combo` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=30147 · weights_mib=18621 · kv_mib=61440 · overhead_mib=14336 · mem_total_mib=124544(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 5/6: budget_renew 1회 · 닫힘 budget_clear 2026-12-18T06:37:58Z(선언 후 21m03s) · measured_utc 2026-12-18T05:13:56Z 는 이 창 밖(다른 기동 · 측정 뒤 — 이 측정과 무관할 수 있다) | docs/logs/main/events/2026-12.jsonl:693 |
| 63 | 2026-12-18T06:16:55Z | main | `share_declare` | `inkling-combo` | share_declare · weights_mib=18621 · kv_mib=61440 · mem_total_mib=124544 | docs/logs/main/events/2026-12.jsonl:694 |
| 64 | 2026-12-18T06:16:55Z | main | `serve_start` | — | serve_start · model=Inkling-2-Mini · tensor_parallel_size=1 · topology=single · session=serve-inkling-combo-20261218T061655Z | docs/logs/main/events/2026-12.jsonl:695 |
| 65 | 2026-12-18T06:16:56Z | main | `budget_renew` | `serve-inkling-combo` | budget_renew · floor_mib=30147 · ttl_s=7200 · remaining_before_s=7199 · 창 시작 2026-12-18T06:16:55Z 후 0m01s | docs/logs/main/events/2026-12.jsonl:696 |
| 66 | 2026-12-18T06:16:56Z | main | `share_renew` | `inkling-combo` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:697 |
| 67 | 2026-12-18T06:16:56Z | main | `budget_honored` | `serve-inkling-combo` | budget_honored · floor_mib=30147 · arm_ceiling_mib=27075 · remaining_s=7200 · 창 시작 2026-12-18T06:16:56Z 후 0m00s | docs/logs/main/events/watchdog.jsonl:188 |
| 68 | 2026-12-18T06:17:32Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=99001 · rate_mib_s=19240 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-inkling-combo 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-18T06:16:55Z 후 0m37s) | docs/logs/main/events/watchdog.jsonl:189 |
| 69 | 2026-12-18T06:18:18Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=42364 · rate_mib_s=41551 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-inkling-combo 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-18T06:16:55Z 후 1m23s) | docs/logs/main/events/watchdog.jsonl:190 |
| 70 | 2026-12-18T06:37:58Z | main | `share_clear` | `inkling-combo` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:698 |
| 71 | 2026-12-18T06:37:58Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-inkling-combo 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-18T06:16:55Z 후 21m03s) | docs/logs/main/events/2026-12.jsonl:699 |
| 72 | 2026-12-18T06:37:58Z | main | `serve_stop` | — | serve_stop · model=Inkling-2-Mini · duration_s=1263 · session=serve-inkling-combo-20261218T061655Z | docs/logs/main/events/2026-12.jsonl:700 |
| 73 | 2026-12-18T06:37:58Z | main | `budget_none` | — | budget_none · arm_ceiling_mib=999999999 · 귀속 불명(선언 창 경계 또는 관측 공백) | docs/logs/main/events/watchdog.jsonl:191 |
| 74 | 2026-12-18T06:37:59Z | main | `budget_honored` | `serve-inkling-base` | budget_honored · floor_mib=30147 · arm_ceiling_mib=27075 · remaining_s=7200 · 창 시작 2026-12-18T06:37:59Z 후 0m00s · 라벨 다름: `serve-inkling-base` — 같은 노드 · 이 셀 라벨(`inkling-combo`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/watchdog.jsonl:192 |
| 75 | 2026-12-18T06:38:35Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=100279 · rate_mib_s=17968 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-inkling-base 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-18T06:37:59Z 후 0m36s) · 라벨 다름: `serve-inkling-base` — 같은 노드 · 이 셀 라벨(`inkling-combo`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/watchdog.jsonl:193 |
| 76 | 2026-12-18T06:39:18Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=76275 · rate_mib_s=16973 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-inkling-base 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-18T06:37:59Z 후 1m19s) · 라벨 다름: `serve-inkling-base` — 같은 노드 · 이 셀 라벨(`inkling-combo`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/watchdog.jsonl:194 |
| 77 | 2026-12-18T07:44:56Z | main | `budget_declare` | `serve-inkling-combo` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=30147 · weights_mib=18621 · kv_mib=61440 · overhead_mib=14336 · mem_total_mib=124544(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 6/6: budget_renew 3회 · 닫힘 budget_clear 2026-12-18T09:05:21Z(선언 후 1h20m25s) · measured_utc 2026-12-18T05:13:56Z 는 이 창 밖(다른 기동 · 측정 뒤 — 이 측정과 무관할 수 있다) | docs/logs/main/events/2026-12.jsonl:713 |
| 78 | 2026-12-18T07:44:56Z | main | `share_declare` | `inkling-combo` | share_declare · weights_mib=18621 · kv_mib=61440 · mem_total_mib=124544 | docs/logs/main/events/2026-12.jsonl:714 |
| 79 | 2026-12-18T07:44:56Z | main | `serve_start` | — | serve_start · model=Inkling-2-Mini · tensor_parallel_size=1 · topology=single · session=serve-inkling-combo-20261218T074456Z | docs/logs/main/events/2026-12.jsonl:715 |
| 80 | 2026-12-18T07:44:57Z | main | `budget_renew` | `serve-inkling-combo` | budget_renew · floor_mib=30147 · ttl_s=7200 · remaining_before_s=7199 · 창 시작 2026-12-18T07:44:56Z 후 0m01s | docs/logs/main/events/2026-12.jsonl:716 |
| 81 | 2026-12-18T07:44:57Z | main | `share_renew` | `inkling-combo` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:717 |
| 82 | 2026-12-18T07:45:32Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=98671 · rate_mib_s=19463 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-inkling-combo 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-18T07:44:56Z 후 0m36s) | docs/logs/main/events/watchdog.jsonl:195 |
| 83 | 2026-12-18T07:46:17Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=47788 · rate_mib_s=44811 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-inkling-combo 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-18T07:44:56Z 후 1m21s) | docs/logs/main/events/watchdog.jsonl:196 |
| 84 | 2026-12-18T08:14:57Z | main | `budget_renew` | `serve-inkling-combo` | budget_renew · floor_mib=30147 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T07:44:56Z 후 30m01s | docs/logs/main/events/2026-12.jsonl:718 |
| 85 | 2026-12-18T08:14:57Z | main | `share_renew` | `inkling-combo` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:719 |
| 86 | 2026-12-18T08:44:57Z | main | `budget_renew` | `serve-inkling-combo` | budget_renew · floor_mib=30147 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T07:44:56Z 후 1h00m01s | docs/logs/main/events/2026-12.jsonl:720 |
| 87 | 2026-12-18T08:44:57Z | main | `share_renew` | `inkling-combo` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:721 |
| 88 | 2026-12-18T09:05:21Z | main | `share_clear` | `inkling-combo` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:722 |
| 89 | 2026-12-18T09:05:21Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-inkling-combo 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-18T07:44:56Z 후 1h20m25s) | docs/logs/main/events/2026-12.jsonl:723 |
| 90 | 2026-12-18T09:05:21Z | main | `serve_stop` | — | serve_stop · model=Inkling-2-Mini · duration_s=4825 · session=serve-inkling-combo-20261218T074456Z | docs/logs/main/events/2026-12.jsonl:724 |

**기동 시도**(예산 선언 `budget_declare` 마다 한 시도 · 같은 노드의 이어지는 행과 선언 없는 노드(엔진 로그)의 그 시각 행을 묶었다 · 사살 · 트립 · 거부는 닫힘과 따로 센다 · `measurement` 행은 측정 기록이라 시도로 세지 않는다(위 표에만) — 해석은 저작자 몫)

| 시도 | 노드 | label | 선언(UTC) | 갱신(renew) | 사살 · 트립 · 거부 | 닫힘 | 그 밖 행 |
|---|---|---|---|---|---|---|---|
| 1 | main | `serve-inkling-combo` | 2026-12-18T04:59:32Z | 4회 · 첫 2026-12-18T04:59:33Z | 없음 | `budget_clear` 2026-12-18T05:14:26Z | 13 |
| 2 | main | `serve-inkling-base`(라벨 다름 — 같은 노드 · 이 셀 라벨 아님) | 2026-12-18T05:14:26Z | 1회 · 첫 2026-12-18T05:14:27Z | 없음 | `budget_clear` 2026-12-18T05:18:44Z | 0 |
| 3 | main | `serve-inkling-combo` | 2026-12-18T05:18:45Z | 1회 · 첫 2026-12-18T05:18:46Z | 없음 | `budget_clear` 2026-12-18T05:22:48Z | 7 |
| 4 | main | `serve-inkling-combo` | 2026-12-18T05:28:43Z | 1회 · 첫 2026-12-18T05:28:44Z | 없음 | `budget_clear` 2026-12-18T05:34:03Z | 6 |
| 5 | main | `serve-inkling-base`(라벨 다름 — 같은 노드 · 이 셀 라벨 아님) | 2026-12-18T05:34:03Z | 1회 · 첫 2026-12-18T05:34:04Z | 없음 | `budget_clear` 2026-12-18T05:44:21Z | 0 |
| 6 | main | `serve-inkling-combo` | 2026-12-18T05:44:22Z | 1회 · 첫 2026-12-18T05:44:22Z | 없음 | `budget_clear` 2026-12-18T05:53:34Z | 8 |
| 7 | main | `serve-inkling-combo` | 2026-12-18T06:16:55Z | 1회 · 첫 2026-12-18T06:16:56Z | 없음 | `budget_clear` 2026-12-18T06:37:58Z | 8 |
| 8 | main | `serve-inkling-combo` | 2026-12-18T07:44:56Z | 3회 · 첫 2026-12-18T07:44:57Z | 없음 | `budget_clear` 2026-12-18T09:05:21Z | 9 |
<!-- /FACT:event_timeline -->

<!-- FACT:measurement_env -->
_측정 실행의 env 관측 없음 — 측정 엔진 로그에서 env echo 줄(`<KEY> set by environment to <VALUE>` 등)을 찾지 못했다(evidence.measurement_env_observed · 부재 ≠ 미설정)._
<!-- /FACT:measurement_env -->

> 이 절이 답하는 질문: 수신자가 이 zip 만으로 이 셀을 다시 띄우려면 어떤 순서로 무엇을 하고, 각 단계의 성공을 무엇으로 판정하며, 얼마나 기다려야 하는가?

1. 아래 파생 빌드 후보와 각 COPY 입력의 관측 상태를 확인한다. 후보 Dockerfile이 측정 당시 사용된 원본이라고 단정하지 않는다.
2. 체크포인트와 호스트 메모리 예산을 확보한 뒤 트리플렛을 자기 환경에 맞춘다. health와 추론을 확인한다.
3. 기능 확인 뒤 동일 조건에서 lite와 GuideLLM 반복을 수행한다. 결과는 이 기록의 탐색 측정과 별개로 판정한다.

측정을 포함하는 세션의 선언부터 최종 스윕 첫 측정까지는 7분 34초 이하의 기동 상한이다. 첫 측정 전에 completions 요청 40건이 관측됐으므로 이 상한을 순수 기동 시간으로 읽지 않는다. 요청의 목적과 앞선 벤치 여부는 미관측이다.

위 원장 시도 표에는 8개 선언 창이 있으며 그중 6개는 이 셀 라벨, 2개는 같은 노드의 다른 라벨이다. 캠페인 경계가 관측되지 않아 같은 이름의 다른 작업이 섞였을 가능성을 배제할 수 없다. 이 측정에 속한 첫 창은 닫힘 행까지 관측됐다.

이 첫 창의 호스트 안전 예산은 가중치 18621 MiB, KV 61440 MiB, overhead 14336 MiB, 바닥 30147 MiB를 선언했다. 이는 예산 입력이지 메모리별 실측값이 아니다. 노드 MemTotal 124544 MiB는 러너가 잰 값이며, 엔진의 모델 적재 20.19 GiB 보고는 별도의 관측이다.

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

### 모델 및 권한

사람이 모델 획득을 승인하고 체크포인트를 등록된 모델 루트에 준비한다. 원본 계획은 `thinkingmachines/Inkling-2-Mini`의 스냅샷 `5703cc202c340ac1bfcaa761345d5fd4cfc1d21c`를 선언하고 추가 모델을 다운로드하지 않도록 했다. 이는 계획의 선언이며 로컬 체크포인트 git HEAD는 관측되지 않았다. 경로와 자격증명을 배포 파일에 적지 않는다.

### 빌드 입력 및 여유 메모리

기본 이미지, 파생 빌드 후보, 패치와 라이선스 고지를 대조한다. 파생 파일의 바이트 일치는 그 경로가 당시 실행됐다는 근거가 아니므로 빌드 전에 직접 검증한다. 여유 메모리와 포트 점유를 확인한 뒤 서빙을 시작한다.
