---
name: upstream-version-watch
description: >-
  vLLM 업스트림 신버전을 추적해 변경을 독해하고, 커스텀 Docker 컨테이너 레이어(베이스 이미지·
  핵심 wheel·주변 의존성)의 bump를 제안한다. "vllm 업데이트", "vllm 버전 올려", "신규 vllm 버전
  반영", "컨테이너 버전 bump", "NGC 베이스 맞춰줘" 같은 지시에 발동. 제안만 하며, 실제 핀 변경·
  빌드·push는 rules/workflow.md 의 전파 워크플로(HITL 게이트)를 따른다.
---

# upstream-version-watch

업스트림 vLLM 을 추적해 **최신 버전 감지(사람 지시) → 변경 독해 → 레이어 bump 제안**까지 수행한다. 이 스킬은 **제안**하며, 실제 핀 적용·빌드·push 는 `AGENTS.md` 와 `rules/workflow.md` 의 HITL 게이트를 따른다.

> **§0.0 진입 전제 — 테라포밍-완수 Flag 게이트**: 컨테이너 빌드·렌더·bump 전 **Flag 확인 필수**. 미발급 시 **info-only**: vLLM GitHub 릴리즈 조회·버전해소 *설명* OK / **렌더·빌드·bump ✗** → `terraforming_node` 먼저로 redirect. 빌드 시 manifest `model_source`(managed|ephemeral|custom)로 compose 분기. **결정론 백스톱** = 빌드/렌더 작업 전 `bash skills/terraforming_node/scripts/manifest_contract.sh --topology <t> --require-flag` 실행(workflow S3 게이트 정본).

> 설계 원칙: **버전 문자열 해소는 결정론 스크립트**(`scripts/`, Rust ELF · Python 폴백 없음)가, 변경 요약·리스크 판단은 모델이 한다.

## Contract

- **Goal** — 대상 vLLM 버전을 결정론으로 해소해 컨테이너 레이어(NGC 베이스·wheel·deps·빌드트랙) bump 를 제안하고, 승인된 핀으로 렌더·빌드·스모크까지 진행한다.
- **When to invoke** — 사람의 "업데이트/bump" 지시 · `vllm-recipe-explorer` §5.5 escalation 수신 · arch-wall 변종 트랙 결정 필요 시. 자동 폴링·cron ✗.
- **Inputs** — 대상 버전(사람 지시; 없으면 `resolve_target_version.sh` 가 PEP 440 최종 릴리즈 최댓값 해소, 불가=fail-closed HITL) · `config.yaml` · `policies/requirements_ceiling_ledger.json` · `policies/source_build_ledger.json` · `output/<topology>/manifest.yaml` · 실패 시 빌드/serve 로그.
- **Outputs** — `resolved.json`(torch 핀·NGC 태그·wheel·build_track·변종·`upstream_delta` attestation) · `output/<t>/{Dockerfile*,docker-compose.yaml,requirements.txt,.env}` · bump 제안표 + risk-memo · 스모크 판정 · `/opt/easy-vllm/build_ledger.json` · 멀티 스모크 `{attestation,serve_proof}_<cell>.json`.
- **Mandatory procedural spine** — 아래 8단계(순서 고정).
- **State transitions** — Flag → 스모크 PASS 로 `runtime-ready` 근거를 만든다. `evidence-complete`/`promotion-ready` 판정은 `policies/runtime/completion_gate.sh` 소유.
- **HITL/safety boundaries** — 핀 변경·빌드·push 는 workflow S1–S4 HITL 게이트 · 스모크 모델 자동 다운로드 ✗ · 무증거 NGC/repo 오버라이드 ✗ · 추측 단정 ✗.
- **Deterministic commands** (`scripts/*.sh` → 노드 빌드 Rust ELF) — `resolve_target_version.sh` · `resolve_torch_pin.sh` · `resolve_ngc_tag.sh` · `resolve_wheel.sh` · `regen_requirements.sh` · `resolve_build_track.sh` · `judge_version_delta.sh` · `render_dockerfile.sh` · `slave_forward.sh` · `check_smoke_model.sh` · `classify_failure.sh` · `upstream_same_failure.sh` · `native_multinode_serve.sh` · `native_wheelhouse.sh` · `sync_to_sub.sh` · `multinode_serve_smoke.sh` · `single_serve_up.sh` · `single_serve_down.sh` · `container_inventory.sh` · `closing_sequence.sh` · `layer_ledger.sh` · `push_branches.sh` · `selftest_branch_sync.sh`.
- **Single Native** — Terraforming 이 설치한 절대 경로 `R/runtime/native/native_runtime` 을 사용한다([Owner installation and serving procedure](../terraforming_node/references/install/native_runtime.md)).
- **Handoff contract** — 입력 ← `terraforming_node`(Flag·HW) · escalation ← `vllm-recipe-explorer` §5.5 / `adversarial-benchmark` §7 · 출력 → rebuild 이미지로 `vllm-recipe-explorer` 재개.
- **Owns (state)** — `resolved.json` · `image-identity` · `build-track` · `sub-delivery` · `build-patch(pre/post)` · `fork-pin` · `build-ledger`.
- **3+1+1 소유 경계**(`rules/workflow.md` §3+1+1): **빌드 시점에 성립하는 것**(`build_patches_src/` pre · `build_patches/` post · 포크 핀 `VLLM_REPO`/`VLLM_REF` · 변종 `IMAGE_TAG`)은 이 스킬 소유다. serve 시점 산출물(트리플렛 3 + 런타임 패치)은 `vllm-recipe-explorer` 소유다.

