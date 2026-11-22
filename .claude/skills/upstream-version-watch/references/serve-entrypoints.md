# 단일노드 서빙 진입점 상세 (조건부 reference · SKILL.md 보조 파일에서 옮김)

- `scripts/single_serve_up.sh` — **단일노드 정규 기동 진입점**(2026-09-04 신설 · `plan_26090419` P1).
  `bash single_serve_up.sh <config> [--dry-run] [--ready-max 600] …`. 7단계(통로·전제 · 모델+로드-전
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
  `bash single_serve_down.sh <config> [--dry-run]`. 5단계(컨테이너 down · 상주 사이드카 회수 ·
  페이지캐시 · 예산선언 회수 · 블랙박스 세션 stop)를 수행하고 **각 단계의 DONE/SKIPPED(사유)/FAIL 을
  반드시 출력한다** — README §B-3 의 `docker compose … down` 직접 호출은 뒤 셋을 조용히 빠뜨린다.
  열린 세션이 둘 이상이면 조용히 고르지 않고 fail-loud 한다.
