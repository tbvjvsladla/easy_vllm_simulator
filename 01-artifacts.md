# 01 · 실제 사용한 산출물과 재현 절차

## 1.1 적용 판정 표
> 기계가 적용 증거(빌드 원장 · 원장이 없으면 라벨된 재구성) × 파일 × 선언을 대사한 결과다. `artifacts/` 에는 재현 입력과 확인되지 않은 참고 형상도 포함될 수 있다. 파일별 검증 상태와 근거를 아래 표에서 확인한다.

<!-- FACT:slots -->
| 슬롯 | 실림 | 파일 | 신호 | 적용 증거 | 사유 |
|---|---|---|---|---|---|
| `build_patch_post` | 안 실림 | — | 1-signal | build-ledger:docker-image(main-local):sha256:1a896b5765dbf23446cb1697798fd94b7defb1725d10e360390276f58811d8e4:/opt/easy-vllm/build_ledger.json · 빌드 시 원장(후속 이미지 층은 별도 관측) | 적용 판정 없음 — 원장 관측(기계 파생) |
| `build_patch_pre` | 안 실림 | — | 1-signal | build-ledger:docker-image(main-local):sha256:1a896b5765dbf23446cb1697798fd94b7defb1725d10e360390276f58811d8e4:/opt/easy-vllm/build_ledger.json · 빌드 시 원장(후속 이미지 층은 별도 관측) | 적용 판정 없음 — 원장 관측(기계 파생) |
| `build_recipe` | 실림 | `artifacts/build_recipe/Dockerfile.source-build` · `artifacts/build_recipe/requirements.txt` · `artifacts/build_recipe/derivative-0/Dockerfile` · `artifacts/build_recipe/derivative-0/configs/qwen4_mtp_runtime_compat.py` · `artifacts/build_recipe/derivative-1/Dockerfile` · `artifacts/build_recipe/derivative-1/build_patches_src/10-bf16.sh` · `artifacts/build_recipe/derivative-1/build_patches_src/checksums` · `artifacts/build_recipe/derivative-1/build_patches_src/gemm.diff` · `artifacts/build_recipe/derivative-1/build_patches_src/qsa.diff` · `artifacts/build_recipe/derivative-notice-0/vllm-LICENSE` | 3-signal | build-ledger:build-ledger.dockerfile | 세 파일 모두 이미지 안 사본과 바이트가 일치한다. GEMM diff는 SM121 모델 형상 지원을, QSA diff는 SM121 BF16 조건을 다룬다(W2). checksums는 이 두 diff의 입력 검증용이다. 이미지 사본 확인은 적용 또는 독립 재현 성공과 구별한다. 출처는 각각 vLLM PR #71974와 #74416의 계획에 기록된 고정 커밋이다. · 이미지 원본에서 추출한 vLLM 라이선스 고지 사본은 `artifacts/build_recipe/derivative-notice-0/vllm-LICENSE`에 실었다. 이 고지와 수집된 원본의 바이트가 일치하며, 위 표대로 이미지 바이트나 빌드 실행 여부는 이 고지의 판정 범위 밖이다. 파생 diff별 추가 고지가 필요한지는 별도 확인해야 한다. |
| `compose` | 실림 | `artifacts/compose/.env.template` · `artifacts/compose/docker-compose.yaml` | 2-signal | file:output/single/docker-compose.yaml | 서빙 YAML·런처·env와 compose는 경로, 모델 설정, 스위치와 컨테이너 실행 형상을 전달한다. 기능 스모크와 측정의 셀 이름 및 설정값은 관측됐지만, 실린 트리플렛 후보와 compose 재구성 형상이 측정 당시 바이트와 동일한지는 확인되지 않았다. strip-hoist는 원장에서 skipped로 기록됐다. |
| `fork_pin` | 안 실림 | — | 1-signal | none:.claude/policies/arch_variant_ledger.json | 셀 env 에 VARIANT 줄 없음 = stock(workflow.md §변종 좌표의 거처)(기계 파생) |
| `runtime_patch` | 안 실림 | — | 1-signal | none:output/single/configs/qwen4-bf16-both_patch.py | output/single/configs/qwen4-bf16-both_patch.py 없음 — arm_patch.sh 는 no-op(런타임 패치 불해당)(기계 파생) |
| `triplet` | 실림 | `artifacts/triplet/.env.qwen4-bf16-both` · `artifacts/triplet/qwen4-bf16-both.sh` · `artifacts/triplet/qwen4-bf16-both.yaml` · `artifacts/triplet/qwen4_hermes_parser.py` | 2-signal | file:output/single/configs/qwen4-bf16-both.yaml | 셀 id qwen4-bf16-both = 트리플렛 이름(configs/qwen4-bf16-both.yaml · .sh · envs/.env.qwen4-bf16-both)(기계 파생) |

**레시피 경고 · 실린 리비전**(기계 관측 — 수신자 빌드가 여기서 갈라질 수 있다)

- ⚠ `build_recipe` `output/multi/Dockerfile.source-build` — 실린 바이트(git:ff145454f35cbc7e865ce6b3d21e1979491b9a24)가 측정 이미지 docker history 의 RUN·COPY 와 전수 일치하지 않는다(16/22)(이미지 Created 2026-12-17T07:38:54Z · 실린 개정 커밋 2026-12-09T21:02:58Z · 이 체크아웃 통로 `output/single/Dockerfile.source-build` 의 파일이 아니다)
- ⚠ `build_recipe` `output/single/requirements.txt` — 이미지 안 COPY 대상 바이트가 실린 작업트리 바이트와 다르다(일치하는 개정 없음)(이미지 Created 2026-12-17T07:38:54Z · 마지막 커밋 2026-12-09T05:25:17Z)
- `build_recipe` `output/multi/Dockerfile.source-build`(이 체크아웃 통로 `output/single/Dockerfile.source-build` 대신) 실린 리비전: 커밋 `ff145454f35c` · 선택 방법 `git log --all -- output/*/Dockerfile.source-build · ff145454f35c:output/multi/Dockerfile.source-build 가 docker history RUN·COPY 와 가장 잘 맞는 이력 개정(16/22 · 전수 일치 개정 없음 · 불일치 레시피에만: RUN echo "ERROR: source-build key (26.09-py3 x vLLM 0.35.0) has NO validated patch set." && echo " -> this is UNVALIDATE \| 이미지에만: RUN cd /workspace/vllm-src && bash /opt/sm121/10-bf16.sh \| 이미지에만: COPY build_patches_src/ /opt/sm121/ \| 이미지에만: COPY configs/qwen4_mtp_runtime_compat.py /opt/easy-vllm/qwen4_patch.py \| 이미지에만: RUN python3 -c 'import pathlib,sysconfig; pathlib.Path(sysconfig.get_paths()["purelib"], "zzz_qwen4_candidate.pth").writ \| 이미지에만: COPY qwen4_patch.py /opt/easy-vllm/qwen4_patch.py · 작업트리 14/24) — 이 체크아웃 통로(output/single/Dockerfile.source-build) 밖 — 이 개정의 바이트를 싣는다(git cat-file)` · docker history 대조 16/22 · 실린 바이트 `git:ff145454f35cbc7e865ce6b3d21e1979491b9a24` · 쓰인 바이트임을 관측으로 확인 아니오
- `build_recipe` `output/single/requirements.txt` 실린 리비전: 리비전 미특정 · 선택 방법 `worktree(이미지 안 바이트와 다르고 이미지 Created 이전 개정도 같지 않다 — recipe_vs_image 경고 · 이미지 sha256 74a244e16e40d83c)` · docker history 대조 없음 · 실린 바이트 `worktree` · 쓰인 바이트임을 관측으로 확인 아니오
- `compose` `output/single/docker-compose.yaml` 실린 리비전: 리비전 미특정 · 선택 방법 `worktree(mtime 2026-12-17T05:00:22Z ≤ 측정 2026-12-17T10:50:35Z(sweep_index.generated_utc) · 측정 전 마지막 커밋 24868afe377a 와 다르다 — 측정 당시 바이트는 미검증)` · docker history 대조 없음 · 실린 바이트 `worktree` · 근거 `mtime≤measured` · 쓰인 바이트임을 관측으로 확인 아니오

**싣지 않은 파일**(슬롯별 사유 — 빌드 때 skip 된 패치는 아래 적용 집합 표에 있다)

- `build_patch_post` known-non-patch 1건: `.gitkeep`
- `build_patch_pre` known-non-patch 1건: `.gitkeep`
- `compose` `arm_patch.sh` — `not-armed(output/single/configs/qwen4-bf16-both_patch.py 없음(CONFIG_FILE) — arm_patch.sh 는 no-op · arm_patch.sh 측정 당시 개정(c8bb20e77e52) `_cfg=` 키 체인 RUNTIME_PATCH_STEM > CONFIG_FILE > 'default')`

**파일별 검증 · 관련성**(`generated-unverified` = 실행 검증되지 않은 생성물 — 파일 첫 줄 경고 · PAYLOAD 파일 기록과 같은 표시 · 관련성 = ① 패치 선언 대상 × 모델 config ② 엔진 로그 발화 서명 — 둘 다 관측일 때만 required/inactive-inferred)

