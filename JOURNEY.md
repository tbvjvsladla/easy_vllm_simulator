# 미검증 작업 기록

"미검증"은 아래 내용을 따로 다시 확인하지 않았다는 뜻이다. `serve/`에 없는 저장소 도구 이름이 나오면 찾지 않아도 된다. 태그에 담지 않았다.

## 막힌 곳

- 1차 기동에서 `s3-i-qwen36-35b-a3b-v036.sh` 누락 후 생성 → 2차 기동 READY(`~1710s`)·스모크 PASS(`attestation v2` 4/4 `equal`).
- `EXAONE-4.5-33B`와 2×Ray TP=2 동시 Full sweep(`levels=[1,2,4] × repeats=3`, 35m04s, 절삭 0건, GPU 62°C) 완주.

## 버린 방법

- 없음(스톡 vLLM 0.36.0 소스빌드에서 런타임 패치 없이 통과).

## 값의 이유

- `kv-cache-memory-bytes: 6442450944`(노드당 6 GiB), `SERVE_TIME_GMU=0.37`: 동시 2클러스터 공존 예산(노드당 합산 89.3 GiB ≤ 108 GiB) 파생값.

