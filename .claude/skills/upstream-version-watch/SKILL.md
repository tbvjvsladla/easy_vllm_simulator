---
name: upstream-version-watch
description: >-
  vLLM 업스트림 신버전을 추적해 변경을 독해하고, 커스텀 Docker 컨테이너 레이어(베이스 이미지·
  핵심 wheel·주변 의존성)의 bump를 제안한다. "vllm 업데이트", "vllm 버전 올려", "신규 vllm 버전
  반영", "컨테이너 버전 bump", "NGC 베이스 맞춰줘" 같은 지시에 발동. 제안만 하며, 실제 핀 변경·
  빌드·push는 .claude/rules/workflow.md 의 전파 워크플로(HITL 게이트)를 따른다.
---

# upstream-version-watch

업스트림 vLLM을 추적해 **최신 버전 감지(사람 지시) → 변경 독해 → 레이어 bump 제안**까지 수행한다.
이 스킬은 **제안한다.** 실제 적용은 핀 정책(`CLAUDE.md`)과 HITL 게이트(`.claude/rules/workflow.md`)를 따른다.

> **§0.0 진입 전제 — 테라포밍-완수 Flag 게이트 (헌법 §테라포밍-완수 Flag 게이트 따름정리 · plan_26063018)**: 컨테이너 빌드·렌더·bump(작업) 전 **Flag 확인 필수**. 미발급 시 **info-only**: vLLM GitHub 릴리즈 조회·버전해소 *설명* OK / **렌더·빌드·bump ✗** → "빌드는 HW(arch·cuda)·모델경로(manifest)를 알아야 — `terraforming_node` 먼저"로 redirect. 빌드 시 manifest `model_source`(managed|ephemeral|custom)로 compose 분기(P4). **결정론 백스톱** = 빌드/렌더 작업 *前* 에이전트가 `bash .claude/skills/terraforming_node/scripts/manifest_contract.sh --topology <t> --require-flag` 실행(workflow S3 게이트). upstream 은 main-only 빌딩블럭·다단계 빌드라 단일 작업스크립트 진입점이 분산 → recipe(replicated, main() 베이크-인)와 달리 **S3 워크플로 게이트가 정본**.

> 설계 원칙(하네스 엔지니어링): **버전 문자열 해소는 결정론적 스크립트**(`scripts/`)가, 변경 요약·
> 리스크 판단은 모델이 한다. 버전·태그를 추측(확률론)으로 단정하지 않는다.

## Contract

