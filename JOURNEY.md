# 미검증 작업 기록

"미검증"은 아래 내용을 따로 다시 확인하지 않았다는 뜻이다. `serve/`에 없는 저장소 도구 이름이 나오면 찾지 않아도 된다. 태그에 담지 않았다.

## 막힌 곳

- 1차 적층 진입 시 캠페인 오버헤드(17,971 MiB) 과대계상으로 예산 게이트 차단 → 오버헤드 9,000 MiB, KV 3 GiB, `enforce-eager: true`로 조율.
- `multinode_serve_smoke.sh` 적층 재시도 라벨 판정 교정 후 READY(`~475s`)·스모크 PASS, 동시 Full sweep(`levels=[1,2,4] × repeats=3`, 1h32m53s, 절삭 0건, GPU 62°C/58°C) 완주.

## 버린 방법

- KV 6 GiB + `max-model-len: 16384` 공존안(적층 예산 바닥 위반으로 3 GiB / 8192로 하향).

## 값의 이유

- `kv-cache-memory-bytes: 3221225472`(노드당 3 GiB), `SERVE_TIME_GMU=0.33`, `enforce-eager: true`: `Qwen3.6-35B-A3B` 상주 후 잔여 61 GiB 내에서 안전 바닥(10 GiB) 유지.