| 슬롯 | 파일 | 검증 | 검증 근거 | 관련성 | 관련성 근거 |
|---|---|---|---|---|---|
| `build_recipe` | `artifacts/build_recipe/Dockerfile.source-build` | `generated-unverified` · renderer | 실린 Dockerfile.source-build(git:ff145454f35cbc7e865ce6b3d21e1979491b9a24) · docker history RUN·COPY 16/22 일치 — Dockerfile 전체 원본 바이트의 동일성은 확인하지 못했다(_select_dockerfile · git log --all -- output/*/Dockerfile.source-build · ff145454f35c:output/multi/Dockerfile.source-build 가 docker history RUN·COPY 와 가장 잘 맞는 이력 개정(16/22 · 전수 일치 개정 없음 · 불일치 레시피에만: RUN echo "ERROR: source-build key (26.09-py3 x vLLM 0.35.0) has NO validated patch set." && echo " -> this is UNVALIDATE \| 이미지에만: RUN cd /workspace/vllm-src && bash /opt/sm121/10-bf16.sh \| 이미지에만: COPY build_patches_src/ /opt/sm121/ \| 이미지에만: COPY configs/qwen4_mtp_runtime_compat.py /opt/easy-vllm/qwen4_patch.py \| 이미지에만: RUN python3 -c 'import pathlib,sysconfig; pathlib.Path(sysconfig.get_paths()["purelib"], "zzz_qwen4_candidate.pth").writ \| 이미지에만: COPY qwen4_patch.py /opt/easy-vllm/qwen4_patch.py · 작업트리 14/24) — 이 체크아웃 통로(output/single/Dockerfile.source-build) 밖 — 이 개정의 바이트를 싣는다(git cat-file)) | `unknown` | 파일의 실행 당시 바이트가 확인되지 않았다(generated-unverified · 생성 renderer) — 이 표시만으로 경로 실행 여부나 필요 여부를 판정하지 않는다(참고 형상) |
| `build_recipe` | `artifacts/build_recipe/requirements.txt` | `generated-unverified` · renderer | 실린 requirements.txt(worktree · sha256 347ce61d3390a2cb)이 측정 이미지 안 COPY 대상 바이트와 다르다 — 이 이미지를 지은 바이트임을 관측으로 확인하지 못했다(참고 형상)(_select_copied · worktree(이미지 안 바이트와 다르고 이미지 Created 이전 개정도 같지 않다 — recipe_vs_image 경고 · 이미지 sha256 74a244e16e40d83c)) | `unknown` | 파일의 실행 당시 바이트가 확인되지 않았다(generated-unverified · 생성 renderer) — 이 표시만으로 경로 실행 여부나 필요 여부를 판정하지 않는다(참고 형상) |
| `build_recipe` | `artifacts/build_recipe/derivative-0/Dockerfile` | `generated-unverified` · renderer | 사람이 지정한 파생 Dockerfile 후보 — 측정 당시 빌드 원본 여부는 미확인 | `unknown` | 파생 빌드 후보 또는 이미지 안 파일 사본 — 바이트 일치는 해당 빌드에서의 실행·필요성을 증명하지 않는다 |
| `build_recipe` | `artifacts/build_recipe/derivative-0/configs/qwen4_mtp_runtime_compat.py` | `verified` · renderer | 측정 이미지 /opt/easy-vllm/qwen4_patch.py 추출 바이트와 일치; 빌드 입력 경로 및 실행 여부는 미확인 | `unknown` | 파생 빌드 후보 또는 이미지 안 파일 사본 — 바이트 일치는 해당 빌드에서의 실행·필요성을 증명하지 않는다 |
| `build_recipe` | `artifacts/build_recipe/derivative-1/Dockerfile` | `generated-unverified` · renderer | 사람이 지정한 파생 Dockerfile 후보 — 측정 당시 빌드 원본 여부는 미확인 | `unknown` | 파생 빌드 후보 또는 이미지 안 파일 사본 — 바이트 일치는 해당 빌드에서의 실행·필요성을 증명하지 않는다 |
| `build_recipe` | `artifacts/build_recipe/derivative-1/build_patches_src/10-bf16.sh` | `verified` · renderer | 측정 이미지 /opt/sm121/10-bf16.sh 추출 바이트와 일치; 빌드 입력 경로 및 실행 여부는 미확인 | `unknown` | 파생 빌드 후보 또는 이미지 안 파일 사본 — 바이트 일치는 해당 빌드에서의 실행·필요성을 증명하지 않는다 |
| `build_recipe` | `artifacts/build_recipe/derivative-1/build_patches_src/checksums` | `verified` · renderer | 측정 이미지 /opt/sm121/checksums 추출 바이트와 일치; 빌드 입력 경로 및 실행 여부는 미확인 | `unknown` | 파생 빌드 후보 또는 이미지 안 파일 사본 — 바이트 일치는 해당 빌드에서의 실행·필요성을 증명하지 않는다 |
| `build_recipe` | `artifacts/build_recipe/derivative-1/build_patches_src/gemm.diff` | `verified` · renderer | 측정 이미지 /opt/sm121/gemm.diff 추출 바이트와 일치; 빌드 입력 경로 및 실행 여부는 미확인 | `unknown` | 파생 빌드 후보 또는 이미지 안 파일 사본 — 바이트 일치는 해당 빌드에서의 실행·필요성을 증명하지 않는다 |
| `build_recipe` | `artifacts/build_recipe/derivative-1/build_patches_src/qsa.diff` | `verified` · renderer | 측정 이미지 /opt/sm121/qsa.diff 추출 바이트와 일치; 빌드 입력 경로 및 실행 여부는 미확인 | `unknown` | 파생 빌드 후보 또는 이미지 안 파일 사본 — 바이트 일치는 해당 빌드에서의 실행·필요성을 증명하지 않는다 |
| `build_recipe` | `artifacts/build_recipe/derivative-notice-0/vllm-LICENSE` | `verified` · renderer | 명시된 고지 원본과 바이트 일치; 이미지 바이트나 빌드 실행 여부는 미확인 | `unknown` | 명시된 고지 원본과 일치 — 이미지 바이트나 빌드 실행 여부는 미확인 |
| `compose` | `artifacts/compose/.env.template` | `generated-unverified` · renderer | 환경값을 치환한 형상 사본이며 측정 시 실행된 파일 바이트는 확인되지 않았다 | `unknown` | 파일의 실행 당시 바이트가 확인되지 않았다(generated-unverified · 생성 renderer) — 이 표시만으로 경로 실행 여부나 필요 여부를 판정하지 않는다(참고 형상) |
| `compose` | `artifacts/compose/docker-compose.yaml` | `generated-unverified` · renderer | docker-compose.yaml: worktree(mtime 2026-12-17T05:00:22Z ≤ 측정 2026-12-17T10:50:35Z(sweep_index.generated_utc) · 측정 전 마지막 커밋 24868afe377a 와 다르다 — 측정 당시 바이트는 미검증) — 측정 당시 실행 바이트는 별도 관측되지 않았다 | `unknown` | 파일의 실행 당시 바이트가 확인되지 않았다(generated-unverified · 생성 renderer) — 이 표시만으로 경로 실행 여부나 필요 여부를 판정하지 않는다(참고 형상) |
| `triplet` | `artifacts/triplet/.env.qwen4-bf16-both` | `generated-unverified` · renderer | 셀 이름의 측정 기록은 이 파일의 당시 바이트를 증명하지 않는다 | `unknown` | 파일의 실행 당시 바이트가 확인되지 않았다(generated-unverified · 생성 renderer) — 이 표시만으로 경로 실행 여부나 필요 여부를 판정하지 않는다(참고 형상) |
| `triplet` | `artifacts/triplet/qwen4-bf16-both.sh` | `generated-unverified` · renderer | 셀 이름의 측정 기록은 이 파일의 당시 바이트를 증명하지 않는다 | `unknown` | 파일의 실행 당시 바이트가 확인되지 않았다(generated-unverified · 생성 renderer) — 이 표시만으로 경로 실행 여부나 필요 여부를 판정하지 않는다(참고 형상) |
| `triplet` | `artifacts/triplet/qwen4-bf16-both.yaml` | `generated-unverified` · renderer | 셀 이름의 측정 기록은 이 파일의 당시 바이트를 증명하지 않는다 | `unknown` | 파일의 실행 당시 바이트가 확인되지 않았다(generated-unverified · 생성 renderer) — 이 표시만으로 경로 실행 여부나 필요 여부를 판정하지 않는다(참고 형상) |
| `triplet` | `artifacts/triplet/qwen4_hermes_parser.py` | `generated-unverified` · renderer | 셀 이름의 측정 기록은 이 파일의 당시 바이트를 증명하지 않는다 | `unknown` | 파일의 실행 당시 바이트가 확인되지 않았다(generated-unverified · 생성 renderer) — 이 표시만으로 경로 실행 여부나 필요 여부를 판정하지 않는다(참고 형상) |
<!-- /FACT:slots -->

<!-- FACT:applied_set -->
**적용 집합** — 상태 `observed` · 출처 `docker-image(main-local):sha256:1a896b5765dbf23446cb1697798fd94b7defb1725d10e360390276f58811d8e4:/opt/easy-vllm/build_ledger.json · 빌드 시 원장(후속 이미지 층은 별도 관측)`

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
| attestation | absent | output/single/benchlog/attestation_qwen4-bf16-both.json(부재) |
| local-image | observed | sha256:1a896b5765dbf23446cb1697798fd94b7defb1725d10e360390276f58811d8e4 |
<!-- /FACT:applied_set -->

## 1.2 슬롯별 적용 사유
> 이 절이 답하는 질문: 실린 산출물 하나하나는 무엇을 고치며, 왜 이 셀에 필요했고, 이 셀에서 실제로 발화했으며, 언제 불필요해지는가?

### 공유 빌드와 파생층
공유 이미지의 arch-enablement는 이 모델 전용 패치가 아니다. 이미지에 존재하는 후속 BF16 GEMM·QSA 변경은 W2와 testlog_26121719_Qwen4_BF16_디코딩에서 확인한다. 이미지 내부 파일과 수집 파일의 바이트 일치만으로 실제 적용이나 재현을 증명하지 않는다.

### derivative-0/Dockerfile · qwen4_mtp_runtime_compat.py
Dockerfile은 재구성 후보이며 측정 당시 원본 바이트는 미확인이다. 호환 파일은 이미지 내 사본과 바이트가 일치한다. 설정 파서와 MTP override 문제(W1)를 다루지만 파일 일치만으로 실행을 증명하지 않는다. 상위 버전의 공식 지원 여부를 먼저 확인한다.

### derivative-1/Dockerfile · 10-bf16.sh
Dockerfile은 재구성 후보이고 스크립트는 이미지 안 사본과 바이트가 일치한다. 스크립트는 소스 HEAD와 diff 체크섬을 검사하고 두 패치를 적용한 뒤 BF16 SM121 토글을 삽입하고 컴파일한다. testlog의 실제 엔진은 GEMM 등록과 QSA=True를 보고한다. 상위 버전에서 해당 형상을 이미 지원하면 패치 필요성을 재평가한다.

### gemm.diff · qsa.diff · checksums
세 파일 모두 이미지 안 사본과 바이트가 일치한다. GEMM diff는 SM121 모델 형상 지원을, QSA diff는 SM121 BF16 조건을 다룬다(W2). checksums는 이 두 diff의 입력 검증용이다. 이미지 사본 확인은 적용 또는 독립 재현 성공과 구별한다. 출처는 각각 vLLM PR #71974와 #74416의 계획에 기록된 고정 커밋이다.

### vllm-LICENSE
이미지 원본에서 추출한 vLLM 라이선스 고지 사본은 `artifacts/build_recipe/derivative-notice-0/vllm-LICENSE`에 실었다. 이 고지와 수집된 원본의 바이트가 일치하며, 위 표대로 이미지 바이트나 빌드 실행 여부는 이 고지의 판정 범위 밖이다. 파생 diff별 추가 고지가 필요한지는 별도 확인해야 한다.

### compose · 트리플렛
서빙 YAML·런처·env와 compose는 경로, 모델 설정, 스위치와 컨테이너 실행 형상을 전달한다. 기능 스모크와 측정의 셀 이름 및 설정값은 관측됐지만, 실린 트리플렛 후보와 compose 재구성 형상이 측정 당시 바이트와 동일한지는 확인되지 않았다. strip-hoist는 원장에서 skipped로 기록됐다.


## 1.3 값의 지위표
> 서빙 설정의 노브 **전부**와 기계가 모은 후보 지위다(lockset 출처 · yaml 주석 · 엔진 기본값). 최종 지위는 아래 `kind: value-status` 블록이 정한다. 표의 노브마다 블록이 정확히 하나 있어야 린터를 통과한다.

<!-- FACT:value_status -->
서빙 노브 10개 — 노브마다 `kind: value-status` 블록이 **정확히 1개** 있어야 한다(노브·값은 이 표의 글자 그대로 · 값 칸의 `\|` 는 `|` 로 적는다).

| 노브 | 값 | 후보 지위 | 후보 근거 | yaml 주석 | 출처 |
|---|---|---|---|---|---|
| `gpu-memory-utilization` | 0.9 | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `dtype` | bfloat16 | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `kv-cache-dtype` | bfloat16 | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `max-model-len` | 1048576 | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `max-num-seqs` | 1 | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `kv-cache-memory-bytes` | 25769803776 | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `tokenizer` | /app/models/Qwen4-35B-A3B/tokenizer-compat | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `language-model-only` | true | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `engram-config` | {"disk_offload":true} | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
| `speculative-config` | {"method":"mtp","num_speculative_tokens":1} | 후보 없음 | 근거 없음 — 저작자가 판정한다(후보를 지어내지 않는다) | — | serving-yaml |
<!-- /FACT:value_status -->

> 이 절이 답하는 질문: 각 서빙 노브의 값은 이 셀에서 어떤 지위인가. 조정됐나, 승계됐나, 음성대조로 일부러 둔 것인가, 엔진 기본값인가, 필요조건인가?

```hint-event
id: V1
kind: value-status
노브: gpu-memory-utilization
값: 0.9
지위: inherited
근거: 현재 YAML 주석에 gmu_source=hand로 기록됐다. 현재 이전·최종 YAML 모두 0.9이나 당시 파일 바이트는 미확인이다
출처: [artifacts/triplet/qwen4-bf16-both.yaml]
```

```hint-event
id: V2
kind: value-status
노브: dtype
값: bfloat16
지위: inherited
근거: 사용자는 BF16 유지를 지정했다. 최종 YAML은 bfloat16을 명시하고 엔진 dtype도 testlog가 관측했다. 이전 YAML에는 dtype 항목이 없었다
출처: [devlog_26121719_Qwen4_BF16_디코딩 §Qwen4 BF16 디코딩 패치 적용, testlog_26121719_Qwen4_BF16_디코딩 §GB10 단일 노드 Qwen4 BF16 검증]
```

```hint-event
id: V3
kind: value-status
노브: kv-cache-dtype
값: bfloat16
지위: tuned
근거: 앞선 MTP1 비교에서 BF16 KV 24GiB와 FP8 KV 16GiB를 측정했다. dtype과 용량이 함께 바뀌었으므로 최종 BF16 패치 셀에서의 단독 효과는 확정할 수 없다
출처: [testlog_261217_Qwen4_1M_디코드_탐색 §Qwen4, testlog_26121719_Qwen4_BF16_디코딩 §GB10 단일 노드 Qwen4 BF16 검증]
```

```hint-event
id: V4
kind: value-status
노브: max-model-len
값: 1048576
지위: inherited
근거: 계획은 최대 문맥 1048576을 지정한다. 현재 이전·최종 YAML에 같은 값이 있으나 당시 파일 바이트는 미확인이다
출처: [plan_26121716_Qwen4_디코딩_패치_조사 §구현 및 검증 순서]
```

```hint-event
id: V5
kind: value-status
노브: max-num-seqs
값: 1
지위: inherited
근거: 계획은 동시성 1을 지정하고 현재 이전·최종 YAML은 max-num-seqs 1이다. 이 문서만으로 값의 필요조건을 단정하지 않는다
출처: [plan_26121716_Qwen4_디코딩_패치_조사 §구현 및 검증 순서]
```

```hint-event
id: V6
kind: value-status
노브: kv-cache-memory-bytes
값: 25769803776
지위: tuned
근거: 앞선 MTP1 비교에서 BF16 KV 24GiB와 FP8 KV 16GiB를 측정했다. dtype과 용량이 함께 바뀌었으며 용량의 단독 효과는 확인되지 않았다
출처: [testlog_261217_Qwen4_1M_디코드_탐색 §Qwen4, plan_26121716_Qwen4_디코딩_패치_조사 §기준과 목표]
```

```hint-event
id: V7
kind: value-status
노브: tokenizer
값: /app/models/Qwen4-35B-A3B/tokenizer-compat
지위: inherited
근거: 초기 모델 루트의 chat template 부재로 completion 400이었고 tokenizer-compat를 전달한 후 짧은 스모크가 통과했다(W4). 현재 이전·최종 설정의 경로는 같다
출처: [testlog_26121516_Qwen4_035_호환성 §Qwen4-35B-A3B / vLLM 0.35.0 초기 호환성 검사]
```

```hint-event
id: V8
kind: value-status
노브: language-model-only
값: true
지위: inherited
근거: 현재 이전·최종 YAML은 true로 같다. 측정 당시 두 파일의 바이트와 이 값의 독립 변경 이력은 미확인이다
출처: [artifacts/triplet/qwen4-bf16-both.yaml]
```

```hint-event
id: V9
kind: value-status
노브: engram-config
값: '{"disk_offload":true}'
지위: inherited
근거: 계획은 Engram 디스크 오프로드를 지정하고 현재 이전·최종 YAML도 true다. 당시 파일 바이트의 동일성은 미확인이다
출처: [plan_26121716_Qwen4_디코딩_패치_조사 §기준과 목표]
```

```hint-event
id: V10
kind: value-status
노브: speculative-config
값: '{"method":"mtp","num_speculative_tokens":1}'
지위: tuned
근거: MTP 1은 이 형상에서 장문을 우선해 선택했다
출처: [devlog_26121719_Qwen4_BF16_디코딩 §Qwen4 BF16 디코딩 패치 적용]
```

KV 절대량과 메모리 한도는 이 장치에서 사용한 선언값이다. 다른 메모리 구조에는 그대로 옮기지 말고 다시 재야 한다.


## 1.4 재현 절차
> 셀 실행 기록에서 기계가 파생한 명령 순서와 단계별 소요다. 소요가 `미관측` 인 단계는 시각 기록이 없다는 뜻이다(0 이 아니다). 그 아래는 블랙박스 이벤트 원장에서 이 셀의 행을 기계가 뽑아 기동 시도로 묶은 것이고, 마지막은 측정한 실행의 엔진 로그가 echo 한 env 다(측정 당시 값의 정본).

<!-- FACT:reproduce -->
| 순서 | 단계 | 성공 판정 | 소요 | 관측 구간(UTC) | 소요 출처 | 명령 출처 |
|---|---|---|---|---|---|---|
| 1 | build | 빌드 OK · 이미지 실재 | 층 창 48시간 2분 1초(docker history 첫 층 → 끝 층 CreatedAt · 캐시 재사용 층 포함 — 빌드 소요 아님) | 2026-12-15T07:36:53Z → 2026-12-17T07:38:54Z (layer-window) | docker history --no-trunc --format '{{json .}}' sha256:1a896b5765dbf23446cb1697798fd94b7defb1725d10e360390276f58811d8e4 · 이미지 history 최신순 비교 범위 32개의 CreatedAt 범위(전체 Dockerfile 층으로 단정하지 않음 · 캐시 재사용 층은 이전 빌드 시각 — 빌드 소요 아님) | reconstructed(build-ledger build_args + compose build 선언/설정(실행 관측 아님)) |
| 2 | serve | health 200 + 추론 1회(스모크 판정) | ≤ 13분 25초(상한)(끝 = 최종 스윕 첫 측정 · 그 전 요청 3건 — 소요 출처 칸) | 2026-12-17T10:30:08Z → 2026-12-17T10:43:33Z (upper) | docs/logs/main/sessions/serve-qwen4-bf16-both-20261217T103008Z.json started_utc(측정을 포함하는 세션) → 첫 측정 시각(output/single/benchlog/sweep_qwen4_bf16_sm121_261217/lite_raw_qwen4-bf16-both.json measured_utc(호스트 date -u · lite_bench.sh 가 cold 레그 직전에 찍는 측정 시작)) · ⚠ 최종 스윕 기준 — 관측된 serve 세션 경계 안 첫 측정 전 completions 요청 3건 관측(상한 시각 2026-12-17T10:36:25Z~2026-12-17T10:40:00Z · 스모크 최소 추론 1회 초과(요청 목적·앞선 벤치 여부는 미관측) · 세션 docs/logs/main/sessions/serve-qwen4-bf16-both-20261217T103008Z.json · 출처 output/single/benchlog/sweep_qwen4_bf16_sm121_261217/lite_engine_head_qwen4-bf16-both.log · output/single/benchlog/sweep_qwen4_bf16_sm121_261217/lite_engine_qwen4-bf16-both.log 의 POST 접근 줄 × 전후 vLLM 시각 줄(컨테이너 시계 UTC 가정 · 구간을 확인한 요청만, 세션 전체 요청 수 아님)) | derived(스모크 사용법) |
| 3 | bench | 리포트 발행(루브릭 권한 explicit ∧ PASS일 때만 full 인증서) | 7분 2초(최종 스윕 기준 · 그 전 요청 3건 — 소요 출처 칸) | 2026-12-17T10:43:33Z → 2026-12-17T10:50:35Z (exact) | output/single/benchlog/sweep_qwen4_bf16_sm121_261217/lite_raw_qwen4-bf16-both.json measured_utc(호스트 date -u · lite_bench.sh 가 cold 레그 직전에 찍는 측정 시작) → sweep_index.generated_utc(호스트 UTC · 두 끝 같은 시계) · ⚠ 최종 스윕 기준 — 관측된 serve 세션 경계 안 첫 측정 전 completions 요청 3건 관측(상한 시각 2026-12-17T10:36:25Z~2026-12-17T10:40:00Z · 스모크 최소 추론 1회 초과(요청 목적·앞선 벤치 여부는 미관측) · 세션 docs/logs/main/sessions/serve-qwen4-bf16-both-20261217T103008Z.json · 출처 output/single/benchlog/sweep_qwen4_bf16_sm121_261217/lite_engine_head_qwen4-bf16-both.log · output/single/benchlog/sweep_qwen4_bf16_sm121_261217/lite_engine_qwen4-bf16-both.log 의 POST 접근 줄 × 전후 vLLM 시각 줄(컨테이너 시계 UTC 가정 · 구간을 확인한 요청만, 세션 전체 요청 수 아님)) | reconstructed(bench json + 측정 도구 원문 lite 인자) |

**빌드 층 시각**(관측 · 소요가 아니라 층 창 — 캐시 재사용 층은 이전 빌드의 시각을 가진다)

- `build` 이미지 층 CreatedAt(docker history): 2026-12-15T07:36:53Z → 2026-12-17T07:38:54Z · 층 32개 · 출처 `docker history --no-trunc --format '{{json .}}' sha256:1a896b5765dbf23446cb1697798fd94b7defb1725d10e360390276f58811d8e4` — 측정 이미지 history 최신순에서 후보 단계와 일치한 가장 깊은 층까지의 비교 범위 — 전체 Dockerfile 층이라는 뜻이 아니다 · 캐시 재사용 층은 이전 빌드 시각을 가진다(소요 아님)

**단계별 명령**(기계 파생 — `명령 출처`가 `derived(…)`이면 사용법에서 파생하고 `reconstructed(…)`이면 괄호 안에 명시된 관측, 파일 선언·설정 또는 추론을 조합해 재구성한다. 예를 들어 docker history와 bench JSON은 기록된 관측이며 compose 파일은 선언·설정이다. 설정만으로 과거 compose build 실행 여부는 알 수 없다. 어느 명령도 실행 원문(로그에 남은 줄)은 아니다)

**1. build**

```sh
# 실린 artifacts/build_recipe/Dockerfile.source-build(실린 개정: git:ff145454f35cbc7e865ce6b3d21e1979491b9a24(output/multi/Dockerfile.source-build) — 이미지를 지은 바이트임을 관측으로 확인 못함(docker history RUN·COPY 16/22))를 output/single/Dockerfile.source-build 자리에 두는 재현 예시다(실제 빌드 컨텍스트 아님).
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
bash .claude/skills/upstream-version-watch/scripts/single_serve_up.sh qwen4-bf16-both
```

**3. bench**

```sh
# bench JSON 필드로 복원: backend · model_id→--model · tokenizer_id→--tokenizer · num_prompts · max_concurrency · request_rate · burstiness · 요청당 입출력 길이 = total_*_tokens ÷ completed(나누어떨어질 때만 — 평균이다 · 요청별 길이는 JSON 에 없다) · 나누어떨어지면 `--dataset-name random` 으로 추정했다(측정 전 Git 스냅샷의 코드 형상 기준 · 실제 실행 바이트 미확인).
# JSON 에 없는 인자(--endpoint · --base-url · --ignore-eos · --num-warmups · --temperature · --seed · --random-range-ratio · --trust-remote-code)는 측정 전 Git 스냅샷 코드에서 확인한 후보이며 당시 워킹트리 실행 바이트와 실제 인자는 미확인이다 — level_* = run_bench.sh · lite_cold/lite_warm = lite_bench.sh(.claude/skills/adversarial-benchmark/scripts/) · 셀 스윕 순서 후보는 sweep_bench.sh.
# lite_cold/lite_warm 의 데이터셋 · 부하 인자 후보 = 측정 전 Git 스냅샷 lite_bench.sh@71a9ed185ad8 L296-L302(리터럴 인자만 · 당시 워킹트리 실행 바이트 미확인 · `$변수` 인자는 JSON 필드로 채운다) — `total_*_tokens ÷ completed` 는 실측 토큰(chat 템플릿 포함)이지 인자가 아니다.
# output/single/benchlog/sweep_qwen4_bf16_sm121_261217/lite_cold_qwen4-bf16-both.json (date 20261217-104346) · 실측 토큰(chat 템플릿 포함 · total ÷ completed · 인자 아님): 입력 534/1 = 534 · 출력 128/1 = 128 · spec_decode_acceptance_length 1.60759(이 레그 JSON) · 스냅샷 기반 후보(실행 당시 바이트 미확인): warmup=0: lite_bench.sh@71a9ed185ad8 L349 · endpoint: lite_bench.sh@71a9ed185ad8 L189 · base-url: 스냅샷 single Docker 컨테이너 내부 주소 후보
vllm bench serve --backend openai-chat --model Qwen4-35B-A3B --tokenizer /app/models/Qwen4-35B-A3B --num-warmups 0 --endpoint /v1/chat/completions --base-url http://localhost:8000 --trust-remote-code --dataset-name random --random-input-len 512 --random-output-len 128 --random-range-ratio 0 --ignore-eos --num-prompts 1 --max-concurrency 1 --request-rate inf
# output/single/benchlog/sweep_qwen4_bf16_sm121_261217/lite_warm_qwen4-bf16-both.json (date 20261217-104407) · 실측 토큰(chat 템플릿 포함 · total ÷ completed · 인자 아님): 입력 1602/3 = 534 · 출력 384/3 = 128 · spec_decode_acceptance_length 1.68584(이 레그 JSON) · 스냅샷 기반 후보(실행 당시 바이트 미확인): warmup=1: lite_bench.sh@71a9ed185ad8 L352 · endpoint: lite_bench.sh@71a9ed185ad8 L189 · base-url: 스냅샷 single Docker 컨테이너 내부 주소 후보
vllm bench serve --backend openai-chat --model Qwen4-35B-A3B --tokenizer /app/models/Qwen4-35B-A3B --num-warmups 1 --endpoint /v1/chat/completions --base-url http://localhost:8000 --trust-remote-code --dataset-name random --random-input-len 512 --random-output-len 128 --random-range-ratio 0 --ignore-eos --num-prompts 3 --max-concurrency 1 --request-rate inf
```

**슬롯 → 재구성 예시 컨텍스트 매핑**(예시 위치 = `output/<토폴로지>/` · 원천 = 실린 Dockerfile 의 COPY · compose 설정; 실제 실행 경로는 별도 기록 확인) — 재구성 예시 통로 `artifacts/build_recipe/derivative-0/` · `artifacts/build_recipe/derivative-1/` · `output/single/`(실제 원본·후속층의 빌드 경로 증명 아님 · 별도 실행 기록 확인)

| zip 경로 | 빌드 컨텍스트 자리 | 근거 |
|---|---|---|
| `artifacts/triplet/.env.qwen4-bf16-both` | `envs/.env.qwen4-bf16-both` | compose env_file envs/.env.${CONFIG_FILE}(셀 env) |
| `artifacts/triplet/qwen4-bf16-both.sh` | `configs/qwen4-bf16-both.sh` | compose volumes ./configs:/app/configs |
| `artifacts/triplet/qwen4-bf16-both.yaml` | `configs/qwen4-bf16-both.yaml` | compose volumes ./configs:/app/configs |
| `artifacts/triplet/qwen4_hermes_parser.py` | `configs/qwen4_hermes_parser.py` | compose volumes ./configs:/app/configs |
| `artifacts/build_recipe/Dockerfile.source-build` | `output/single/Dockerfile.source-build` | 이 zip 재현 예시: docker build -f output/single/Dockerfile.source-build · 컨텍스트 output/single(현재 토폴로지 통로; 실린 바이트 이력 출처 output/multi/Dockerfile.source-build). 실린 compose 파일만 단독 사용하고 override가 없는 구성은 output/single/의 기본 통로와 대조한다. 실제 원본·후속층 실행 경로는 별도 실행 기록에서 확인한다. |
| `artifacts/build_recipe/requirements.txt` | `output/single/requirements.txt` | Dockerfile.source-build COPY requirements.txt |
| `artifacts/build_recipe/derivative-0/Dockerfile` | `artifacts/build_recipe/derivative-0/Dockerfile` | 명시적 파생 Dockerfile 후보 기반 재현 예시; 원래 빌드 컨텍스트 정체는 미확인 |
| `artifacts/build_recipe/derivative-0/configs/qwen4_mtp_runtime_compat.py` | `artifacts/build_recipe/derivative-0/configs/qwen4_mtp_runtime_compat.py` | 명시적 파생 Dockerfile 후보 기반 재현 예시; 원래 빌드 컨텍스트 정체는 미확인 |
| `artifacts/build_recipe/derivative-1/Dockerfile` | `artifacts/build_recipe/derivative-1/Dockerfile` | 명시적 파생 Dockerfile 후보 기반 재현 예시; 원래 빌드 컨텍스트 정체는 미확인 |
| `artifacts/build_recipe/derivative-1/build_patches_src/10-bf16.sh` | `artifacts/build_recipe/derivative-1/build_patches_src/10-bf16.sh` | 명시적 파생 Dockerfile 후보 기반 재현 예시; 원래 빌드 컨텍스트 정체는 미확인 |
| `artifacts/build_recipe/derivative-1/build_patches_src/checksums` | `artifacts/build_recipe/derivative-1/build_patches_src/checksums` | 명시적 파생 Dockerfile 후보 기반 재현 예시; 원래 빌드 컨텍스트 정체는 미확인 |
| `artifacts/build_recipe/derivative-1/build_patches_src/gemm.diff` | `artifacts/build_recipe/derivative-1/build_patches_src/gemm.diff` | 명시적 파생 Dockerfile 후보 기반 재현 예시; 원래 빌드 컨텍스트 정체는 미확인 |
| `artifacts/build_recipe/derivative-1/build_patches_src/qsa.diff` | `artifacts/build_recipe/derivative-1/build_patches_src/qsa.diff` | 명시적 파생 Dockerfile 후보 기반 재현 예시; 원래 빌드 컨텍스트 정체는 미확인 |
| `artifacts/build_recipe/derivative-notice-0/vllm-LICENSE` | — | 빌드 컨텍스트 입력 아님(Dockerfile COPY · compose 참조 밖) |
| `artifacts/compose/.env.template` | `.env` | compose 변수치환 프로젝트 .env(${…} 참조) |
| `artifacts/compose/docker-compose.yaml` | `docker-compose.yaml` | compose 파일(빌드 컨텍스트 루트) |
| (실린 파일 없음 — 빈 디렉터리 생성) | `output/single/build_patches_src/` | Dockerfile.source-build COPY build_patches_src/ · 실린 패치 없음 — 빈 디렉터리를 만든다(없으면 COPY 단계에서 빌드가 멈춘다) · 빌드 원장 context_inventory.build_patch_pre = ['.gitkeep'] |
| (실린 파일 없음 — 빈 디렉터리 생성) | `output/single/build_patches/` | Dockerfile.source-build COPY build_patches/ · 실린 패치 없음 — 빈 디렉터리를 만든다(없으면 COPY 단계에서 빌드가 멈춘다) · 빌드 원장 context_inventory.build_patch_post = ['.gitkeep'] |

**기동 성공 판정(관측 · 발행 자격)**: health 200 = true · 추론 1회 = true · 근거 `output/single/benchlog/sweep_qwen4_bf16_sm121_261217/level_01/post_health_qwen4-bf16-both.json` · `output/single/benchlog/sweep_qwen4_bf16_sm121_261217/level_01/guidellm_qwen4-bf16-both.json`
<!-- /FACT:reproduce -->

<!-- FACT:event_timeline -->
**블랙박스 이벤트 554행**(원장에서 이 셀 label·config 에 맞는 행과 그와 시간이 겹치는 같은 노드의 다른 라벨 창 · 시각순 · 기계 발췌 · 라벨 다름(같은 노드 · 창 밖 이 셀 행과 시간이 겹치는 다른 라벨 선언 창) 12행 — 셀 라벨 일치 집계에서 제외(세션·호출 기록의 귀속 확인과 별도))

> **캠페인 경계 미관측** — 재생 모드(캠페인 밖 측정(측정 시점 ACTIVE=_bootstrap · 이 측정의 캠페인 인스턴스 없음)) — 캠페인 선언을 관측하지 못한다 · 경계 미관측 — 라벨(셀 이름)로 묶은 행 전부를 이 셀의 행으로 센다(같은 셀 이름의 앞선 캠페인 행이 섞였을 수 있다)

> **원장 관측 범위**(노드별 첫 행 → 마지막 행 · evidence.event_ledger_spans): main = 2026-12-15T06:49:27Z → 2026-12-22T12:37:35Z(`docs/logs/main/events/2026-12.jsonl` · `docs/logs/main/events/thermal.jsonl` · `docs/logs/main/events/watchdog.jsonl`)

| # | UTC | 노드 | kind | label | 내용 | 출처 |
|---|---|---|---|---|---|---|
| 1 | 2026-12-17T07:46:36Z | main | `budget_declare` | `serve-qwen4-bf16-qsa` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=22458 · weights_mib=69318 · kv_mib=24576 · overhead_mib=8192 · mem_total_mib=124544(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 라벨 다름: `serve-qwen4-bf16-qsa` — 같은 노드 · 이 셀 라벨(`qwen4-bf16-both`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) · budget_renew 1회 · 닫힘 budget_clear 2026-12-17T07:50:27Z(선언 후 3m51s) · measured_utc 2026-12-17T10:50:35Z 는 이 창 밖(측정 전) | docs/logs/main/events/2026-12.jsonl:397 |
| 2 | 2026-12-17T07:46:37Z | main | `budget_renew` | `serve-qwen4-bf16-qsa` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=7199 · 창 시작 2026-12-17T07:46:36Z 후 0m01s · 라벨 다름: `serve-qwen4-bf16-qsa` — 같은 노드 · 이 셀 라벨(`qwen4-bf16-both`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/2026-12.jsonl:400 |
| 3 | 2026-12-17T07:46:37Z | main | `budget_honored` | `serve-qwen4-bf16-qsa` | budget_honored · floor_mib=22458 · arm_ceiling_mib=19386 · remaining_s=7199 · 창 시작 2026-12-17T07:46:37Z 후 0m00s · 라벨 다름: `serve-qwen4-bf16-qsa` — 같은 노드 · 이 셀 라벨(`qwen4-bf16-both`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/watchdog.jsonl:113 |
| 4 | 2026-12-17T07:47:06Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=82331 · rate_mib_s=27791 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-qwen4-bf16-qsa 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-17T07:46:36Z 후 0m30s) · 라벨 다름: `serve-qwen4-bf16-qsa` — 같은 노드 · 이 셀 라벨(`qwen4-bf16-both`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/watchdog.jsonl:114 |
| 5 | 2026-12-17T07:48:07Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=22311 · rate_mib_s=19446 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-qwen4-bf16-qsa 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-17T07:46:36Z 후 1m31s) · 라벨 다름: `serve-qwen4-bf16-qsa` — 같은 노드 · 이 셀 라벨(`qwen4-bf16-both`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/watchdog.jsonl:115 |
| 6 | 2026-12-17T07:50:27Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-qwen4-bf16-qsa 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-17T07:46:36Z 후 3m51s) · 라벨 다름: `serve-qwen4-bf16-qsa` — 같은 노드 · 이 셀 라벨(`qwen4-bf16-both`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/2026-12.jsonl:403 |
| 7 | 2026-12-17T07:50:27Z | main | `budget_declare` | `serve-qwen4-bf16-both` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=22458 · weights_mib=69318 · kv_mib=24576 · overhead_mib=8192 · mem_total_mib=124544(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 1/7: budget_renew 1회 · 닫힘 budget_clear 2026-12-17T07:54:48Z(선언 후 4m21s) · measured_utc 2026-12-17T10:50:35Z 는 이 창 밖(다른 기동 · 측정 전) | docs/logs/main/events/2026-12.jsonl:405 |
| 8 | 2026-12-17T07:50:27Z | main | `share_declare` | `qwen4-bf16-both` | share_declare · weights_mib=69318 · kv_mib=24576 · mem_total_mib=124544 | docs/logs/main/events/2026-12.jsonl:406 |
| 9 | 2026-12-17T07:50:27Z | main | `serve_start` | — | serve_start · model=Qwen4-35B-A3B · tensor_parallel_size=1 · topology=single · session=serve-qwen4-bf16-both-20261217T075027Z | docs/logs/main/events/2026-12.jsonl:407 |
| 10 | 2026-12-17T07:50:28Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=7199 · 창 시작 2026-12-17T07:50:27Z 후 0m01s | docs/logs/main/events/2026-12.jsonl:408 |
| 11 | 2026-12-17T07:50:28Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:409 |
| 12 | 2026-12-17T07:50:58Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=74105 · rate_mib_s=27885 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-qwen4-bf16-both 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-17T07:50:27Z 후 0m31s) | docs/logs/main/events/watchdog.jsonl:116 |
| 13 | 2026-12-17T07:51:59Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=22368 · rate_mib_s=20898 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-qwen4-bf16-both 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-17T07:50:27Z 후 1m32s) | docs/logs/main/events/watchdog.jsonl:117 |
| 14 | 2026-12-17T07:54:48Z | main | `share_clear` | `qwen4-bf16-both` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:410 |
| 15 | 2026-12-17T07:54:48Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-qwen4-bf16-both 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-17T07:50:27Z 후 4m21s) | docs/logs/main/events/2026-12.jsonl:411 |
| 16 | 2026-12-17T07:54:48Z | main | `serve_stop` | — | serve_stop · model=Qwen4-35B-A3B · duration_s=261 · session=serve-qwen4-bf16-both-20261217T075027Z | docs/logs/main/events/2026-12.jsonl:412 |
| 17 | 2026-12-17T07:54:48Z | main | `budget_declare` | `serve-qwen4-bf16-both2` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=22458 · weights_mib=69318 · kv_mib=24576 · overhead_mib=8192 · mem_total_mib=124544(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 라벨 다름: `serve-qwen4-bf16-both2` — 같은 노드 · 이 셀 라벨(`qwen4-bf16-both`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) · budget_renew 1회 · 닫힘 budget_clear 2026-12-17T07:59:14Z(선언 후 4m26s) · measured_utc 2026-12-17T10:50:35Z 는 이 창 밖(측정 전) | docs/logs/main/events/2026-12.jsonl:413 |
| 18 | 2026-12-17T07:54:49Z | main | `budget_renew` | `serve-qwen4-bf16-both2` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=7199 · 창 시작 2026-12-17T07:54:48Z 후 0m01s · 라벨 다름: `serve-qwen4-bf16-both2` — 같은 노드 · 이 셀 라벨(`qwen4-bf16-both`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/2026-12.jsonl:416 |
| 19 | 2026-12-17T07:59:14Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-qwen4-bf16-both2 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-17T07:54:48Z 후 4m26s) · 라벨 다름: `serve-qwen4-bf16-both2` — 같은 노드 · 이 셀 라벨(`qwen4-bf16-both`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/2026-12.jsonl:419 |
| 20 | 2026-12-17T09:21:33Z | main | `budget_declare` | `serve-qwen4-bf16-both2` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=22458 · weights_mib=69318 · kv_mib=24576 · overhead_mib=8192 · mem_total_mib=124544(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 라벨 다름: `serve-qwen4-bf16-both2` — 같은 노드 · 이 셀 라벨(`qwen4-bf16-both`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) · budget_renew 1회 · 닫힘 budget_clear 2026-12-17T09:49:20Z(선언 후 27m47s) · measured_utc 2026-12-17T10:50:35Z 는 이 창 밖(측정 전) | docs/logs/main/events/2026-12.jsonl:477 |
| 21 | 2026-12-17T09:21:34Z | main | `budget_renew` | `serve-qwen4-bf16-both2` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=7199 · 창 시작 2026-12-17T09:21:33Z 후 0m01s · 라벨 다름: `serve-qwen4-bf16-both2` — 같은 노드 · 이 셀 라벨(`qwen4-bf16-both`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/2026-12.jsonl:480 |
| 22 | 2026-12-17T09:49:20Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-qwen4-bf16-both2 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-17T09:21:33Z 후 27m47s) · 라벨 다름: `serve-qwen4-bf16-both2` — 같은 노드 · 이 셀 라벨(`qwen4-bf16-both`) 아님 · 창 밖에 남은 이 셀 행과 시간이 겹치는 선언 창이라 싣는다(셀 라벨 일치 집계에서 제외 · 이 라벨 분류는 세션·호출 기록의 귀속 확인과 별도) | docs/logs/main/events/2026-12.jsonl:483 |
| 23 | 2026-12-17T09:49:20Z | main | `budget_declare` | `serve-qwen4-bf16-both` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=22458 · weights_mib=69318 · kv_mib=24576 · overhead_mib=8192 · mem_total_mib=124544(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 2/7: budget_renew 1회 · 닫힘 budget_clear 2026-12-17T10:16:54Z(선언 후 27m34s) · measured_utc 2026-12-17T10:50:35Z 는 이 창 밖(다른 기동 · 측정 전) | docs/logs/main/events/2026-12.jsonl:485 |
| 24 | 2026-12-17T09:49:20Z | main | `share_declare` | `qwen4-bf16-both` | share_declare · weights_mib=69318 · kv_mib=24576 · mem_total_mib=124544 | docs/logs/main/events/2026-12.jsonl:486 |
| 25 | 2026-12-17T09:49:20Z | main | `serve_start` | — | serve_start · model=Qwen4-35B-A3B · tensor_parallel_size=1 · topology=single · session=serve-qwen4-bf16-both-20261217T094920Z | docs/logs/main/events/2026-12.jsonl:487 |
| 26 | 2026-12-17T09:49:21Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=7199 · 창 시작 2026-12-17T09:49:20Z 후 0m01s | docs/logs/main/events/2026-12.jsonl:488 |
| 27 | 2026-12-17T09:49:21Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:489 |
| 28 | 2026-12-17T09:49:21Z | main | `budget_honored` | `serve-qwen4-bf16-both` | budget_honored · floor_mib=22458 · arm_ceiling_mib=19386 · remaining_s=7199 · 창 시작 2026-12-17T09:49:21Z 후 0m00s | docs/logs/main/events/watchdog.jsonl:143 |
| 29 | 2026-12-17T09:49:50Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=87826 · rate_mib_s=25258 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-qwen4-bf16-both 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-17T09:49:20Z 후 0m30s) | docs/logs/main/events/watchdog.jsonl:144 |
| 30 | 2026-12-17T09:50:47Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=21908 · rate_mib_s=24907 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-qwen4-bf16-both 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-17T09:49:20Z 후 1m27s) | docs/logs/main/events/watchdog.jsonl:145 |
| 31 | 2026-12-17T10:16:54Z | main | `share_clear` | `qwen4-bf16-both` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:490 |
| 32 | 2026-12-17T10:16:54Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-qwen4-bf16-both 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-17T09:49:20Z 후 27m34s) | docs/logs/main/events/2026-12.jsonl:491 |
| 33 | 2026-12-17T10:16:54Z | main | `serve_stop` | — | serve_stop · model=Qwen4-35B-A3B · duration_s=1654 · session=serve-qwen4-bf16-both-20261217T094920Z | docs/logs/main/events/2026-12.jsonl:492 |
| 34 | 2026-12-17T10:16:54Z | main | `budget_declare` | `serve-qwen4-bf16-both` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=22458 · weights_mib=69318 · kv_mib=24576 · overhead_mib=8192 · mem_total_mib=124544(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 3/7: budget_renew 1회 · 닫힘 budget_clear 2026-12-17T10:22:15Z(선언 후 5m21s) · measured_utc 2026-12-17T10:50:35Z 는 이 창 밖(다른 기동 · 측정 전) | docs/logs/main/events/2026-12.jsonl:493 |
| 35 | 2026-12-17T10:16:54Z | main | `share_declare` | `qwen4-bf16-both` | share_declare · weights_mib=69318 · kv_mib=24576 · mem_total_mib=124544 | docs/logs/main/events/2026-12.jsonl:494 |
| 36 | 2026-12-17T10:16:54Z | main | `serve_start` | — | serve_start · model=Qwen4-35B-A3B · tensor_parallel_size=1 · topology=single · session=serve-qwen4-bf16-both-20261217T101654Z | docs/logs/main/events/2026-12.jsonl:495 |
| 37 | 2026-12-17T10:16:54Z | main | `budget_none` | — | budget_none · arm_ceiling_mib=999999999 · 귀속 불명(선언 창 경계 또는 관측 공백) | docs/logs/main/events/watchdog.jsonl:146 |
| 38 | 2026-12-17T10:16:55Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=7199 · 창 시작 2026-12-17T10:16:54Z 후 0m01s | docs/logs/main/events/2026-12.jsonl:496 |
| 39 | 2026-12-17T10:16:55Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:497 |
| 40 | 2026-12-17T10:16:55Z | main | `budget_honored` | `serve-qwen4-bf16-both` | budget_honored · floor_mib=22458 · arm_ceiling_mib=19386 · remaining_s=7199 · 창 시작 2026-12-17T10:16:55Z 후 0m00s | docs/logs/main/events/watchdog.jsonl:147 |
| 41 | 2026-12-17T10:17:23Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=75147 · rate_mib_s=28322 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-qwen4-bf16-both 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-17T10:16:54Z 후 0m29s) | docs/logs/main/events/watchdog.jsonl:148 |
| 42 | 2026-12-17T10:18:19Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=21884 · rate_mib_s=24777 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-qwen4-bf16-both 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-17T10:16:54Z 후 1m25s) | docs/logs/main/events/watchdog.jsonl:149 |
| 43 | 2026-12-17T10:22:15Z | main | `share_clear` | `qwen4-bf16-both` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:498 |
| 44 | 2026-12-17T10:22:15Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-qwen4-bf16-both 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-17T10:16:54Z 후 5m21s) | docs/logs/main/events/2026-12.jsonl:499 |
| 45 | 2026-12-17T10:22:15Z | main | `serve_stop` | — | serve_stop · model=Qwen4-35B-A3B · duration_s=321 · session=serve-qwen4-bf16-both-20261217T101654Z | docs/logs/main/events/2026-12.jsonl:500 |
| 46 | 2026-12-17T10:22:15Z | main | `budget_declare` | `serve-qwen4-bf16-both` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=22458 · weights_mib=69318 · kv_mib=24576 · overhead_mib=8192 · mem_total_mib=124544(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 4/7: budget_renew 1회 · 닫힘 budget_clear 2026-12-17T10:30:08Z(선언 후 7m53s) · measured_utc 2026-12-17T10:50:35Z 는 이 창 밖(다른 기동 · 측정 전) | docs/logs/main/events/2026-12.jsonl:501 |
| 47 | 2026-12-17T10:22:15Z | main | `share_declare` | `qwen4-bf16-both` | share_declare · weights_mib=69318 · kv_mib=24576 · mem_total_mib=124544 | docs/logs/main/events/2026-12.jsonl:502 |
| 48 | 2026-12-17T10:22:15Z | main | `serve_start` | — | serve_start · model=Qwen4-35B-A3B · tensor_parallel_size=1 · topology=single · session=serve-qwen4-bf16-both-20261217T102215Z | docs/logs/main/events/2026-12.jsonl:503 |
| 49 | 2026-12-17T10:22:16Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=7199 · 창 시작 2026-12-17T10:22:15Z 후 0m01s | docs/logs/main/events/2026-12.jsonl:504 |
| 50 | 2026-12-17T10:22:16Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:505 |
| 51 | 2026-12-17T10:22:45Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=93274 · rate_mib_s=24005 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-qwen4-bf16-both 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-17T10:22:15Z 후 0m30s) | docs/logs/main/events/watchdog.jsonl:150 |
| 52 | 2026-12-17T10:23:39Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=26264 · rate_mib_s=20729 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-qwen4-bf16-both 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-17T10:22:15Z 후 1m24s) | docs/logs/main/events/watchdog.jsonl:151 |
| 53 | 2026-12-17T10:30:08Z | main | `share_clear` | `qwen4-bf16-both` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:506 |
| 54 | 2026-12-17T10:30:08Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-qwen4-bf16-both 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-17T10:22:15Z 후 7m53s) | docs/logs/main/events/2026-12.jsonl:507 |
| 55 | 2026-12-17T10:30:08Z | main | `serve_stop` | — | serve_stop · model=Qwen4-35B-A3B · duration_s=473 · session=serve-qwen4-bf16-both-20261217T102215Z | docs/logs/main/events/2026-12.jsonl:508 |
| 56 | 2026-12-17T10:30:08Z | main | `budget_declare` | `serve-qwen4-bf16-both` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=22458 · weights_mib=69318 · kv_mib=24576 · overhead_mib=8192 · mem_total_mib=124544(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 5/7: budget_renew 39회 · 닫힘 budget_clear 2026-12-18T04:25:43Z(선언 후 17h55m35s) · measured_utc 2026-12-17T10:50:35Z 가 이 창 안(이 측정의 기동) | docs/logs/main/events/2026-12.jsonl:509 |
| 57 | 2026-12-17T10:30:08Z | main | `share_declare` | `qwen4-bf16-both` | share_declare · weights_mib=69318 · kv_mib=24576 · mem_total_mib=124544 | docs/logs/main/events/2026-12.jsonl:510 |
| 58 | 2026-12-17T10:30:08Z | main | `serve_start` | — | serve_start · model=Qwen4-35B-A3B · tensor_parallel_size=1 · topology=single · session=serve-qwen4-bf16-both-20261217T103008Z | docs/logs/main/events/2026-12.jsonl:511 |
| 59 | 2026-12-17T10:30:09Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=7199 · 창 시작 2026-12-17T10:30:08Z 후 0m01s | docs/logs/main/events/2026-12.jsonl:512 |
| 60 | 2026-12-17T10:30:09Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:513 |
| 61 | 2026-12-17T10:30:20Z | main | `engine_log_window_start` | — | 캡처된 엔진 로그의 첫 시각(꼬리 캡처일 수 있다 — 엔진 시작 시각이 아닐 수 있다) · 선언 2026-12-17T10:30:08Z 후 0m12s · 시계: 컨테이너 시각을 UTC 로 읽어 측정 창 [2026-12-17T10:30:08Z, 2026-12-18T04:25:43Z] 안에 드는 것을 확인 | output/single/benchlog/sweep_qwen4_bf16_sm121_261217/lite_engine_qwen4-bf16-both.log:48 |
| 62 | 2026-12-17T10:30:37Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=73527 · rate_mib_s=28393 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-qwen4-bf16-both 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-17T10:30:08Z 후 0m29s) | docs/logs/main/events/watchdog.jsonl:152 |
| 63 | 2026-12-17T10:30:38Z | main | `engine_prefetch_disabled` | — | 가중치 auto-prefetch 꺼짐 줄 ×2 — filesystem EXT4(vLLM 로그 문구) | output/single/benchlog/sweep_qwen4_bf16_sm121_261217/lite_engine_qwen4-bf16-both.log:95 |
| 64 | 2026-12-17T10:31:25Z | main | `engine_weights_loaded` | — | 가중치 적재 완료 줄 ×2(rank·단계별) · 최장 43.87s · 이 행 = 마지막 줄 | output/single/benchlog/sweep_qwen4_bf16_sm121_261217/lite_engine_qwen4-bf16-both.log:145 |
| 65 | 2026-12-17T10:31:25Z | main | `engine_model_loaded` | — | 모델 적재 완료 줄 ×1(rank 별) · 마지막 줄 67.08 GiB · 49.9s | output/single/benchlog/sweep_qwen4_bf16_sm121_261217/lite_engine_qwen4-bf16-both.log:154 |
| 66 | 2026-12-17T10:31:31Z | main | `engine_kv_cache_sized` | — | GPU KV cache 1,089,193 tokens · 요청당 1,048,576 tokens 기준 최대 동시성 1.04x | output/single/benchlog/sweep_qwen4_bf16_sm121_261217/lite_engine_qwen4-bf16-both.log:161 |
| 67 | 2026-12-17T10:31:32Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=22126 · rate_mib_s=24541 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-qwen4-bf16-both 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-17T10:30:08Z 후 1m24s) | docs/logs/main/events/watchdog.jsonl:153 |
| 68 | 2026-12-17T10:32:12Z | main | `engine_init_done` | — | 엔진 초기화(profile·KV 할당·warmup) 47.18s | output/single/benchlog/sweep_qwen4_bf16_sm121_261217/lite_engine_qwen4-bf16-both.log:191 |
| 69 | 2026-12-17T10:32:18Z | main | `server_starting` | — | API 서버 기동 — 이 측정 창 선언 2026-12-17T10:30:08Z 후 2m10s · 캡처 로그 첫 시각 2026-12-17T10:30:20Z 후 1m58s | output/single/benchlog/sweep_qwen4_bf16_sm121_261217/lite_engine_qwen4-bf16-both.log:203 |
| 70 | 2026-12-17T10:44:08Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=6361 · 창 시작 2026-12-17T10:30:08Z 후 14m00s | docs/logs/main/events/2026-12.jsonl:514 |
| 71 | 2026-12-17T10:46:19Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=7069 · 창 시작 2026-12-17T10:30:08Z 후 16m11s | docs/logs/main/events/2026-12.jsonl:515 |
| 72 | 2026-12-17T10:48:28Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=7071 · 창 시작 2026-12-17T10:30:08Z 후 18m20s | docs/logs/main/events/2026-12.jsonl:516 |
| 73 | 2026-12-17T11:00:09Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=6499 · 창 시작 2026-12-17T10:30:08Z 후 30m01s | docs/logs/main/events/2026-12.jsonl:517 |
| 74 | 2026-12-17T11:00:09Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:518 |
| 75 | 2026-12-17T11:30:09Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 1h00m01s | docs/logs/main/events/2026-12.jsonl:519 |
| 76 | 2026-12-17T11:30:09Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:520 |
| 77 | 2026-12-17T12:00:09Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 1h30m01s | docs/logs/main/events/2026-12.jsonl:521 |
| 78 | 2026-12-17T12:00:09Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:522 |
| 79 | 2026-12-17T12:30:09Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 2h00m01s | docs/logs/main/events/2026-12.jsonl:523 |
| 80 | 2026-12-17T12:30:09Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:524 |
| 81 | 2026-12-17T13:00:09Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 2h30m01s | docs/logs/main/events/2026-12.jsonl:525 |
| 82 | 2026-12-17T13:00:09Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:526 |
| 83 | 2026-12-17T13:30:09Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 3h00m01s | docs/logs/main/events/2026-12.jsonl:527 |
| 84 | 2026-12-17T13:30:09Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:528 |
| 85 | 2026-12-17T14:00:09Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 3h30m01s | docs/logs/main/events/2026-12.jsonl:529 |
| 86 | 2026-12-17T14:00:09Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:530 |
| 87 | 2026-12-17T14:30:09Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 4h00m01s | docs/logs/main/events/2026-12.jsonl:531 |
| 88 | 2026-12-17T14:30:09Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:532 |
| 89 | 2026-12-17T15:00:09Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 4h30m01s | docs/logs/main/events/2026-12.jsonl:533 |
| 90 | 2026-12-17T15:00:09Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:534 |
| 91 | 2026-12-17T15:30:09Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 5h00m01s | docs/logs/main/events/2026-12.jsonl:536 |
| 92 | 2026-12-17T15:30:09Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:537 |
| 93 | 2026-12-17T16:00:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5399 · 창 시작 2026-12-17T10:30:08Z 후 5h30m02s | docs/logs/main/events/2026-12.jsonl:538 |
| 94 | 2026-12-17T16:00:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:539 |
| 95 | 2026-12-17T16:30:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 6h00m02s | docs/logs/main/events/2026-12.jsonl:540 |
| 96 | 2026-12-17T16:30:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:541 |
| 97 | 2026-12-17T17:00:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 6h30m02s | docs/logs/main/events/2026-12.jsonl:542 |
| 98 | 2026-12-17T17:00:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:543 |
| 99 | 2026-12-17T17:30:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 7h00m02s | docs/logs/main/events/2026-12.jsonl:544 |
| 100 | 2026-12-17T17:30:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:545 |
| 101 | 2026-12-17T18:00:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 7h30m02s | docs/logs/main/events/2026-12.jsonl:546 |
| 102 | 2026-12-17T18:00:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:547 |
| 103 | 2026-12-17T18:30:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 8h00m02s | docs/logs/main/events/2026-12.jsonl:548 |
| 104 | 2026-12-17T18:30:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:549 |
| 105 | 2026-12-17T19:00:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 8h30m02s | docs/logs/main/events/2026-12.jsonl:550 |
| 106 | 2026-12-17T19:00:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:551 |
| 107 | 2026-12-17T19:30:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 9h00m02s | docs/logs/main/events/2026-12.jsonl:552 |
| 108 | 2026-12-17T19:30:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:553 |
| 109 | 2026-12-17T20:00:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 9h30m02s | docs/logs/main/events/2026-12.jsonl:554 |
| 110 | 2026-12-17T20:00:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:555 |
| 111 | 2026-12-17T20:30:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 10h00m02s | docs/logs/main/events/2026-12.jsonl:556 |
| 112 | 2026-12-17T20:30:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:557 |
| 113 | 2026-12-17T21:00:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 10h30m02s | docs/logs/main/events/2026-12.jsonl:558 |
| 114 | 2026-12-17T21:00:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:559 |
| 115 | 2026-12-17T21:30:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 11h00m02s | docs/logs/main/events/2026-12.jsonl:560 |
| 116 | 2026-12-17T21:30:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:561 |
| 117 | 2026-12-17T22:00:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 11h30m02s | docs/logs/main/events/2026-12.jsonl:562 |
| 118 | 2026-12-17T22:00:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:563 |
| 119 | 2026-12-17T22:30:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 12h00m02s | docs/logs/main/events/2026-12.jsonl:564 |
| 120 | 2026-12-17T22:30:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:565 |
| 121 | 2026-12-17T23:00:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 12h30m02s | docs/logs/main/events/2026-12.jsonl:566 |
| 122 | 2026-12-17T23:00:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:567 |
| 123 | 2026-12-17T23:30:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 13h00m02s | docs/logs/main/events/2026-12.jsonl:568 |
| 124 | 2026-12-17T23:30:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:569 |
| 125 | 2026-12-18T00:00:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 13h30m02s | docs/logs/main/events/2026-12.jsonl:570 |
| 126 | 2026-12-18T00:00:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:571 |
| 127 | 2026-12-18T00:30:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 14h00m02s | docs/logs/main/events/2026-12.jsonl:572 |
| 128 | 2026-12-18T00:30:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:573 |
| 129 | 2026-12-18T01:00:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 14h30m02s | docs/logs/main/events/2026-12.jsonl:574 |
| 130 | 2026-12-18T01:00:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:575 |
| 131 | 2026-12-18T01:30:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 15h00m02s | docs/logs/main/events/2026-12.jsonl:576 |
| 132 | 2026-12-18T01:30:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:577 |
| 133 | 2026-12-18T02:00:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 15h30m02s | docs/logs/main/events/2026-12.jsonl:578 |
| 134 | 2026-12-18T02:00:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:579 |
| 135 | 2026-12-18T02:30:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 16h00m02s | docs/logs/main/events/2026-12.jsonl:580 |
| 136 | 2026-12-18T02:30:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:581 |
| 137 | 2026-12-18T03:00:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 16h30m02s | docs/logs/main/events/2026-12.jsonl:582 |
| 138 | 2026-12-18T03:00:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:583 |
| 139 | 2026-12-18T03:30:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 17h00m02s | docs/logs/main/events/2026-12.jsonl:584 |
| 140 | 2026-12-18T03:30:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:585 |
| 141 | 2026-12-18T04:00:10Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-17T10:30:08Z 후 17h30m02s | docs/logs/main/events/2026-12.jsonl:586 |
| 142 | 2026-12-18T04:00:10Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:587 |
| 143 | 2026-12-18T04:25:43Z | main | `share_clear` | `qwen4-bf16-both` | share_clear · existed=true | docs/logs/main/events/2026-12.jsonl:588 |
| 144 | 2026-12-18T04:25:43Z | main | `budget_clear` | — | budget_clear · existed=true · 라벨 없음 → serve-qwen4-bf16-both 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-17T10:30:08Z 후 17h55m35s) | docs/logs/main/events/2026-12.jsonl:589 |
| 145 | 2026-12-18T04:25:43Z | main | `serve_stop` | — | serve_stop · model=Qwen4-35B-A3B · duration_s=64535 · session=serve-qwen4-bf16-both-20261217T103008Z | docs/logs/main/events/2026-12.jsonl:590 |
| 146 | 2026-12-18T04:25:43Z | main | `budget_none` | — | budget_none · arm_ceiling_mib=999999999 · 귀속 불명(선언 창 경계 또는 관측 공백) | docs/logs/main/events/watchdog.jsonl:154 |
| 147 | 2026-12-18T09:05:22Z | main | `budget_declare` | `serve-qwen4-bf16-both` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=22458 · weights_mib=69318 · kv_mib=24576 · overhead_mib=8192 · mem_total_mib=124544(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 6/7: budget_renew 123회 · 닫힘 replaced(budget_declare) 2026-12-20T23:07:31Z(선언 후 62h02m09s) · measured_utc 2026-12-17T10:50:35Z 는 이 창 밖(다른 기동 · 측정 뒤 — 이 측정과 무관할 수 있다) | docs/logs/main/events/2026-12.jsonl:725 |
| 148 | 2026-12-18T09:05:22Z | main | `share_declare` | `qwen4-bf16-both` | share_declare · weights_mib=69318 · kv_mib=24576 · mem_total_mib=124544 | docs/logs/main/events/2026-12.jsonl:726 |
| 149 | 2026-12-18T09:05:22Z | main | `serve_start` | — | serve_start · model=Qwen4-35B-A3B · tensor_parallel_size=1 · topology=single · session=serve-qwen4-bf16-both-20261218T090522Z | docs/logs/main/events/2026-12.jsonl:727 |
| 150 | 2026-12-18T09:05:22Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=7200 · 창 시작 2026-12-18T09:05:22Z 후 0m00s | docs/logs/main/events/2026-12.jsonl:728 |
| 151 | 2026-12-18T09:05:22Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:729 |
| 152 | 2026-12-18T09:05:22Z | main | `budget_honored` | `serve-qwen4-bf16-both` | budget_honored · floor_mib=22458 · arm_ceiling_mib=19386 · remaining_s=7200 · 창 시작 2026-12-18T09:05:22Z 후 0m00s | docs/logs/main/events/watchdog.jsonl:198 |
| 153 | 2026-12-18T09:05:50Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=93776 · rate_mib_s=23132 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-qwen4-bf16-both 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-18T09:05:22Z 후 0m28s) | docs/logs/main/events/watchdog.jsonl:199 |
| 154 | 2026-12-18T09:06:50Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=21933 · rate_mib_s=24689 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-qwen4-bf16-both 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-18T09:05:22Z 후 1m28s) | docs/logs/main/events/watchdog.jsonl:200 |
| 155 | 2026-12-18T09:35:22Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 30m00s | docs/logs/main/events/2026-12.jsonl:730 |
| 156 | 2026-12-18T09:35:22Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:731 |
| 157 | 2026-12-18T10:05:22Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 1h00m00s | docs/logs/main/events/2026-12.jsonl:732 |
| 158 | 2026-12-18T10:05:22Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:733 |
| 159 | 2026-12-18T10:35:22Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 1h30m00s | docs/logs/main/events/2026-12.jsonl:734 |
| 160 | 2026-12-18T10:35:22Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:735 |
| 161 | 2026-12-18T11:05:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5399 · 창 시작 2026-12-18T09:05:22Z 후 2h00m01s | docs/logs/main/events/2026-12.jsonl:736 |
| 162 | 2026-12-18T11:05:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:737 |
| 163 | 2026-12-18T11:35:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 2h30m01s | docs/logs/main/events/2026-12.jsonl:738 |
| 164 | 2026-12-18T11:35:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:739 |
| 165 | 2026-12-18T12:05:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 3h00m01s | docs/logs/main/events/2026-12.jsonl:740 |
| 166 | 2026-12-18T12:05:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:741 |
| 167 | 2026-12-18T12:35:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 3h30m01s | docs/logs/main/events/2026-12.jsonl:742 |
| 168 | 2026-12-18T12:35:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:743 |
| 169 | 2026-12-18T13:05:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 4h00m01s | docs/logs/main/events/2026-12.jsonl:744 |
| 170 | 2026-12-18T13:05:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:745 |
| 171 | 2026-12-18T13:35:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 4h30m01s | docs/logs/main/events/2026-12.jsonl:746 |
| 172 | 2026-12-18T13:35:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:747 |
| 173 | 2026-12-18T14:05:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 5h00m01s | docs/logs/main/events/2026-12.jsonl:748 |
| 174 | 2026-12-18T14:05:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:749 |
| 175 | 2026-12-18T14:35:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 5h30m01s | docs/logs/main/events/2026-12.jsonl:750 |
| 176 | 2026-12-18T14:35:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:751 |
| 177 | 2026-12-18T15:05:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 6h00m01s | docs/logs/main/events/2026-12.jsonl:752 |
| 178 | 2026-12-18T15:05:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:753 |
| 179 | 2026-12-18T15:35:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 6h30m01s | docs/logs/main/events/2026-12.jsonl:755 |
| 180 | 2026-12-18T15:35:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:756 |
| 181 | 2026-12-18T16:05:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 7h00m01s | docs/logs/main/events/2026-12.jsonl:757 |
| 182 | 2026-12-18T16:05:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:758 |
| 183 | 2026-12-18T16:35:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 7h30m01s | docs/logs/main/events/2026-12.jsonl:759 |
| 184 | 2026-12-18T16:35:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:760 |
| 185 | 2026-12-18T17:05:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 8h00m01s | docs/logs/main/events/2026-12.jsonl:761 |
| 186 | 2026-12-18T17:05:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:762 |
| 187 | 2026-12-18T17:35:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 8h30m01s | docs/logs/main/events/2026-12.jsonl:763 |
| 188 | 2026-12-18T17:35:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:764 |
| 189 | 2026-12-18T18:05:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 9h00m01s | docs/logs/main/events/2026-12.jsonl:765 |
| 190 | 2026-12-18T18:05:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:766 |
| 191 | 2026-12-18T18:35:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 9h30m01s | docs/logs/main/events/2026-12.jsonl:767 |
| 192 | 2026-12-18T18:35:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:768 |
| 193 | 2026-12-18T19:05:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 10h00m01s | docs/logs/main/events/2026-12.jsonl:769 |
| 194 | 2026-12-18T19:05:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:770 |
| 195 | 2026-12-18T19:35:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 10h30m01s | docs/logs/main/events/2026-12.jsonl:771 |
| 196 | 2026-12-18T19:35:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:772 |
| 197 | 2026-12-18T20:05:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 11h00m01s | docs/logs/main/events/2026-12.jsonl:773 |
| 198 | 2026-12-18T20:05:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:774 |
| 199 | 2026-12-18T20:35:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 11h30m01s | docs/logs/main/events/2026-12.jsonl:775 |
| 200 | 2026-12-18T20:35:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:776 |
| 201 | 2026-12-18T21:05:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 12h00m01s | docs/logs/main/events/2026-12.jsonl:777 |
| 202 | 2026-12-18T21:05:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:778 |
| 203 | 2026-12-18T21:35:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 12h30m01s | docs/logs/main/events/2026-12.jsonl:779 |
| 204 | 2026-12-18T21:35:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:780 |
| 205 | 2026-12-18T22:05:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 13h00m01s | docs/logs/main/events/2026-12.jsonl:781 |
| 206 | 2026-12-18T22:05:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:782 |
| 207 | 2026-12-18T22:35:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 13h30m01s | docs/logs/main/events/2026-12.jsonl:783 |
| 208 | 2026-12-18T22:35:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:784 |
| 209 | 2026-12-18T23:05:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 14h00m01s | docs/logs/main/events/2026-12.jsonl:785 |
| 210 | 2026-12-18T23:05:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:786 |
| 211 | 2026-12-18T23:35:23Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 14h30m01s | docs/logs/main/events/2026-12.jsonl:787 |
| 212 | 2026-12-18T23:35:23Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:788 |
| 213 | 2026-12-19T00:05:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5399 · 창 시작 2026-12-18T09:05:22Z 후 15h00m02s | docs/logs/main/events/2026-12.jsonl:789 |
| 214 | 2026-12-19T00:05:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:790 |
| 215 | 2026-12-19T00:35:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 15h30m02s | docs/logs/main/events/2026-12.jsonl:791 |
| 216 | 2026-12-19T00:35:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:792 |
| 217 | 2026-12-19T01:05:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 16h00m02s | docs/logs/main/events/2026-12.jsonl:793 |
| 218 | 2026-12-19T01:05:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:794 |
| 219 | 2026-12-19T01:35:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 16h30m02s | docs/logs/main/events/2026-12.jsonl:795 |
| 220 | 2026-12-19T01:35:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:796 |
| 221 | 2026-12-19T02:05:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 17h00m02s | docs/logs/main/events/2026-12.jsonl:797 |
| 222 | 2026-12-19T02:05:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:798 |
| 223 | 2026-12-19T02:35:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 17h30m02s | docs/logs/main/events/2026-12.jsonl:799 |
| 224 | 2026-12-19T02:35:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:800 |
| 225 | 2026-12-19T03:05:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 18h00m02s | docs/logs/main/events/2026-12.jsonl:801 |
| 226 | 2026-12-19T03:05:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:802 |
| 227 | 2026-12-19T03:35:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 18h30m02s | docs/logs/main/events/2026-12.jsonl:803 |
| 228 | 2026-12-19T03:35:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:804 |
| 229 | 2026-12-19T04:05:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 19h00m02s | docs/logs/main/events/2026-12.jsonl:805 |
| 230 | 2026-12-19T04:05:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:806 |
| 231 | 2026-12-19T04:35:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 19h30m02s | docs/logs/main/events/2026-12.jsonl:807 |
| 232 | 2026-12-19T04:35:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:808 |
| 233 | 2026-12-19T05:05:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 20h00m02s | docs/logs/main/events/2026-12.jsonl:809 |
| 234 | 2026-12-19T05:05:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:810 |
| 235 | 2026-12-19T05:35:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 20h30m02s | docs/logs/main/events/2026-12.jsonl:811 |
| 236 | 2026-12-19T05:35:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:812 |
| 237 | 2026-12-19T06:05:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 21h00m02s | docs/logs/main/events/2026-12.jsonl:813 |
| 238 | 2026-12-19T06:05:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:814 |
| 239 | 2026-12-19T06:35:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 21h30m02s | docs/logs/main/events/2026-12.jsonl:815 |
| 240 | 2026-12-19T06:35:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:816 |
| 241 | 2026-12-19T07:05:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 22h00m02s | docs/logs/main/events/2026-12.jsonl:817 |
| 242 | 2026-12-19T07:05:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:818 |
| 243 | 2026-12-19T07:35:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 22h30m02s | docs/logs/main/events/2026-12.jsonl:819 |
| 244 | 2026-12-19T07:35:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:820 |
| 245 | 2026-12-19T08:05:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 23h00m02s | docs/logs/main/events/2026-12.jsonl:821 |
| 246 | 2026-12-19T08:05:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:822 |
| 247 | 2026-12-19T08:35:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 23h30m02s | docs/logs/main/events/2026-12.jsonl:823 |
| 248 | 2026-12-19T08:35:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:824 |
| 249 | 2026-12-19T09:05:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 24h00m02s | docs/logs/main/events/2026-12.jsonl:825 |
| 250 | 2026-12-19T09:05:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:826 |
| 251 | 2026-12-19T09:35:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 24h30m02s | docs/logs/main/events/2026-12.jsonl:827 |
| 252 | 2026-12-19T09:35:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:828 |
| 253 | 2026-12-19T10:05:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 25h00m02s | docs/logs/main/events/2026-12.jsonl:829 |
| 254 | 2026-12-19T10:05:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:830 |
| 255 | 2026-12-19T10:35:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 25h30m02s | docs/logs/main/events/2026-12.jsonl:831 |
| 256 | 2026-12-19T10:35:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:832 |
| 257 | 2026-12-19T11:05:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 26h00m02s | docs/logs/main/events/2026-12.jsonl:833 |
| 258 | 2026-12-19T11:05:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:834 |
| 259 | 2026-12-19T11:35:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 26h30m02s | docs/logs/main/events/2026-12.jsonl:835 |
| 260 | 2026-12-19T11:35:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:836 |
| 261 | 2026-12-19T12:05:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 27h00m02s | docs/logs/main/events/2026-12.jsonl:837 |
| 262 | 2026-12-19T12:05:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:838 |
| 263 | 2026-12-19T12:35:24Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 27h30m02s | docs/logs/main/events/2026-12.jsonl:839 |
| 264 | 2026-12-19T12:35:24Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:840 |
| 265 | 2026-12-19T13:05:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5399 · 창 시작 2026-12-18T09:05:22Z 후 28h00m03s | docs/logs/main/events/2026-12.jsonl:841 |
| 266 | 2026-12-19T13:05:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:842 |
| 267 | 2026-12-19T13:35:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 28h30m03s | docs/logs/main/events/2026-12.jsonl:843 |
| 268 | 2026-12-19T13:35:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:844 |
| 269 | 2026-12-19T14:05:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 29h00m03s | docs/logs/main/events/2026-12.jsonl:845 |
| 270 | 2026-12-19T14:05:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:846 |
| 271 | 2026-12-19T14:35:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 29h30m03s | docs/logs/main/events/2026-12.jsonl:847 |
| 272 | 2026-12-19T14:35:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:848 |
| 273 | 2026-12-19T15:05:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 30h00m03s | docs/logs/main/events/2026-12.jsonl:849 |
| 274 | 2026-12-19T15:05:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:850 |
| 275 | 2026-12-19T15:35:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 30h30m03s | docs/logs/main/events/2026-12.jsonl:852 |
| 276 | 2026-12-19T15:35:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:853 |
| 277 | 2026-12-19T16:05:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 31h00m03s | docs/logs/main/events/2026-12.jsonl:854 |
| 278 | 2026-12-19T16:05:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:855 |
| 279 | 2026-12-19T16:35:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 31h30m03s | docs/logs/main/events/2026-12.jsonl:856 |
| 280 | 2026-12-19T16:35:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:857 |
| 281 | 2026-12-19T17:05:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 32h00m03s | docs/logs/main/events/2026-12.jsonl:858 |
| 282 | 2026-12-19T17:05:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:859 |
| 283 | 2026-12-19T17:35:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 32h30m03s | docs/logs/main/events/2026-12.jsonl:860 |
| 284 | 2026-12-19T17:35:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:861 |
| 285 | 2026-12-19T18:05:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 33h00m03s | docs/logs/main/events/2026-12.jsonl:862 |
| 286 | 2026-12-19T18:05:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:863 |
| 287 | 2026-12-19T18:35:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 33h30m03s | docs/logs/main/events/2026-12.jsonl:864 |
| 288 | 2026-12-19T18:35:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:865 |
| 289 | 2026-12-19T19:05:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 34h00m03s | docs/logs/main/events/2026-12.jsonl:866 |
| 290 | 2026-12-19T19:05:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:867 |
| 291 | 2026-12-19T19:35:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 34h30m03s | docs/logs/main/events/2026-12.jsonl:868 |
| 292 | 2026-12-19T19:35:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:869 |
| 293 | 2026-12-19T20:05:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 35h00m03s | docs/logs/main/events/2026-12.jsonl:870 |
| 294 | 2026-12-19T20:05:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:871 |
| 295 | 2026-12-19T20:35:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 35h30m03s | docs/logs/main/events/2026-12.jsonl:872 |
| 296 | 2026-12-19T20:35:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:873 |
| 297 | 2026-12-19T21:05:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 36h00m03s | docs/logs/main/events/2026-12.jsonl:874 |
| 298 | 2026-12-19T21:05:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:875 |
| 299 | 2026-12-19T21:35:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 36h30m03s | docs/logs/main/events/2026-12.jsonl:876 |
| 300 | 2026-12-19T21:35:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:877 |
| 301 | 2026-12-19T22:05:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 37h00m03s | docs/logs/main/events/2026-12.jsonl:878 |
| 302 | 2026-12-19T22:05:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:879 |
| 303 | 2026-12-19T22:35:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 37h30m03s | docs/logs/main/events/2026-12.jsonl:880 |
| 304 | 2026-12-19T22:35:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:881 |
| 305 | 2026-12-19T23:05:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 38h00m03s | docs/logs/main/events/2026-12.jsonl:882 |
| 306 | 2026-12-19T23:05:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:883 |
| 307 | 2026-12-19T23:35:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 38h30m03s | docs/logs/main/events/2026-12.jsonl:884 |
| 308 | 2026-12-19T23:35:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:885 |
| 309 | 2026-12-20T00:05:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 39h00m03s | docs/logs/main/events/2026-12.jsonl:886 |
| 310 | 2026-12-20T00:05:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:887 |
| 311 | 2026-12-20T00:35:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 39h30m03s | docs/logs/main/events/2026-12.jsonl:888 |
| 312 | 2026-12-20T00:35:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:889 |
| 313 | 2026-12-20T01:05:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 40h00m03s | docs/logs/main/events/2026-12.jsonl:890 |
| 314 | 2026-12-20T01:05:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:891 |
| 315 | 2026-12-20T01:35:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 40h30m03s | docs/logs/main/events/2026-12.jsonl:892 |
| 316 | 2026-12-20T01:35:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:893 |
| 317 | 2026-12-20T02:05:25Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 41h00m03s | docs/logs/main/events/2026-12.jsonl:894 |
| 318 | 2026-12-20T02:05:25Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:895 |
| 319 | 2026-12-20T02:35:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5399 · 창 시작 2026-12-18T09:05:22Z 후 41h30m04s | docs/logs/main/events/2026-12.jsonl:896 |
| 320 | 2026-12-20T02:35:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:897 |
| 321 | 2026-12-20T03:05:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 42h00m04s | docs/logs/main/events/2026-12.jsonl:898 |
| 322 | 2026-12-20T03:05:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:899 |
| 323 | 2026-12-20T03:35:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 42h30m04s | docs/logs/main/events/2026-12.jsonl:900 |
| 324 | 2026-12-20T03:35:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:901 |
| 325 | 2026-12-20T04:05:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 43h00m04s | docs/logs/main/events/2026-12.jsonl:902 |
| 326 | 2026-12-20T04:05:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:903 |
| 327 | 2026-12-20T04:35:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 43h30m04s | docs/logs/main/events/2026-12.jsonl:904 |
| 328 | 2026-12-20T04:35:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:905 |
| 329 | 2026-12-20T05:05:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 44h00m04s | docs/logs/main/events/2026-12.jsonl:906 |
| 330 | 2026-12-20T05:05:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:907 |
| 331 | 2026-12-20T05:35:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 44h30m04s | docs/logs/main/events/2026-12.jsonl:908 |
| 332 | 2026-12-20T05:35:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:909 |
| 333 | 2026-12-20T06:05:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 45h00m04s | docs/logs/main/events/2026-12.jsonl:910 |
| 334 | 2026-12-20T06:05:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:911 |
| 335 | 2026-12-20T06:35:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 45h30m04s | docs/logs/main/events/2026-12.jsonl:912 |
| 336 | 2026-12-20T06:35:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:913 |
| 337 | 2026-12-20T07:05:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 46h00m04s | docs/logs/main/events/2026-12.jsonl:914 |
| 338 | 2026-12-20T07:05:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:915 |
| 339 | 2026-12-20T07:35:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 46h30m04s | docs/logs/main/events/2026-12.jsonl:916 |
| 340 | 2026-12-20T07:35:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:917 |
| 341 | 2026-12-20T08:05:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 47h00m04s | docs/logs/main/events/2026-12.jsonl:918 |
| 342 | 2026-12-20T08:05:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:919 |
| 343 | 2026-12-20T08:35:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 47h30m04s | docs/logs/main/events/2026-12.jsonl:920 |
| 344 | 2026-12-20T08:35:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:921 |
| 345 | 2026-12-20T09:05:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 48h00m04s | docs/logs/main/events/2026-12.jsonl:922 |
| 346 | 2026-12-20T09:05:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:923 |
| 347 | 2026-12-20T09:35:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 48h30m04s | docs/logs/main/events/2026-12.jsonl:924 |
| 348 | 2026-12-20T09:35:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:925 |
| 349 | 2026-12-20T10:05:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 49h00m04s | docs/logs/main/events/2026-12.jsonl:926 |
| 350 | 2026-12-20T10:05:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:927 |
| 351 | 2026-12-20T10:35:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 49h30m04s | docs/logs/main/events/2026-12.jsonl:928 |
| 352 | 2026-12-20T10:35:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:929 |
| 353 | 2026-12-20T11:05:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 50h00m04s | docs/logs/main/events/2026-12.jsonl:930 |
| 354 | 2026-12-20T11:05:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:931 |
| 355 | 2026-12-20T11:35:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 50h30m04s | docs/logs/main/events/2026-12.jsonl:932 |
| 356 | 2026-12-20T11:35:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:933 |
| 357 | 2026-12-20T12:05:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 51h00m04s | docs/logs/main/events/2026-12.jsonl:934 |
| 358 | 2026-12-20T12:05:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:935 |
| 359 | 2026-12-20T12:35:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 51h30m04s | docs/logs/main/events/2026-12.jsonl:936 |
| 360 | 2026-12-20T12:35:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:937 |
| 361 | 2026-12-20T13:05:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 52h00m04s | docs/logs/main/events/2026-12.jsonl:938 |
| 362 | 2026-12-20T13:05:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:939 |
| 363 | 2026-12-20T13:35:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 52h30m04s | docs/logs/main/events/2026-12.jsonl:940 |
| 364 | 2026-12-20T13:35:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:941 |
| 365 | 2026-12-20T14:05:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 53h00m04s | docs/logs/main/events/2026-12.jsonl:942 |
| 366 | 2026-12-20T14:05:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:943 |
| 367 | 2026-12-20T14:35:26Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 53h30m04s | docs/logs/main/events/2026-12.jsonl:944 |
| 368 | 2026-12-20T14:35:26Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:945 |
| 369 | 2026-12-20T15:05:27Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5399 · 창 시작 2026-12-18T09:05:22Z 후 54h00m05s | docs/logs/main/events/2026-12.jsonl:946 |
| 370 | 2026-12-20T15:05:27Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:947 |
| 371 | 2026-12-20T15:35:27Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 54h30m05s | docs/logs/main/events/2026-12.jsonl:949 |
| 372 | 2026-12-20T15:35:27Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:950 |
| 373 | 2026-12-20T16:05:27Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 55h00m05s | docs/logs/main/events/2026-12.jsonl:951 |
| 374 | 2026-12-20T16:05:27Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:952 |
| 375 | 2026-12-20T16:35:27Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 55h30m05s | docs/logs/main/events/2026-12.jsonl:953 |
| 376 | 2026-12-20T16:35:27Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:954 |
| 377 | 2026-12-20T17:05:27Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 56h00m05s | docs/logs/main/events/2026-12.jsonl:955 |
| 378 | 2026-12-20T17:05:27Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:956 |
| 379 | 2026-12-20T17:35:27Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 56h30m05s | docs/logs/main/events/2026-12.jsonl:957 |
| 380 | 2026-12-20T17:35:27Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:958 |
| 381 | 2026-12-20T18:05:27Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 57h00m05s | docs/logs/main/events/2026-12.jsonl:959 |
| 382 | 2026-12-20T18:05:27Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:960 |
| 383 | 2026-12-20T18:35:27Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 57h30m05s | docs/logs/main/events/2026-12.jsonl:961 |
| 384 | 2026-12-20T18:35:27Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:962 |
| 385 | 2026-12-20T19:05:27Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 58h00m05s | docs/logs/main/events/2026-12.jsonl:963 |
| 386 | 2026-12-20T19:05:27Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:964 |
| 387 | 2026-12-20T19:35:27Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 58h30m05s | docs/logs/main/events/2026-12.jsonl:965 |
| 388 | 2026-12-20T19:35:27Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:966 |
| 389 | 2026-12-20T20:05:27Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 59h00m05s | docs/logs/main/events/2026-12.jsonl:967 |
| 390 | 2026-12-20T20:05:27Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:968 |
| 391 | 2026-12-20T20:35:27Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 59h30m05s | docs/logs/main/events/2026-12.jsonl:969 |
| 392 | 2026-12-20T20:35:27Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:970 |
| 393 | 2026-12-20T21:05:27Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 60h00m05s | docs/logs/main/events/2026-12.jsonl:971 |
| 394 | 2026-12-20T21:05:27Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:972 |
| 395 | 2026-12-20T21:35:27Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 60h30m05s | docs/logs/main/events/2026-12.jsonl:973 |
| 396 | 2026-12-20T21:35:27Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:974 |
| 397 | 2026-12-20T22:05:27Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-18T09:05:22Z 후 61h00m05s | docs/logs/main/events/2026-12.jsonl:975 |
| 398 | 2026-12-20T22:05:27Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:976 |
| 399 | 2026-12-20T22:34:47Z | main | `budget_honored` | `serve-qwen4-bf16-both` | budget_honored · floor_mib=22458 · arm_ceiling_mib=19386 · remaining_s=5440 · 창 시작 2026-12-20T22:34:47Z 후 0m00s | docs/logs/main/events/watchdog.jsonl:202 |
| 400 | 2026-12-20T23:07:31Z | main | `budget_declare` | `serve-qwen4-bf16-both` | 예산 선언(선언값 — 측정 아님 · 단 mem_total_mib 는 러너 측정) · floor_mib=22458 · weights_mib=69318 · kv_mib=24576 · overhead_mib=8192 · mem_total_mib=124544(러너가 기동 시 잰 노드 MemTotal — 선언값 아님(blackbox_session declare-budget --mem-total-mib = /proc/meminfo MemTotal)) · 기동 창 7/7: budget_renew 76회 · 닫힘 미관측(창이 열린 채 원장이 끝난다) · measured_utc 2026-12-17T10:50:35Z 는 이 창 밖(다른 기동 · 측정 뒤 — 이 측정과 무관할 수 있다) | docs/logs/main/events/2026-12.jsonl:982 |
| 401 | 2026-12-20T23:07:31Z | main | `serve_start` | — | serve_start · model=Qwen4-35B-A3B · tensor_parallel_size=1 · topology=single · session=serve-qwen4-bf16-both-20261220T230731Z | docs/logs/main/events/2026-12.jsonl:983 |
| 402 | 2026-12-20T23:07:32Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=7199 · 창 시작 2026-12-20T23:07:31Z 후 0m01s | docs/logs/main/events/2026-12.jsonl:984 |
| 403 | 2026-12-20T23:07:32Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:985 |
| 404 | 2026-12-20T23:07:58Z | main | `watchdog_highrate_hold` | — | watchdog_highrate_hold · mem_avail_mib=77739 · rate_mib_s=27395 · max_rate_mib_s=15574 · legacy_rule_would_trip=true · 라벨 없음 → serve-qwen4-bf16-both 선언 창 귀속(노드당 선언 슬롯 1개 · 창 시작 2026-12-20T23:07:31Z 후 0m27s) | docs/logs/main/events/watchdog.jsonl:203 |
| 405 | 2026-12-20T23:37:32Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 30m01s | docs/logs/main/events/2026-12.jsonl:986 |
| 406 | 2026-12-20T23:37:32Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:987 |
| 407 | 2026-12-21T00:07:32Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 1h00m01s | docs/logs/main/events/2026-12.jsonl:988 |
| 408 | 2026-12-21T00:07:32Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:989 |
| 409 | 2026-12-21T00:37:32Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 1h30m01s | docs/logs/main/events/2026-12.jsonl:990 |
| 410 | 2026-12-21T00:37:32Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:991 |
| 411 | 2026-12-21T01:07:32Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 2h00m01s | docs/logs/main/events/2026-12.jsonl:992 |
| 412 | 2026-12-21T01:07:32Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:993 |
| 413 | 2026-12-21T01:37:32Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 2h30m01s | docs/logs/main/events/2026-12.jsonl:994 |
| 414 | 2026-12-21T01:37:32Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:995 |
| 415 | 2026-12-21T02:07:32Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 3h00m01s | docs/logs/main/events/2026-12.jsonl:996 |
| 416 | 2026-12-21T02:07:32Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:997 |
| 417 | 2026-12-21T02:37:32Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 3h30m01s | docs/logs/main/events/2026-12.jsonl:998 |
| 418 | 2026-12-21T02:37:32Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:999 |
| 419 | 2026-12-21T03:07:32Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 4h00m01s | docs/logs/main/events/2026-12.jsonl:1000 |
| 420 | 2026-12-21T03:07:32Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1001 |
| 421 | 2026-12-21T03:37:32Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 4h30m01s | docs/logs/main/events/2026-12.jsonl:1002 |
| 422 | 2026-12-21T03:37:32Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1003 |
| 423 | 2026-12-21T04:07:32Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 5h00m01s | docs/logs/main/events/2026-12.jsonl:1004 |
| 424 | 2026-12-21T04:07:32Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1005 |
| 425 | 2026-12-21T04:37:32Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 5h30m01s | docs/logs/main/events/2026-12.jsonl:1006 |
| 426 | 2026-12-21T04:37:32Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1007 |
| 427 | 2026-12-21T05:07:32Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 6h00m01s | docs/logs/main/events/2026-12.jsonl:1008 |
| 428 | 2026-12-21T05:07:32Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1009 |
| 429 | 2026-12-21T05:37:32Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 6h30m01s | docs/logs/main/events/2026-12.jsonl:1010 |
| 430 | 2026-12-21T05:37:32Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1011 |
| 431 | 2026-12-21T06:07:32Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 7h00m01s | docs/logs/main/events/2026-12.jsonl:1012 |
| 432 | 2026-12-21T06:07:32Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1013 |
| 433 | 2026-12-21T06:37:32Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 7h30m01s | docs/logs/main/events/2026-12.jsonl:1014 |
| 434 | 2026-12-21T06:37:32Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1015 |
| 435 | 2026-12-21T07:07:32Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 8h00m01s | docs/logs/main/events/2026-12.jsonl:1016 |
| 436 | 2026-12-21T07:07:32Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1017 |
| 437 | 2026-12-21T07:37:32Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 8h30m01s | docs/logs/main/events/2026-12.jsonl:1018 |
| 438 | 2026-12-21T07:37:32Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1019 |
| 439 | 2026-12-21T08:07:32Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 9h00m01s | docs/logs/main/events/2026-12.jsonl:1020 |
| 440 | 2026-12-21T08:07:32Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1021 |
| 441 | 2026-12-21T08:37:32Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 9h30m01s | docs/logs/main/events/2026-12.jsonl:1022 |
| 442 | 2026-12-21T08:37:32Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1023 |
| 443 | 2026-12-21T09:07:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5399 · 창 시작 2026-12-20T23:07:31Z 후 10h00m02s | docs/logs/main/events/2026-12.jsonl:1024 |
| 444 | 2026-12-21T09:07:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1025 |
| 445 | 2026-12-21T09:37:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 10h30m02s | docs/logs/main/events/2026-12.jsonl:1026 |
| 446 | 2026-12-21T09:37:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1027 |
| 447 | 2026-12-21T10:07:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 11h00m02s | docs/logs/main/events/2026-12.jsonl:1028 |
| 448 | 2026-12-21T10:07:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1029 |
| 449 | 2026-12-21T10:37:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 11h30m02s | docs/logs/main/events/2026-12.jsonl:1030 |
| 450 | 2026-12-21T10:37:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1031 |
| 451 | 2026-12-21T11:07:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 12h00m02s | docs/logs/main/events/2026-12.jsonl:1032 |
| 452 | 2026-12-21T11:07:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1033 |
| 453 | 2026-12-21T11:37:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 12h30m02s | docs/logs/main/events/2026-12.jsonl:1034 |
| 454 | 2026-12-21T11:37:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1035 |
| 455 | 2026-12-21T12:07:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 13h00m02s | docs/logs/main/events/2026-12.jsonl:1036 |
| 456 | 2026-12-21T12:07:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1037 |
| 457 | 2026-12-21T12:37:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 13h30m02s | docs/logs/main/events/2026-12.jsonl:1038 |
| 458 | 2026-12-21T12:37:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1039 |
| 459 | 2026-12-21T13:07:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 14h00m02s | docs/logs/main/events/2026-12.jsonl:1040 |
| 460 | 2026-12-21T13:07:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1041 |
| 461 | 2026-12-21T13:37:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 14h30m02s | docs/logs/main/events/2026-12.jsonl:1042 |
| 462 | 2026-12-21T13:37:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1043 |
| 463 | 2026-12-21T14:07:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 15h00m02s | docs/logs/main/events/2026-12.jsonl:1044 |
| 464 | 2026-12-21T14:07:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1045 |
| 465 | 2026-12-21T14:37:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 15h30m02s | docs/logs/main/events/2026-12.jsonl:1046 |
| 466 | 2026-12-21T14:37:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1047 |
| 467 | 2026-12-21T15:07:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 16h00m02s | docs/logs/main/events/2026-12.jsonl:1049 |
| 468 | 2026-12-21T15:07:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1050 |
| 469 | 2026-12-21T15:37:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 16h30m02s | docs/logs/main/events/2026-12.jsonl:1051 |
| 470 | 2026-12-21T15:37:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1052 |
| 471 | 2026-12-21T16:07:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 17h00m02s | docs/logs/main/events/2026-12.jsonl:1053 |
| 472 | 2026-12-21T16:07:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1054 |
| 473 | 2026-12-21T16:37:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 17h30m02s | docs/logs/main/events/2026-12.jsonl:1055 |
| 474 | 2026-12-21T16:37:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1056 |
| 475 | 2026-12-21T17:07:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 18h00m02s | docs/logs/main/events/2026-12.jsonl:1057 |
| 476 | 2026-12-21T17:07:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1058 |
| 477 | 2026-12-21T17:37:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 18h30m02s | docs/logs/main/events/2026-12.jsonl:1059 |
| 478 | 2026-12-21T17:37:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1060 |
| 479 | 2026-12-21T18:07:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 19h00m02s | docs/logs/main/events/2026-12.jsonl:1061 |
| 480 | 2026-12-21T18:07:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1062 |
| 481 | 2026-12-21T18:37:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 19h30m02s | docs/logs/main/events/2026-12.jsonl:1063 |
| 482 | 2026-12-21T18:37:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1064 |
| 483 | 2026-12-21T19:07:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 20h00m02s | docs/logs/main/events/2026-12.jsonl:1065 |
| 484 | 2026-12-21T19:07:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1066 |
| 485 | 2026-12-21T19:37:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 20h30m02s | docs/logs/main/events/2026-12.jsonl:1067 |
| 486 | 2026-12-21T19:37:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1068 |
| 487 | 2026-12-21T20:07:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 21h00m02s | docs/logs/main/events/2026-12.jsonl:1069 |
| 488 | 2026-12-21T20:07:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1070 |
| 489 | 2026-12-21T20:37:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 21h30m02s | docs/logs/main/events/2026-12.jsonl:1071 |
| 490 | 2026-12-21T20:37:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1072 |
| 491 | 2026-12-21T21:07:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 22h00m02s | docs/logs/main/events/2026-12.jsonl:1073 |
| 492 | 2026-12-21T21:07:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1074 |
| 493 | 2026-12-21T21:37:33Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 22h30m02s | docs/logs/main/events/2026-12.jsonl:1075 |
| 494 | 2026-12-21T21:37:33Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1076 |
| 495 | 2026-12-21T22:07:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5399 · 창 시작 2026-12-20T23:07:31Z 후 23h00m03s | docs/logs/main/events/2026-12.jsonl:1077 |
| 496 | 2026-12-21T22:07:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1078 |
| 497 | 2026-12-21T22:37:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 23h30m03s | docs/logs/main/events/2026-12.jsonl:1079 |
| 498 | 2026-12-21T22:37:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1080 |
| 499 | 2026-12-21T23:07:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 24h00m03s | docs/logs/main/events/2026-12.jsonl:1081 |
| 500 | 2026-12-21T23:07:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1082 |
| 501 | 2026-12-21T23:37:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 24h30m03s | docs/logs/main/events/2026-12.jsonl:1083 |
| 502 | 2026-12-21T23:37:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1084 |
| 503 | 2026-12-22T00:07:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 25h00m03s | docs/logs/main/events/2026-12.jsonl:1085 |
| 504 | 2026-12-22T00:07:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1086 |
| 505 | 2026-12-22T00:37:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 25h30m03s | docs/logs/main/events/2026-12.jsonl:1087 |
| 506 | 2026-12-22T00:37:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1088 |
| 507 | 2026-12-22T01:07:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 26h00m03s | docs/logs/main/events/2026-12.jsonl:1089 |
| 508 | 2026-12-22T01:07:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1090 |
| 509 | 2026-12-22T01:37:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 26h30m03s | docs/logs/main/events/2026-12.jsonl:1091 |
| 510 | 2026-12-22T01:37:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1092 |
| 511 | 2026-12-22T02:07:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 27h00m03s | docs/logs/main/events/2026-12.jsonl:1093 |
| 512 | 2026-12-22T02:07:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1094 |
| 513 | 2026-12-22T02:37:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 27h30m03s | docs/logs/main/events/2026-12.jsonl:1095 |
| 514 | 2026-12-22T02:37:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1096 |
| 515 | 2026-12-22T03:07:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 28h00m03s | docs/logs/main/events/2026-12.jsonl:1097 |
| 516 | 2026-12-22T03:07:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1098 |
| 517 | 2026-12-22T03:37:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 28h30m03s | docs/logs/main/events/2026-12.jsonl:1099 |
| 518 | 2026-12-22T03:37:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1100 |
| 519 | 2026-12-22T04:07:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 29h00m03s | docs/logs/main/events/2026-12.jsonl:1101 |
| 520 | 2026-12-22T04:07:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1102 |
| 521 | 2026-12-22T04:37:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 29h30m03s | docs/logs/main/events/2026-12.jsonl:1103 |
| 522 | 2026-12-22T04:37:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1104 |
| 523 | 2026-12-22T05:07:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 30h00m03s | docs/logs/main/events/2026-12.jsonl:1105 |
| 524 | 2026-12-22T05:07:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1106 |
| 525 | 2026-12-22T05:37:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 30h30m03s | docs/logs/main/events/2026-12.jsonl:1107 |
| 526 | 2026-12-22T05:37:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1108 |
| 527 | 2026-12-22T06:07:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 31h00m03s | docs/logs/main/events/2026-12.jsonl:1109 |
| 528 | 2026-12-22T06:07:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1110 |
| 529 | 2026-12-22T06:37:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 31h30m03s | docs/logs/main/events/2026-12.jsonl:1111 |
| 530 | 2026-12-22T06:37:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1112 |
| 531 | 2026-12-22T07:07:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 32h00m03s | docs/logs/main/events/2026-12.jsonl:1113 |
| 532 | 2026-12-22T07:07:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1114 |
| 533 | 2026-12-22T07:37:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 32h30m03s | docs/logs/main/events/2026-12.jsonl:1115 |
| 534 | 2026-12-22T07:37:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1116 |
| 535 | 2026-12-22T08:07:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 33h00m03s | docs/logs/main/events/2026-12.jsonl:1117 |
| 536 | 2026-12-22T08:07:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1118 |
| 537 | 2026-12-22T08:37:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 33h30m03s | docs/logs/main/events/2026-12.jsonl:1119 |
| 538 | 2026-12-22T08:37:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1120 |
| 539 | 2026-12-22T09:07:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 34h00m03s | docs/logs/main/events/2026-12.jsonl:1121 |
| 540 | 2026-12-22T09:07:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1122 |
| 541 | 2026-12-22T09:37:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 34h30m03s | docs/logs/main/events/2026-12.jsonl:1123 |
| 542 | 2026-12-22T09:37:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1124 |
| 543 | 2026-12-22T10:07:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 35h00m03s | docs/logs/main/events/2026-12.jsonl:1125 |
| 544 | 2026-12-22T10:07:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1126 |
| 545 | 2026-12-22T10:37:34Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 35h30m03s | docs/logs/main/events/2026-12.jsonl:1127 |
| 546 | 2026-12-22T10:37:34Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1128 |
| 547 | 2026-12-22T11:07:35Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5399 · 창 시작 2026-12-20T23:07:31Z 후 36h00m04s | docs/logs/main/events/2026-12.jsonl:1129 |
| 548 | 2026-12-22T11:07:35Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1130 |
| 549 | 2026-12-22T11:37:35Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 36h30m04s | docs/logs/main/events/2026-12.jsonl:1131 |
| 550 | 2026-12-22T11:37:35Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1132 |
| 551 | 2026-12-22T12:07:35Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 37h00m04s | docs/logs/main/events/2026-12.jsonl:1133 |
| 552 | 2026-12-22T12:07:35Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1134 |
| 553 | 2026-12-22T12:37:35Z | main | `budget_renew` | `serve-qwen4-bf16-both` | budget_renew · floor_mib=22458 · ttl_s=7200 · remaining_before_s=5400 · 창 시작 2026-12-20T23:07:31Z 후 37h30m04s | docs/logs/main/events/2026-12.jsonl:1135 |
| 554 | 2026-12-22T12:37:35Z | main | `share_renew` | `qwen4-bf16-both` | share_renew ·  | docs/logs/main/events/2026-12.jsonl:1136 |

**기동 시도**(예산 선언 `budget_declare` 마다 한 시도 · 같은 노드의 이어지는 행과 선언 없는 노드(엔진 로그)의 그 시각 행을 묶었다 · 사살 · 트립 · 거부는 닫힘과 따로 센다 · `measurement` 행은 측정 기록이라 시도로 세지 않는다(위 표에만) — 해석은 저작자 몫)

| 시도 | 노드 | label | 선언(UTC) | 갱신(renew) | 사살 · 트립 · 거부 | 닫힘 | 그 밖 행 |
|---|---|---|---|---|---|---|---|
| 1 | main | `serve-qwen4-bf16-qsa`(라벨 다름 — 같은 노드 · 이 셀 라벨 아님) | 2026-12-17T07:46:36Z | 1회 · 첫 2026-12-17T07:46:37Z | 없음 | `budget_clear` 2026-12-17T07:50:27Z | 3 |
| 2 | main | `serve-qwen4-bf16-both` | 2026-12-17T07:50:27Z | 1회 · 첫 2026-12-17T07:50:28Z | 없음 | `budget_clear` 2026-12-17T07:54:48Z | 7 |
| 3 | main | `serve-qwen4-bf16-both2`(라벨 다름 — 같은 노드 · 이 셀 라벨 아님) | 2026-12-17T07:54:48Z | 1회 · 첫 2026-12-17T07:54:49Z | 없음 | `budget_clear` 2026-12-17T07:59:14Z | 0 |
| 4 | main | `serve-qwen4-bf16-both2`(라벨 다름 — 같은 노드 · 이 셀 라벨 아님) | 2026-12-17T09:21:33Z | 1회 · 첫 2026-12-17T09:21:34Z | 없음 | `budget_clear` 2026-12-17T09:49:20Z | 0 |
| 5 | main | `serve-qwen4-bf16-both` | 2026-12-17T09:49:20Z | 1회 · 첫 2026-12-17T09:49:21Z | 없음 | `budget_clear` 2026-12-17T10:16:54Z | 8 |
| 6 | main | `serve-qwen4-bf16-both` | 2026-12-17T10:16:54Z | 1회 · 첫 2026-12-17T10:16:55Z | 없음 | `budget_clear` 2026-12-17T10:22:15Z | 8 |
| 7 | main | `serve-qwen4-bf16-both` | 2026-12-17T10:22:15Z | 1회 · 첫 2026-12-17T10:22:16Z | 없음 | `budget_clear` 2026-12-17T10:30:08Z | 7 |
| 8 | main | `serve-qwen4-bf16-both` | 2026-12-17T10:30:08Z | 39회 · 첫 2026-12-17T10:30:09Z | 없음 | `budget_clear` 2026-12-18T04:25:43Z | 49 |
| 9 | main | `serve-qwen4-bf16-both` | 2026-12-18T09:05:22Z | 123회 · 첫 2026-12-18T09:05:22Z | 없음 | —(닫힘 행 없음) | 129 |
| 10 | main | `serve-qwen4-bf16-both` | 2026-12-20T23:07:31Z | 76회 · 첫 2026-12-20T23:07:32Z | 없음 | —(닫힘 행 없음) | 78 |
<!-- /FACT:event_timeline -->

<!-- FACT:measurement_env -->
_측정 실행의 env 관측 없음 — 측정 엔진 로그에서 env echo 줄(`<KEY> set by environment to <VALUE>` 등)을 찾지 못했다(evidence.measurement_env_observed · 부재 ≠ 미설정)._
<!-- /FACT:measurement_env -->

> 이 절이 답하는 질문: 수신자가 이 zip 만으로 이 셀을 다시 띄우려면 어떤 순서로 무엇을 하고, 각 단계의 성공을 무엇으로 판정하며, 얼마나 기다려야 하는가?

1. 단일 노드에서 모델 가중치와 tokenizer-compat를 접근 가능한 모델 경로에 준비하고 읽기 전용 마운트를 확인한다. 필요한 env 형상과 YAML은 artifacts/triplet을 참조한다. 가중치 revision은 미관측이다.
2. source-build 입력과 두 파생 이미지 층을 확인해 빌드한다. 포함된 파일의 바이트 일치와 해당 이미지에서 적용됐는지는 별개의 관측이다. 재빌드 시간은 미관측이다.
3. 메모리 예산은 가중치와 절대 KV, 호스트 overhead를 포함하여 선언한다. 실행기 기준 health 200과 추론 1회를 확인한다. 기동 시도 범위는 위 표대로 캠페인 경계가 없어 다른 시점 행이 섞일 수 있다. 총 소요는 미관측이다.
4. `EASY_GB10_GEMM`과 `EASY_GB10_QSA`의 값, 그리고 엔진 로그의 등록 서명을 확인한다. 측정 당시 env echo가 없으므로 선언과 실측을 혼동하지 않는다. 기능 스모크 후 03의 측정 도구와 입력 조건으로 성능을 다시 잰다.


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

### 가중치와 토크나이저
사람이 승인한 기존 체크포인트는 `<manifest.custom_model_paths.Qwen4-35B-A3B>`에 등록돼 있다. 획득 명령과 HF revision은 미관측이므로 외부 저장소와 파일의 일치 여부는 별도 확인한다. tokenizer-compat 경로는 artifacts/triplet의 YAML을 참조한다.
### 스테이징
Engram disk_offload가 선언돼 있다. 스테이징 파일과 위치의 재현 절차는 이 초안에서 완전하게 관측되지 않았으므로 원래 운용 문서를 확인하고 재검증한다.
### 네트워크
베이스 이미지와 소스가 로컬에 없으면 네트워크가 필요하다. 사전 승인된 이미지와 소스 핀을 준비해 오프라인 재빌드를 검토한다. 다운로드는 사람 승인 후 수행한다.