- **Goal** — 대상 vLLM 버전을 결정론으로 해소해 컨테이너 레이어(NGC 베이스·wheel·deps·빌드트랙) bump 를 제안하고, 승인된 핀으로 렌더·빌드·스모크까지 몰고 간다.
- **When to invoke** — 사람의 "업데이트/bump" 지시 · `vllm-recipe-explorer` §5.5 escalation 수신 · arch-wall 로 변종 트랙 결정이 필요할 때. 자동 폴링·cron ✗.
- **Inputs** — 대상 버전(사람 지시 · 없으면 `resolve_target_version.sh` 가 GitHub releases 의 PEP 440 최종 릴리즈 최댓값을 해소 · 불가 = fail-closed HITL) · `config.yaml`(스모크 config_name) · 추적 원장 `.claude/policies/requirements_ceiling_ledger.json`(천장)·`source_build_ledger.json`(검증 키·ray·컴파일 job 메모리) · `output/<topology>/manifest.yaml`(HW 사실·model_source) · 실패 시 빌드/serve 로그.
- **Outputs** — `resolved.json`(torch핀·NGC태그·wheel·build_track·변종·**`upstream_delta` 델타 attestation**) · `output/<t>/{Dockerfile*,docker-compose.yaml,requirements.txt,.env}` · bump 제안표 + risk-memo · 스모크 판정 · **이미지 안 빌드 원장 `/opt/easy-vllm/build_ledger.json`**(`references/source-build.md` §4.1) · **멀티 스모크의 `output/multi/benchlog/{attestation,serve_proof}_<cell>.json`**(`references/multinode-build.md` 6).
- **Mandatory procedural spine** — 아래 §Mandatory procedural spine 의 8단계(순서 고정).
- **State transitions** — Flag(전제) → 스모크 PASS 로 이미지의 `runtime-ready` 근거를 만든다. `evidence-complete`/`promotion-ready` 판정은 `.claude/policies/runtime/completion_gate.sh` 소유(이 문서가 자체 판정 ✗).
- **HITL/safety boundaries** — 핀 변경·빌드·push 는 workflow S1–S4 HITL 게이트 · 스모크 모델 자동 다운로드 ✗ · 무증거 NGC/repo 오버라이드 ✗ · 추측 단정 ✗("확인 필요").
- **Failure → reference routing** — 아래 §Failure → reference routing 표(증상 → 정확 경로).
- **Deterministic commands** (전부 Rust 런처 `scripts/*.sh` → 노드 빌드 ELF · Python 폴백 없음) — **`scripts/resolve_target_version.sh`** · `scripts/resolve_torch_pin.sh` · `resolve_ngc_tag.sh` · `resolve_wheel.sh` · `regen_requirements.sh`(wheel 트랙 `--from-wheel-url` · source-build 트랙 `--from-source-tag`(태그의 `requirements/cuda.txt`+`-r`) · 천장 원장 판정 duplicate/withdrawn/applied/not_applicable 을 헤더와 `--resolved` 에 기록 · `--use-installed` = 선언 PYTHONPATH 의 설치본 — 컨테이너 설치본은 꺼낸 dist-info 를 PYTHONPATH 로 선언 · **미검증**) · `resolve_build_track.sh` · **`judge_version_delta.sh`** · `render_dockerfile.sh`(+ 공개 `--env-tier`) · **`slave_forward.sh`**(멀티 slave 전달 집합 · compose 참조 파생 단일 소유 — 스모크·hint 공용) · `check_smoke_model.sh` · **`native_multinode_serve.sh`**(Rust 런처 — up(--apply 포함)·client·down·`--self-test`; 블랙박스 세션 도구는 두 노드 모두 `bash` 로 Rust 런처 `blackbox_session.sh`(`terraforming_node/scripts/node_blackbox/` · 서브는 `render_sub_env.sh` 가 배달한 사본)를 띄운다(Python ✗) · 서빙 대상 vLLM(venv `bin/vllm`) 말고 띄우는 호스트 Python 은 `up --apply` 가 서빙 venv 를 만들고 기록하는 두 자리 — `native_wheelhouse verify`(`python3.12 -m venv` 생성·pip 설치·import 탐침)와 그 venv 의 `python -m pip freeze --all` — 뿐이고 둘 다 py-boundary-guard 임시 허용(`.claude/rust/py-boundary-guard/rs_python_allowlist.tsv`)이다, 기동 기록의 PII 치환·스캔은 Rust `native_multinode/pii.rs` — 실패는 `native_launch_error` 로 표면화) · **`native_wheelhouse.sh`**(Rust 런처 — `build`·`verify`·`--self-test`; 메인 전용, 서브는 메인이 run root 에 put 한 같은 ELF) · **`selftest_branch_sync.sh`**(종료 시퀀스 기구 격리 픽스처 검사 · 메인 전용) · `classify_failure.sh` · `sync_to_sub.sh` · `multinode_serve_smoke.sh` · **`single_serve_up.sh`** · **`single_serve_down.sh`** · `container_inventory.sh`.
- **Single Native** uses Terraforming's installed absolute `R/.claude/runtime/native/native_runtime` for vLLM preparation, up, replacement and down. [Owner installation and serving procedure](../terraforming_node/references/install/native_runtime.md)
- **Handoff contract** — 입력 ← `terraforming_node`(Flag·HW) · escalation ← `vllm-recipe-explorer` §5.5 / `adversarial-benchmark` §7 · 출력 → rebuild 이미지로 `vllm-recipe-explorer` 전략수립 재개.
- **Owns (state)** — `resolved.json` · `image-identity` · `build-track` · `sub-delivery` · **`build-patch(pre/post)`** · **`fork-pin`**(포크 좌표·arch-wall 변종) · **`build-ledger`**(이미지 자기서술 · 멀티 serve 시점 attestation v2·serve proof)
- **3+1+1 소유 경계**(`plan_26081514` Q3/Step 4 · owner 표 정본 = `.claude/rules/workflow.md` §3+1+1): **빌드 시점에 성립하는 것**이 이 스킬 소유다 — `build_patches_src/`(pre · 컴파일 **전** 소스 수정) · `build_patches/`(post · 컴파일 **후** native 의존) · 포크 핀(`VLLM_REPO`/`VLLM_REF`)·변종 `IMAGE_TAG`. **serve 시점에 성립하는 것**(트리플렛 3 + 런타임 패치 `<model>_patch.py`)은 `vllm-recipe-explorer` 소유이며 이 스킬이 저작하지 않는다. **발견 ≠ 소유** — explorer 가 §5.5 로 발견해 넘긴 것을 이 스킬이 **소유·처방**한다(수신점 = 아래 §escalation 수신).

