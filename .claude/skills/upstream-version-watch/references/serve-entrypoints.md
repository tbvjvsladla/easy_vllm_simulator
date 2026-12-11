# 단일노드 서빙 진입점 상세 (조건부 reference · SKILL.md 보조 파일에서 옮김)

- `scripts/single_serve_up.sh` — **단일노드 정규 기동 진입점**(2026-09-04 신설 · `plan_26090419` P1).
  `bash .claude/skills/upstream-version-watch/scripts/single_serve_up.sh <config> [--dry-run] [--ready-max 600] …`. 7단계(통로·전제 · 모델+로드-전
  RAM 게이트 · **예산 선언** · 블랙박스 세션 · compose up(두 env-file) · 예산 갱신 루프 · health 대기).
  **순서가 곧 판정 기준이다** — 예산 선언 → *그 다음* up. 사후 선언은 무의미하다(로드 골짜기는
  이미 지나갔다). 입력(weights·kv·tp)은 `check_smoke_model.sh --emit-gate-params` 한 곳에서
  **파생**한다(손저작 ✗). 어느 단계든 실패하면 `single_serve_down.sh` 로 **되돌린다** — 반쯤
  올라간 서빙과 남은 예산 선언은 다음 로드를 *남의 바닥*으로 무장시킨다.
  이 경로가 없을 때는 사람이 `docker compose up` 을 직접 쳤고, 그것은 예산선언·워치독
  무장이 빠진 **무보호 기동**이었다(`workflow.md` §막힘 3분류의 침묵 누락 — 처방은 우회가 아니라
  경로 신설이다).
- `scripts/container_inventory.sh` — **read-only 인벤토리**(빌드된 이미지 · 서빙 중 컨테이너 ·
  envfile 참조 관계). 아무것도 지우거나 내리지 않는다(정리는 down 진입점, 이미지 회수는
  explorer `cleanup_docker.sh` 소유). **크기로 노드를 비교하지 않는다** — storage driver 가 다르면
  같은 내용이 다른 크기로 보인다. 신원은 digest 가 답한다.
  `docker` 조회가 rc≠0 이면 **부재가 아니라 판정 불가**로 멈춘다.
- `scripts/single_serve_down.sh` — **단일노드 정규 teardown 진입점**(2026-08-22 신설 · W-6).
  `bash .claude/skills/upstream-version-watch/scripts/single_serve_down.sh <config> [--dry-run]`. 5단계(컨테이너 down · 상주 사이드카 회수 ·
  페이지캐시 · 예산선언 회수 · 블랙박스 세션 stop)를 수행하고 **각 단계의 DONE/SKIPPED(사유)/FAIL 을
  반드시 출력한다** — README §B-3 의 `docker compose … down` 직접 호출은 뒤 셋을 조용히 빠뜨린다.
  열린 세션이 둘 이상이면 조용히 고르지 않고 fail-loud 한다.

## Native 오프라인 venv 준비

`single_serve_up.sh CONFIG --prepare-venv DIR --staged-wheelhouse STAGE --uv UV --expected-image-node main|sub`
는 Terraforming의 Native 선택을 확인한 뒤 로컬 stage를 검증한다. `DIR`은 stage 바깥에 있는 호출자
소유의 비어 있는 절대경로다. 기존 공급 담당자가 승인 이미지 ID·태그·원천 노드에 직접 결속된
변경 방지 stage를 제공해야 한다. materialized config의 `IMAGE_TAG`와 추적 승인 파일이 원천을
판정한다. 승인 파일은 이미지와 허용된 예외의 범위를 정한다. 공급 담당자는 실제 휠과 런타임
라이브러리의 출처 및 대상 ABI 적합성을 확인하고, 독립 wheel/source 산출물은 그 입력 묶음에 대한
upstream 소유자의 별도 승인이 필요하다.

공급 담당자가 `native_wheelhouse.sh build-dir --include-pip`에 신뢰하는 설치 트리를 공급하면, 기존
RECORD 검사로 pip를 다른 배포판과 함께 재포장하고 같은 closure와 requirements에 정확한 버전을 기록한다.
준비 시 uv는 CPython(`/usr/bin/python3.12`)으로 빈 venv를 만들고, 선언된 pip 휠과 나머지 휠을 명시적
파일 인자로 한 번에 오프라인 설치한다. 공급 담당자가 stage 및 준비 디렉터리와 별도로 관리하는 uv를
절대경로로 지정한다. 사용자 소유 설치도 이 공급 경로를 쓸 수 있다. 실제 stage 및 uv의 신뢰는
공급 담당자의 입력 전달에 달려 있다.

ABI 검사는 venv와 stage 내부로 해소되는 라이브러리 경로 및 프로젝트가 정한 `CUDA_HOME`,
`TRITON_PTXAS_PATH`만 사용한다. 링키지 검사는 `/usr/bin/ldd`를 직접 호출한다. `PREPARED`는
`DIR/venv`와 설치·ABI 판정서 `DIR/wheelhouse-verify.json`을 가리킨다. 서빙 세션과 벤치 증거는
생성하지 않는다. verifier 실행 파일 및 승인 파일은 대상에 미리 공급한다.