## Mandatory procedural spine

앞 단계 산출 없이 뒤 단계로 가지 않는다.

1. **Flag 확인**(§0.0) — `manifest_contract.sh --topology <t> --require-flag`. 미발급이면 info-only 중단.
2. **resolve** — ⓪대상 버전 → ①torch 핀 → ②NGC 태그 → ③wheel URL → ④requirements 재생성(트랙별 원천 + 천장 판정) → ⑦빌드트랙 제안(`references/resolve-and-render.md` §1).
2.5. **delta judge** — `judge_version_delta.sh` 로 3축(A 빌드입력 · B 이식 스코프 · C 모델 코드경로) 판정 → `resolved.json#upstream_delta` 발행(손저작 금지 · 비0=실패 · `references/resolve-and-render.md` §1.5).
3. **bump 제안표 + risk-memo** — 사실 행은 스크립트 JSON 그대로, LLM 은 리스크 해석만(`references/resolve-and-render.md` §2). HITL 게이트 ①.
3.5. **HITL 게이트 ①.5** — `axis_A`·`axis_B.silent_revert_risk`·`unknown[]` 확인(`UNDETERMINED` 면 렌더 금지). 출구① 상속 시에만 게이트 ①.6(원장 사람 손 등재 · `references/source-build.md` §3.1).
4. **render 시퀀스** — template → (multi)`--materialize-configs` → `--materialize-env`. HITL 게이트 ②.
5. **(multi) sync to sub** — `sync_to_sub.sh` dry-run → `--apply`(Band2-only · `references/multinode-build.md`). 서브 정비·검증은 메인이 배달한 Rust ELF(`sub_runner`·`regen_build_patches_src`)가 수행한다(부재·아키 불일치 fail-closed).
6. **Docker 빌드·스모크** — 단일노드는 [resolve-and-render.md](references/resolve-and-render.md#docker-빌드와-스모크) 확인 후 `single_serve_up.sh`, 멀티는 `multinode_serve_smoke.sh`. 실패면 `classify_failure.sh` → §Failure routing. HITL 게이트 ③.
7. **escalation 수신 판정**(해당 시) — 아래 3출구.
8. **종결** — 커밋·문서·전파(workflow S4) 및 셀 단위 hint 제안. HITL 게이트 ④.

## Failure → reference routing

| 실패 신호 | 라우팅 대상 (정확 경로) |
|---|---|
| 빌드/스모크 실패 — class 판정이 먼저 필요 | `skills/upstream-version-watch/scripts/classify_failure.sh` |
| `requirements-fixable` · `unknown`(Model-C 참조-그라운디드) | `skills/upstream-version-watch/references/failure-recovery.md` |
| `source-build-class`(torch 2.11+ ABI 벽) · 빌드-바깥 native dep · 패치 래더 | `skills/upstream-version-watch/references/source-build.md` |
| 2노드 Ray 서빙 실패(OOM/NCCL-RDMA/join timeout) · 서브만 빌드 실패 | `skills/upstream-version-watch/references/multinode-build.md` |
| render 후 serve 가 `/mnt/models` 로 오마운트 · 해소값 재확인 | `skills/upstream-version-watch/references/resolve-and-render.md` |
| 미인식 `(NGC×vLLM)` 키로 렌더 막힘 · 상속 거부(`NOT eligible`) | `skills/upstream-version-watch/references/source-build.md` §3.1 |
| 델타 판정 `UNDETERMINED`/`UNKNOWN_PLANE` — 렌더 진입 불가 | `skills/upstream-version-watch/references/resolve-and-render.md` §1.5 |
| 스모크 모델이 NAS 에 부재 | `skills/upstream-version-watch/scripts/check_smoke_model.sh` |
| 서브 위임의 provider 실행문법이 필요 | `skills/terraforming_node/references/orchestration/agent-control-adapter.md` |

## escalation 수신 — recipe 핸드오프 → 버전핀 소유·3출구

> `vllm-recipe-explorer` §5.5 가 발견·승인해 넘긴 핸드오프의 수신점(절차 정본: `rules/workflow.md` §escalation 역루프). 무승인/무증거 수신 ✗.

- **(i) 공식 bump** — 더 새 공식 vLLM 릴리즈에서 지원 → 표준 bump 경로(S1–S3 HITL).
- **(ii) 커스텀/포크핀** — 모델카드가 포크·미머지 PR 지목 → fork **SHA 핀**(`VLLM_REPO`/`VLLM_REF`) + `…-source-<변종>` 변종 트랙(`resolved.json` `source_build_variants`). 거버넌스: 클러스터-와이드 이미지 · **기존모델 회귀 재스모크** · **단일 변종-트랙** · **무증거 오버라이드 금지**(`references/source-build.md` §5).
- **(iii) 음성정직** — 공식·포크 모두 부재(transformers-only) → *"현재 vLLM으로 서빙 불가"* 보고. 단 `skills/wiki-desk/reference/references.md` §5 최소범위 레시피 수행 + testlog "탐색 증거" 기록 후에만 허용.
- **최종 중재 = 스모크**. rebuild 후 같은 실패 지문이 재출현하면 `scripts/upstream_same_failure.sh` 가 `upstream_same_failure` → Model-C 로 순환을 차단한다(횟수 상한 ✗). 완료 후 rebuild 이미지로 `vllm-recipe-explorer` 재진입.

## hint 태그 발동 (bump closer)

bump 사이클 안에서 서빙 기록이 남은 **셀마다** `hint-publisher`(`skills/hint-publisher/SKILL.md`) 발행을 제안한다(푸시는 사용자 승인 또는 캠페인 승인 목록이 있을 때만). 전달: 설정 이름·토폴로지(캠페인 id + 셀 id).

## 종료 시퀀스 (policy:BRANCH_CONSTITUTION_LAYERING)

작업 종료·브랜치 동기화는 `scripts/closing_sequence.sh` 를 실행한다(② 분류 Agent · ③ 승인 사람, push 는 메인 ssh 키 전용 · `ENV_SECRET_KEY_LEDGER` C3). 상세는 `references/closing-sequence.md`.

## 금지

- 사람 승인 없는 핀 변경·자동 push · 스모크 모델 자동 다운로드 · 버전/태그 추측 단정.
- 무증거 NGC 베이스/소스-repo 오버라이드 · 단계 건너뛴 부분 적용 빌드.
- **`INHERITED_SOURCE_BUILD_KEYS` 자동 등재** 및 `--allow-unvalidated` 우회(등재는 게이트 ①.6 사람 손).

## 보조 파일

**결정론 스크립트**
- `scripts/resolve_target_version.sh` · `resolve_torch_pin.sh` · `resolve_ngc_tag.sh` · `resolve_wheel.sh` · `resolve_build_track.sh` — ⓪~③·⑦ 버전/NGC/wheel/트랙 해소.
- `scripts/regen_requirements.sh` — ④ wheel(`--from-wheel-url`)·source-build(`--from-source-tag`)·설치본(`--use-installed`, 미검증) requirements 재생성 + 천장 원장 판정.
- `scripts/judge_version_delta.sh` — 2.5 델타 3축 판정(C축 미구현=`NOT_IMPLEMENTED`, `--self-test`/`--check-fixture`).
- `scripts/render_dockerfile.sh` — 렌더 시퀀스(template·`--materialize-configs`·`--materialize-env`·`--env-tier`) + source-build 가드 3출구.
- `scripts/slave_forward.sh` · `check_smoke_model.sh` — 멀티 slave 전달 집합 파생 · NAS 모델 실재 체크.
- `scripts/classify_failure.sh` + `failure_patterns.yaml` · `scripts/upstream_same_failure.sh` — 실패 분류 및 승인별 같은 실패 지문 비교(`model_c` 전환).
- `scripts/native_multinode_serve.sh` · `native_wheelhouse.sh` — native 멀티 서빙(`blackbox_session.sh`·`render_sub_env.sh` 연동, venv 생성·pip freeze 외 호스트 Python 0) 및 wheelhouse 빌드·검증.
- `scripts/sync_to_sub.sh` · `multinode_serve_smoke.sh` — 멀티노드 전달(dry-run/`--apply`, exit 7/13 차단) 및 2노드 Ray 서빙·스모크(`--down` 멀티 전용).
- `scripts/single_serve_up.sh` · `single_serve_down.sh` · `container_inventory.sh` — 단일노드 정규 기동·teardown·인벤토리(`references/serve-entrypoints.md`).
- `scripts/closing_sequence.sh` · `layer_ledger.sh` · `push_branches.sh` · `selftest_branch_sync.sh` — 종료 시퀀스·원장·푸시·격리 자체검사(메인 전용).

**조건부 references(필요할 때만 연다)**
- `references/resolve-and-render.md` — config 입력 · Phase 분기 · ①~⑦ 해소 근거 · render 시퀀스.
- `references/failure-recovery.md` — class 별 처방(requirements-fixable / source-build-class / 멀티 / arch-wall / unknown).
- `references/source-build.md` — Phase 2 소스빌드 · 패치 동결 · `build_patches/` · 패치 래더.
- `references/multinode-build.md` — 멀티노드 4단 절차 · Band2 경계 · 전달·스모크 상세.
- `references/serve-entrypoints.md` — 단일노드 기동·teardown·인벤토리 상세.
- `references/closing-sequence.md` — 종료 시퀀스(② 분류 · ③ 승인 · 갈라짐 판정).

**기타**: `<repo>/Dockerfile.source-build` · `config.example.yaml` · 외부 레퍼런스 정본 `skills/wiki-desk/reference/references.md`.