## Mandatory procedural spine

필수 순서다 — 앞 단계 산출 없이 뒤 단계로 가지 않는다(부분 적용 상태 빌드 금지 = 이 순서의 보장).

1. **Flag 확인**(§0.0) — `manifest_contract.sh --require-flag`. 미발급이면 여기서 멈추고 info-only.
2. **resolve** — ⓪대상 버전 → ①torch핀 → ②NGC 태그(레지스트리 최신부터) → ③wheel URL(`--base-cuda` 이하) → ④requirements 재생성(트랙별 원천 + 천장 판정) → ⑦빌드트랙 제안(사실 기반: torch 접두어 일치 ∧ arch wheel 자산 → wheel, 아니면 source-build). 명령·근거 = `references/resolve-and-render.md` §1.
2.5. **delta judge** — `judge_version_delta.sh` 로 `from_ref→to_ref` 3축 판정(A 빌드입력 · B 이식 스코프 · C 모델 코드경로) → `resolved.json#upstream_delta` attestation 발행. **3의 사실 행이 여기서 나온다**(손저작 금지 — 전사 오류가 구조적으로 불가능해진다). 비-0 = 델타 수집 실패(추정 금지). 계약 = `references/resolve-and-render.md` §1.5.
3. **bump 제안표 + risk-memo** — 사실 행은 스크립트 JSON 그대로, LLM 은 리스크 해석만(`references/resolve-and-render.md` §2). HITL 게이트 ①.
3.5. **HITL 게이트 ①.5** — 3축 verdict 를 **렌더 전** 사람이 확인: ⓐ `axis_A` 가 정말 ∅ 인지 ⓑ `axis_B.silent_revert_risk` 처리 계획 ⓒ `unknown[]` 이 비었는지. **`UNDETERMINED` 면 렌더 진입 금지.** 출구① 상속을 쓸 때만 **게이트 ①.6**(원장 한 줄을 **사람이 손으로** 추가) — 3출구 계약 = `references/source-build.md` §3.1.
4. **render 시퀀스** — template → (multi)`--materialize-configs` → `--materialize-env`. **단일 호출 아님**(누락 시 serve 잠복 실패). HITL 게이트 ②.
5. **(multi) sync to sub** — `sync_to_sub.sh` dry-run → `--apply`. Band2-only 전달 경계 = `references/multinode-build.md`.
   - 서브 측 정비·검증(빈 디렉터리 prune·경로명 검증·은퇴 소비자 스캔·source-port unbundle/verify)은 Python 이 아니라 메인이 평면 B 안에서 rsync 로 배달하는 Rust ELF(`sub_runner`·`regen_build_patches_src`, `rust/runtime/target/release/`)로 돈다 — 서브는 python3·cargo 불요. 메인 ELF 부재·아키 불일치는 트랜잭션 전 fail-closed(폴백 ✗).
