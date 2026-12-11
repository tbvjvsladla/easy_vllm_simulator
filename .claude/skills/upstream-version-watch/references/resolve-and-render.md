# resolve & render — 결정론 해소 상세 (조건부 reference)

> spine step 2(resolve)·step 3(bump 제안)·step 4(render)의 **세부 절차·근거**. SKILL.md 는 순서와 명령만
> 들고 있고, "왜 이 값이 정본인가"는 여기서 읽는다. 정본은 언제나 **스크립트 출력**이지 이 산문이 아니다.

## 0. 입력 (`config.yaml`)

사람이 미리 작성한 `config.yaml`(영속)을 읽는다. 없으면 `config.example.yaml` 참고해 요청한다.

- 대상 vLLM 버전: 사람이 지시한 버전이 우선이다. 없으면 `scripts/resolve_target_version.sh` 가 GitHub releases 의 태그를 PEP 440 으로 읽어 최종 릴리즈(pre/rc/dev 제외 · GitHub `prerelease` 표시와 무관) 최댓값을 고른다. 조회 불가·최종 릴리즈 없음 = exit 3(fail-closed · 사람이 `--version` 지정). 설정 파일에 기본 버전을 두지 않는다. cuda/manylinux는 미지정 — ③이 자동 도출.
- `smoke.single_node.config_name` / `smoke.multi_node.config_name`: 서빙 **트리플릿 키**.
  Docker 스모크는 아래 [Docker 빌드와 스모크](#docker-빌드와-스모크)의 진입점을 사용한다.
  모델 경로는 `configs/<config_name>.yaml`의 `model:`(/app/models/<벤더>/<모델>)에 있고, docker-compose가 NAS를 /app/models로 마운트.
- NGC 태그 프로빙은 고정 시작점이 없다 — `--start`/`--candidates` 를 주지 않으면 레지스트리(`nvcr.io` tags/list)의 `YY.MM-py3` 태그를 최신순으로 최대 `--months` 개 탐색한다(목록 판독 불가 = exit 5).
- 재조정 루프에는 횟수 상한이 없다. 같은 승인 안에서 같은 실패 지문이 다시 나오면 멈춘다(`scripts/upstream_same_failure.sh` · `failure-recovery.md` §1).

**하드 제약**: `configs/<config_name>.yaml`의 모델이 NAS 경로에 없으면 **다운로드하지 말고 중단·보고**.

### Docker 빌드와 스모크

단일노드의 Docker 이미지 빌드는 저장소 루트에서 아래 한 명령으로 실행한다. resolver가 성공해야 Compose가 실행된다.

```bash
build_method="$(bash .claude/skills/terraforming_node/scripts/scan_node.sh \
  --resolve-build-method --topology single --build-method docker)" \
  && [ "$build_method" = docker ] \
  && (cd output/single && docker compose --profile serve build)
```

단일 Docker 서빙은 `scripts/single_serve_up.sh <config_name> --build-method docker` 로 기동한다.
멀티 Docker 빌드와 서빙은 메인에서 `scripts/multinode_serve_smoke.sh <config_name> --build` 로 시작한다.
이미지만 빌드하려면 멀티에서 `--build-only` 를 사용한다.

## 0.5 Phase 분기 (torch 세대에 따른 빌드 경로 — Step 3 교훈)

- **wheel 트랙 우선(사실 판정 · plan_26120817 D8)**: 대상 vLLM 이 선언한 torch 핀이 선택한 NGC 이미지의 `PYTORCH_BUILD_VERSION` 과 접두어 일치하고 그 아키텍처의 wheel 자산이 실재하면 wheel 트랙을 제안한다. 손 임계값(torch 세대 경계)은 두지 않는다. 사람이 트랙을 지정하면 그것이 우선한다.
- **source build(검증됨)**: 접두어가 어긋나거나 arch wheel 자산이 없으면 source-build 를 사유와 함께 제안한다(HITL ①). 접두어가 어긋난 prebuilt `_C` 는 NGC alpha torch 와 C++ ABI가 어긋나
  스모크에서 실패한다(`docs/testlog/testlog_260607_2`). → **소스 빌드 경로**(`source-build.md`)로 전환: `_C`를 NGC torch에
  맞춰 직접 컴파일하면 ABI 벽이 해소된다. 0.22.1 검증 완료(`docs/testlog/testlog_260608_1`), 산출물 `Dockerfile.source-build`.
- resolve 후 ⑦ 이 위 사실로 분기를 제안하고, **스모크가 최종 중재자**다(빌드 성공 ≠ 서빙).
- **aarch64 트랙 가용성**: aarch64는 prebuilt wheel `cuNNN` 커버리지가 희소하고, cu129(CUDA12.9) wheel을 CUDA13.x 베이스에서 쓰는 것은
  forward-compat 의존(brittle)이다 → 많은 경우 **wheel 트랙이 부재**해 **source-build가 사실상 1차/유일** 경로가 된다.
  **단 cu-마이너 불일치 wheel 은 사전 기각 금지(전방호환 시도-우선 따름정리)** — CUDA minor forward-compat 로
  동작하는 경우가 많으니 wheel 자산이 실재하면 설치를 *시도*하고 스모크/`classify_failure` 가 중재한다
  (`failure_patterns.yaml` 의 forward-compat "신호"(requirements-fixable) 처리·`resolve_wheel.sh` 실자산-독해가 준거 패턴 —
  "brittle" = 리스크 라벨이지 불가 판정 아님). 타겟 arch/cuda는 `manifest.yaml`(scan)에서 읽는다(헌법에 박지 않음).

## 1. 해소 (결정론적 — `scripts/`)

대상 vLLM 버전에 대해 아래를 순서대로 실행해 사실을 수집한다(`docker` 필요 · 진입점은 Rust 런처 `scripts/*.sh` → 노드 빌드 ELF, Python 폴백 없음).

```bash
# ⓪ 대상 버전: 사람 지시가 있으면 --version, 없으면 PEP 440 최종 릴리즈 최댓값(조회 불가 = exit 3 · HITL)
V=$(bash .claude/skills/upstream-version-watch/scripts/resolve_target_version.sh [--version <사람 지시>] | jq -r .target_vllm_version); ARCH=$(uname -m)   # aarch64 | x86_64
# ① vLLM → torch 핀
bash .claude/skills/upstream-version-watch/scripts/resolve_torch_pin.sh "$V"
# ② torch 핀 → 매칭 NGC 태그 (PYTORCH_BUILD_VERSION 접두어 매칭, 최신 우선)
bash .claude/skills/upstream-version-watch/scripts/resolve_ngc_tag.sh <torch_prefix>   # 레지스트리 최신부터 · --arch 기본 = 호스트(arm64|amd64) · 사람이 정하면 --candidates
# ③ wheel URL (GitHub Release 자산 실재 검증, 404 방지)
bash .claude/skills/upstream-version-watch/scripts/resolve_wheel.sh "$V" --arch "$ARCH" --base-cuda <②의 cuda_version>   # 베이스 CUDA 이하 최고 cuNNN · 없으면 exit 6
# ④ requirements 재생성 — 트랙별 권위 소스 + 천장 원장 판정(헤더·resolved.json#requirements 에 기록)
bash .claude/skills/upstream-version-watch/scripts/regen_requirements.sh --from-wheel-url <wheel URL> --resolved resolved.json -o requirements.txt   # wheel 트랙: METADATA Requires-Dist
bash .claude/skills/upstream-version-watch/scripts/regen_requirements.sh --from-source-tag v"$V" --resolved resolved.json -o requirements.txt      # source-build 트랙: 태그의 requirements/cuda.txt(+ -r)
# ④′ 컨테이너 내부 정합(**미검증** — 컨테이너 실행 확인 전): 런처·ELF 는 호스트, 읽을 대상은 컨테이너의 vLLM 설치 메타데이터.
#    Rust --use-installed 는 선언된 PYTHONPATH(절대 경로)와 CPython 3.12 의 격리 검색 프로필 범위다 — 컨테이너의 dist-info 를 꺼내 선언한다.
D="$(mktemp -d)"
docker exec <컨테이너> sh -c 'cd /usr/local/lib/python3.12/dist-packages && tar -cf - vllm-*.dist-info' | tar -xf - -C "$D"
PYTHONPATH="$D" bash .claude/skills/upstream-version-watch/scripts/regen_requirements.sh --use-installed -o requirements.txt
# ⑤ no-download NAS 체크 (스모크 전): 모델 부재면 비0+중단·보고. --topology 필수(산출물 통로 output/<topology>/)
bash .claude/skills/upstream-version-watch/scripts/check_smoke_model.sh <config_name> --topology <single|multi> --repo .
# ⑥ 실패 분류 (빌드/스모크 실패 시): requirements-fixable(0)/source-build-class(1)/unknown(2)
docker logs <c> 2>&1 | bash .claude/skills/upstream-version-watch/scripts/classify_failure.sh
# ⑦ 빌드 트랙 제안 (proposer): torch 접두어 일치 ∧ arch wheel 자산 → wheel, 아니면 source-build(사유 · HITL ①) + SM arch(manifest scan)
bash .claude/skills/upstream-version-watch/scripts/resolve_build_track.sh --torch-pin <torch_pin> --ngc-torch <②의 build_version> --wheel-asset <③의 asset_name|none> --topology <single|multi>   # build_track.decision·source_build.torch_cuda_arch(← manifest compute_capability · --sm-arch 가 우선) → resolved.json
```

- ①torch 핀: vLLM `pyproject.toml` `[build-system].requires` 에서 추출.
- ②NGC 태그: `docker buildx imagetools inspect` 로 후보 태그의 `PYTORCH_BUILD_VERSION` 접두어를
  읽어 torch 핀과 매칭(skopeo 불필요). **접두어 매칭은 필요조건이지 충분조건 아님** — 스모크가 최종 중재자.
  접두어 일치는 prebuilt wheel 트랙의 요건이다(wheel `_C` 의 ABI). source-build 트랙은 렌더가 torch 핀을 걷어내
  NGC 베이스의 torch 를 그대로 쓰므로 이 불변식이 적용되지 않는다. 빌드트랙 판정과 세대 경계·보강 원칙은 ⑦이 소유한다.
- ③wheel: 실제 Release 자산명에서 `cuXXX`·`manylinux_X_YY`·arch를 읽어 URL 구성(추측 금지).
- ④deps: 원천은 빌드 트랙을 따른다 — wheel 트랙은 **wheel METADATA Requires-Dist**, source-build 트랙은 **태그의 `requirements/cuda.txt`(`-r` 포함)**. extra는 그대로 두어 pip가 transitive 해소(Option A).
  - **천장 원장(`.claude/policies/requirements_ceiling_ledger.json`)**: 항목마다 근거와 적용 vLLM 범위를 둔다. regen 은 대상 버전의 상류 선언과 PEP 440 범위 교집합으로 판정한다 — `duplicate`(상류가 같거나 더 엄격 · 미적용) · `withdrawn`(교집합 공집합 · 미적용 · 사유 기록 · HITL 없음) · `applied`(덧붙임) · `not_applicable`(범위 밖·미선언). 판정과 사유는 requirements 헤더·stdout·`resolved.json#requirements` 에 남는다. 원장 판독 불가, 원장 패키지의 상류 줄 판독 불가 = fail-closed. 새 천장은 근거와 함께 원장에 사람이 추가한다.
- ⑤NAS: `configs/<config_name>.yaml`의 `model:` 경로를 `/app/models` 마운트 하에서 확인. 부재 시 다운로드 금지·중단.
- ⑥분류: `failure_patterns.yaml`(시그니처→class)로 결정론 1차 분류. 미매칭=unknown→Model-C(`failure-recovery.md`).
- ⑦트랙 제안자(proposer): NGC `PYTORCH_BUILD_VERSION` 접두어 일치 ∧ arch wheel 자산 실재 → wheel, 아니면(또는 사실 미제공) source-build 를 사유와 함께 제안 · `--track` 사람 지정 우선 · SM arch(manifest scan) 매핑. **최종은 스모크 중재**.
  `build_track.decision`·`source_build.torch_cuda_arch`를 `resolved.json`에 채운다.

## 1.5 델타 판정 (Judge — spine 2.5 · HITL 게이트 ①.5)

`from_ref → to_ref` 의 변경이 **우리** 빌드/이식/기능에 닿는지를 3축으로 결정론 판정한다.
"동일빌드 vs 다른빌드"는 단일 질문이 아니다 — 같은 델타가 축에 따라 답이 갈린다.

```bash
# 로컬 clone 이 1차 권위(없으면 compare API 폴백 · 둘 다 실패면 비-0. 추정 금지)
bash .claude/skills/upstream-version-watch/scripts/judge_version_delta.sh \
  --from-ref v<old> --to-ref v<new> \
  --generated-kst <YYMMDDHH> \                       # 벽시계 금지 — 주입만
  --repo-cache <로컬 vLLM clone> \                    # 선택(권장)
  --resolved output/<t>/resolved.json --write-resolved \
  --provenance output/<t>/build_patches_src/PROVENANCE.json   # 이식 트랙일 때만
# 회귀: --self-test · --check-fixture <fixtures/version_delta_*.json>
```

| 축 | 질문 | 답이 바꾸는 것 |
|---|---|---|
| **A. 빌드입력 동일성** | 델타가 우리 빌드 입력(ABI·deps·csrc·빌드시스템)을 건드리는가 | 가드 키 **상속** 가부(§source-build.md §3.1 출구①) |
| **B. 이식 스코프 교차** | 델타가 **우리 번들이 덮어쓰는 파일**과 겹치는가 | 이식 **재파생** 필요 여부(침묵 되돌림 위험) |
| **C. 모델 코드경로 도달성** | 델타가 대상 모델이 실제로 도는 경로의 심볼에 닿는가 | 기능 재검증의 **성격**(거동검증 vs 재현확인). **미구현** |

- **verdict 는 worst-wins**: 어느 축이든 `UNDETERMINED` → 전역 `UNDETERMINED`; 아니면 `IMPACT` 하나라도 있으면 `IMPACT`.
  `NO_IMPACT` 는 **구현된 모든 축이 완전 커버리지로 계산됐을 때만** 나온다.
- **`UNDETERMINED` 는 무영향이 아니다** — 게이팅상 `IMPACT` 와 같게 취급하되 **기록은 분리**한다.
  미판정이 무영향으로 세탁되는 것을 막는 것이 이 설계의 첫 번째 목적이다.
- **닫힌 열거 밖 경로 = `UNKNOWN_PLANE` = fail-closed.** vLLM 레이아웃이 바뀌면 **막히지, 새지 않는다**.
- **C축은 스모크를 면제하지 않는다** — 현재 `NOT_IMPLEMENTED`(전역 verdict 에서 제외)이며,
  구현되더라도 *증거의 성격*만 바꾼다. `arbiter="smoke"` 는 어느 축에서도 불변이다.
- **axis_B 가 `IMPACT` 면 `regen_build_patches_src.sh derive` 재파생이 선행**한다. 정지조건은
  `silent_revert_risk == []`(위험분만 담기며, 전체 프로브는 `probes` 에 남는다 — `NO_REVERT` 도 증거다).
  ⚠ 파생 변종 번들은 **정의상 상류와 다르므로** `probes` 가 비지 않는다. 그것이 정상이며,
  `PROVENANCE.source` 의 파생-베이스 선언이 증거로 붙되 **verdict 는 fail-closed 로 유지**한다(선언 ≠ 증명).

**HITL 게이트 ①.5**(렌더 전): ⓐ `axis_A` 가 정말 ∅ 인지 ⓑ `axis_B.silent_revert_risk` 처리 계획
ⓒ `unknown[]` 이 비었는지. **`UNDETERMINED` 면 렌더 진입 금지.**

## 2. 레이어 bump 매핑 (제안 표)

①~④ 결과를 모아 표로 제안한다. **Dockerfile 의 휘발성 부분은 3개 ARG로 격리**되어 있으므로
(패턴 A — `VLLM_VERSION`·`CUDA_VERSION`·`VLLM_MANYLINUX`), 사람은 vLLM 버전만 지정하고 나머지는 스크립트가 채운다:

| 레이어 / Dockerfile 키 | 현재 | 제안 | 근거 |
|---|---|---|---|
| `FROM` 베이스 이미지 | `pytorch:<현재>` | ②`matched_tag` | torch 핀 접두어 매칭 |
| `ARG VLLM_VERSION` | `<현재>` | 대상 버전 | config.yaml |
| `ARG CUDA_VERSION` | `<현재>` | ③`cuda_version` | wheel 자산 cuXXX (자동) |
| `ARG VLLM_MANYLINUX` | `<현재>` | ③`manylinux` | wheel 자산 manylinux_X_YY (자동, 휘발성 격리) |
| `requirements.txt` | 현재 핀 | ④ ADDED/CHANGED | vLLM requirements/* delta |

> 휘발성 wheel 파일명(cuXXX·manylinux)은 버전마다 미세하게 바뀐다(예 0.21.0=2_34 → 0.22.1=2_28).
> 그래서 Dockerfile에 하드코딩하지 않고 `ARG VLLM_MANYLINUX`·`ARG CUDA_VERSION`으로 격리,
> ③`resolve_wheel.sh`가 GitHub 자산에서 실재 검증한 값으로 채운다. arch 는 빌드 시점 `$(uname -m)`.

**사실/판단 분리**: change-summary·bump 제안표의 **사실 행**(torch핀·NGC태그·wheel URL·requirements delta·
Dockerfile ARG·**버전 델타 파일/라인수**)은 ①~④ 및 §1.5 Judge 의 스크립트 JSON 출력(`resolved.json#upstream_delta`)을 **그대로 테이블화**한다.
델타 행을 손으로 옮겨 적지 않는다 — 실제로 `+5/-1` 을 `+6/-2` 로 옮겨 적은 전사 오류가 있었고, 가능했던 이유는 그 사실을 만들어 주는 스크립트가 없어서였다. LLM은 사실을 작성하지 않는다.
LLM 몫은 그 위의 **risk-memo(리스크 해석 + 실패 분류 근거)** 뿐이며, 스크립트 JSON에 없는 버전·URL·패키지명을
risk-memo에 새로 도입하지 않는다. 불명·미매칭은 **"확인 필요"**(Model-C).

## 2.5 render — 통로 산출 (호출 순서 · 결함#2 codify)

**render 는 단일 호출이 아니라 시퀀스다** — 빠뜨리면 serve 단계서 잠복 실패(NAS 미전파). `render_dockerfile.sh` 를 아래 순서로 부른다(전부 `--topology <single|multi>` · `--manifest output/<t>/manifest.yaml`):

```bash
# ① 컨테이너 정본(트랙별 requirements → Dockerfile + compose). requirements 가 먼저다 — 렌더의 RAY_REQUIREMENT 는 resolved.json#requirements 를 읽는다
bash .claude/skills/upstream-version-watch/scripts/regen_requirements.sh --from-wheel-url <…> --resolved resolved.json -o output/<t>/requirements.txt   # source-build 트랙은 --from-source-tag v<V>
bash .claude/skills/upstream-version-watch/scripts/render_dockerfile.sh --template <Dockerfile[.source-build].template> --manifest … --resolved resolved.json -o output/<t>/Dockerfile[.source-build]
bash .claude/skills/upstream-version-watch/scripts/render_dockerfile.sh --template docker-compose.template.yaml          --manifest … --resolved resolved.json -o output/<t>/docker-compose.yaml
# ② (multi 전용) 러너 스크립트 통로 materialize
bash .claude/skills/upstream-version-watch/scripts/render_dockerfile.sh --materialize-configs --topology <t>
# ③ serve-time env 통로 materialize (필수 — 누락 시 compose 가 /mnt/models 기본 마운트 → 모델 못 찾음. testlog_26062422 결함#2)
bash .claude/skills/upstream-version-watch/scripts/render_dockerfile.sh --materialize-env --topology <t>
```

- **렌더 파생값(plan_26120817 D9)**: `TORCH_CUDA_ARCH` ← resolved.source_build.torch_cuda_arch(manifest compute_capability) · `BUILD_JOBS` ← manifest `host_safety`(`host_cpu_count`·`host_ram_mib`−`mem_floor_mib`) ÷ `source_build_ledger.json` `compile_job_mib` · `RAY_REQUIREMENT` ← 대상 requirements 의 ray 선언, 없으면 원장 `ray` 항목 · source-build `IMAGE_TAG` 의 cu ← NGC cuda_version. 어느 것이든 원천이 없으면 렌더가 fail-closed 한다(손 기본값 없음). `--canonical-kind` 는 그 bump 의 `--resolved` 를 요구한다 — `assets/current-production-resolution.json` 은 마지막 검증 실적 기록이지 기본값이 아니다.
- **③ `--materialize-env` 가 정본**: manifest.nas_model_path + tiktoken_cache → `output/<t>/.env`(compose 변수치환). serve 가 의존하는 `NAS_MODEL_PATH`·`TIKTOKEN_HOST_PATH` 를 manifest 에서 박는다. 헌법 `serve-time env 통로 불변식` 참조. nas_model_path 부재면 fail-loud(무증거 진행 금지).
- 단계 독립: ③의 fail-loud 가 ①(template render)를 막지 않는다(각 호출 분리). dormant single(`nodes:[]`)도 manifest 의 nas_model_path 만 있으면 ③ 성립.