6. **Docker 빌드·스모크** — 단일노드 이미지 빌드는 [resolve-and-render.md](references/resolve-and-render.md#docker-빌드와-스모크)의 manifest 확인 명령과 함께 실행하고, 서빙은 `single_serve_up.sh` 로 기동한다. 멀티는 빌드·서빙 요청을 `multinode_serve_smoke.sh` 로 실행한다. 각 서빙 진입점에서 NAS와 로드 전 전제를 확인한다. 실패면 ⑥`classify_failure.sh` 로 분기 → §Failure routing. HITL 게이트 ③.
7. **escalation 수신 판정**(있을 때만) — 아래 §escalation 3출구.
8. **종결** — 커밋·문서·전파(workflow S4). hint 태그 제안은 셀 단위다(아래 §hint). HITL 게이트 ④.

## Failure → reference routing

| 실패 신호 | 라우팅 대상 (정확 경로) |
|---|---|
| 빌드/스모크 실패 — class 판정이 먼저 필요 | `.claude/skills/upstream-version-watch/scripts/classify_failure.sh` |
| `requirements-fixable` · `unknown`(Model-C 참조-그라운디드) | `.claude/skills/upstream-version-watch/references/failure-recovery.md` |
| `source-build-class`(torch 2.11+ ABI 벽) · 빌드-바깥 native dep · 패치 래더 | `.claude/skills/upstream-version-watch/references/source-build.md` |
| 2노드 Ray 서빙 실패(OOM/NCCL-RDMA/join timeout) · 서브만 빌드 실패 | `.claude/skills/upstream-version-watch/references/multinode-build.md` |
| render 후 serve 가 `/mnt/models` 로 오마운트(결함#2) · 해소값 재확인 | `.claude/skills/upstream-version-watch/references/resolve-and-render.md` |
| 미인식 `(NGC×vLLM)` 키로 렌더가 막힘 · 상속 거부 스탠자(`NOT eligible`) | `.claude/skills/upstream-version-watch/references/source-build.md` §3.1(가드 3출구) |
| 델타 판정 `UNDETERMINED`/`UNKNOWN_PLANE` — 렌더 진입 불가 | `.claude/skills/upstream-version-watch/references/resolve-and-render.md` §1.5 |
| 스모크 모델이 NAS 에 부재 | `.claude/skills/upstream-version-watch/scripts/check_smoke_model.sh` |
| 서브 위임의 provider 실행문법이 필요 | `.claude/skills/terraforming_node/references/orchestration/agent-control-adapter.md` |

## escalation 수신 — recipe 핸드오프 → 버전핀 소유·3출구 (발견≠소유의 버전-bump 축)

> `vllm-recipe-explorer` §5.5가 "현 vLLM 불가"를 외부 교차검증으로 **발견**하고 사용자 승인을 거쳐 넘긴 핸드오프의 **수신점**. recipe는 발견·핸드오프까지, **버전핀 소유·처방·rebuild는 본 스킬**. 헌법 §escalation 역루프 따름정리 · `plan_26063009_19_14` · 절차-홈 `workflow.md` §escalation 역루프.

- **진입(승인 완료 전제)**: recipe가 첨부한 증거(구동불가 증상 + 외부 확증: HF 모델카드·vLLM GitHub issue/release/PR) 수신 → **버전해소 리서치**(release 노트·머지 PR·포크) → **3출구 판정**. 무승인/무증거 수신 ✗.
- **(i) 공식 bump** — 모델이 더 새 *공식* vLLM release 에서 지원 → **표준 bump 경로**(`workflow.md` S1–S3, HITL 게이트). 가장 단순한 출구.
- **(ii) 커스텀/포크핀** — 모델카드가 포크·미머지 PR 지목 → **source-repo 오버라이드**(fork **SHA 핀** `VLLM_REPO`/`VLLM_REF` build-arg) + `…-source-<변종>` superset 변종 트랙(`resolved.json` `source_build_variants`). 거버넌스 = 아치-enablement 변종 트랙 따름정리(클러스터-와이드 이미지·**기존모델 회귀 재스모크**·단일 변종-트랙·무증거 오버라이드 금지). 절차 정본 = `workflow.md` S3 arch-wall 분기 · 사다리 상세 = `references/source-build.md` §5.
- **(iii) 음성정직** — 공식·포크 모두 부재, transformers-only → *"현재 vLLM으로 서빙 불가"* 보고(없는 길 날조 ✗). **단 이 선언은 `.claude/skills/wiki-desk/reference/references.md` §5 최소범위 레시피 수행 + testlog "탐색 증거"(검색어·URL·일자) 기록 후에만 허용** — 가장 강한 부정 결론엔 가장 강한 증거.
- **최종 중재 = 스모크**(린트·이슈글 ≠ 서빙됨). **순환 차단** — rebuild 후도 미구동이면 사람 "업데이트" 승인 1회 안에서 재진입하되, 같은 실패 지문(분류 reason + 정규화한 핵심 로그 서명)이 다시 나오면 `upstream_same_failure` → Model-C(`scripts/upstream_same_failure.sh` · 횟수 상한 ✗ · 무한 bump ✗). 완료 후 rebuild 이미지로 `vllm-recipe-explorer` 재진입.

## hint 태그 발동 (bump closer) — **소유는 `hint-publisher`**

bump 사이클 안에서 서빙·측정·문서가 끝난 **셀마다**, 그 셀의 파생 이름(`hint.sh name --campaign <id> --cell <cell>` · 캠페인 밖이면 `--publication <topic>`)이 새 태그이면
hint 발행을 제안한다. 발동 규칙(셀 단위 · 제안 Y/N · 무인 자동 태깅 금지 · 승인 기록)의 정본은 `.claude/skills/hint-publisher/SKILL.md`
§1 이다 — 여기서 다시 적지 않는다. 옛 "bump 전체 종결부" 트리거는 발행을 캠페인 완주와 분리한 2026-09-08 결정과 어긋나 은퇴했다
(2026-09-21 `plan_26092119` §4.10).

> **2026-08-20 이관**(`plan_26082009`): 절차·엔진·계약·템플릿·린터의 정본은 **스킬 `hint-publisher`** 다.
> 이 스킬은 **제안 트리거만** 갖는다 — 발행 조건 A(서빙 성공)는 `vllm-recipe-explorer`,
> B(lite 계측)는 `adversarial-benchmark` 소유이므로 엔진이 여기 있을 이유가 없었다(배치 오류).
> 넘길 때 함께 전달할 것: 캠페인 id + 셀 id(캠페인 밖이면 발행 기록 토픽). 이름·증거·승격 기록은 `hint.sh publish` 가 셀 증거에서
> 파생한다(손 JSON ✗ · 2026-09-21).

절차 `.claude/skills/hint-publisher/SKILL.md` · 헌법 §hint 배포 레이어 따름정리 §발동 시점 ·
절차-홈 `workflow.md` S4 · 설계 `plan_26070222`·`plan_26071607`·`plan_26082008`. main-only(서브 미전파).

## 종료 시퀀스 — 커밋 → 브랜치 동기화 → 서브 전파 (policy:BRANCH_CONSTITUTION_LAYERING)

"브랜치 동기화"나 작업 종료 지시에는 `scripts/closing_sequence.sh` 가 돈다. 스크립트가 하지 않는 두 걸음은 ② 분류(Agent)와 ③ 승인(사람, 이 시퀀스의 유일한 사람 게이트)이다. 승인 뒤 ④~⑦에는 추가 프롬프트가 없고 branch push 는 메인에서 ssh 키로만 한다(규칙의 권위 = `ENV_SECRET_KEY_LEDGER` C3). 분류 질문·멈추는 자리·갈라짐 판정 규칙의 본문은 `references/closing-sequence.md` 다.

## 금지

- 사람 승인(HITL 게이트) 없는 핀 변경·자동 push.
- 스모크 모델 자동 다운로드(NAS 부재 시 중단·보고).
- 버전·태그·매핑을 추측으로 단정(불명은 "확인 필요").
- 무증거 NGC 베이스/소스-repo 오버라이드 · 단계 건너뛴 부분 적용 빌드.
- **`INHERITED_SOURCE_BUILD_KEYS` 자동 등재**(에이전트가 항목을 추가하는 것). 등재는 게이트 ①.6 의 **사람 손**이다 — Judge 산출물은 evidence 이지 approval 이 아니다. 부적격 상속을 `--allow-unvalidated` 로 우회하는 것도 금지(원장 결함은 고쳐야 한다).

## 보조 파일

**결정론 스크립트**
- `scripts/resolve_target_version.sh` — ⓪ 대상 버전(HITL 값 우선 · PEP 440 최종 릴리즈 · 불가 exit 3).
- `scripts/resolve_torch_pin.sh` `resolve_ngc_tag.sh` `resolve_wheel.sh` — ①②③ 해소(Rust 런처).
- `scripts/regen_requirements.sh` — ④ 호스트 wheel METADATA에서 requirements 재생성(`--from-wheel-url`); 준비된 Rust 실행 파일을 직접 기동한다.
- `scripts/regen_requirements.sh --use-installed` — 컨테이너 안 설치본의 정합 재생성(명령·미검증 표지 `references/resolve-and-render.md` ④′).
- `scripts/resolve_build_track.sh` — ⑦ 트랙 제안자(`--ngc-torch`·`--wheel-asset` 사실 판정 · `--track` 사람 지정 우선 · 최종은 스모크 중재).
- `scripts/judge_version_delta.sh` — 2.5 버전 델타 3축 영향판정(D0 수집 · D1 닫힌열거 평면 · D2 이식 스코프 교차 + 침묵-되돌림 프로브). `--self-test`/`--check-fixture` 회귀. **C축(D3·D4)은 미구현**(`NOT_IMPLEMENTED` · 전역 verdict 에서 제외).
- `scripts/render_dockerfile.sh` — 렌더 시퀀스(template · `--materialize-configs` · `--materialize-env`) + source-build 가드 3출구(상속/시도-빌드/발견 — `references/source-build.md` §3.1).
- `scripts/check_smoke_model.sh` — ⑤ no-download NAS 모델 실재 체크.
- `scripts/classify_failure.sh` + `failure_patterns.yaml` — ⑥ 실패 결정론 분류(미지→Model-C). Rust 실행 파일로 저장소 registry의 빌드/스모크 로그를 분류한다.
- `scripts/upstream_same_failure.sh` — ⑥ 재조정 루프의 같은 실패 지문 비교기(`--classify <분류 JSON> --log <로그> --ledger <승인별 append-only jsonl> --approval <업데이트 승인 id> --utc <UTC> [--record]`). 지문 = 분류 reason + 시각·주소·pid·경로 디렉터리를 결정론으로 걷어낸 핵심 로그 서명(공통 지문 원칙). 같은 승인 안의 재출현 = `stop_reason: upstream_same_failure` · `loop_decision: model_c`. HITL ③ 은 사람이다.
- `scripts/sync_to_sub.sh` — 멀티노드 [전달](dry-run 기본/`--apply`, 체크섬, 빌딩블럭 제외). 서브 원격 0 확증 실패는 exit 7, push 전송 차단은 exit 13(실패가 아니라 정상 차단 — 우회하지 않는다). 상세 `references/multinode-build.md`.
- `scripts/multinode_serve_smoke.sh` — 2노드 Ray 서빙+multi-smoke 오케스트레이션. **teardown(`--down`)은 멀티 전용**이다(경로가 `output/multi/` 고정 · SSH 슬레이브 전제). 스모크 합격 기준은 **생성 실재**다. 상세 `references/multinode-build.md`.
- `scripts/single_serve_up.sh` · `single_serve_down.sh` — 단일노드 정규 기동·teardown 진입점(예산 선언 → 그 다음 up, 실패하면 되돌린다). `scripts/container_inventory.sh` — read-only 인벤토리. 상세 `references/serve-entrypoints.md`.

**조건부 references(필요할 때만 연다)**
- `references/resolve-and-render.md` — config 입력 · Phase 분기 · ①~⑦ 해소 근거 · bump 매핑표 · render 시퀀스.
- `references/failure-recovery.md` — class 별 처방(requirements-fixable / source-build-class / 멀티 / arch-wall / unknown).
- `references/source-build.md` — Phase 2 소스빌드 · 패치 동결 라이프사이클 · `build_patches/` · 패치 래더.
- `references/multinode-build.md` — 멀티노드 4단 절차 + 학습(health 판정·ray 핀·Band2 경계) + 전달·스모크 스크립트 상세.
- `references/serve-entrypoints.md` — 단일노드 기동·teardown·인벤토리 진입점 상세.
- `references/closing-sequence.md` — 종료 시퀀스(② 분류 · ③ 승인 · 갈라짐 판정).

**기타**
- (서브노드 CC 페르소나·Agent_Card·통신프로토콜은 **`terraforming_node` 소유·렌더** — 이 스킬은 `sync_to_sub.sh`·`multinode_serve_smoke.sh` 제어평면만.)
- `<repo>/Dockerfile.source-build` — Phase 2 소스빌드 동결 산출물. `config.example.yaml` — 입력 스키마.
- 외부 레퍼런스 = **`.claude/skills/wiki-desk/reference/references.md`**(ID→URL 정규화·HW-스코프·부정판정 최소범위 레시피). 외부검색 전 1차 조회(warm-start).
