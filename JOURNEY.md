# 미검증 작업 기록

"미검증"은 아래 내용을 따로 다시 확인하지 않았다는 뜻이다. `serve/`에 없는 저장소 도구 이름이 나오면 찾지 않아도 된다. 태그에 담지 않았다.

## 막힌 곳

- 스톡 vLLM 0.36.0 소스빌드(NGC 26.09-py3)에서 런타임 패치 없이 1차 기동 READY(`~745s`)·스모크 PASS(`attestation v2` 4/4 `equal`).
- Full sweep(`levels=[1,2,4] × repeats=3`, 33m35s, `lite_verdict=PASS`, 절삭 0건, GPU `main 65°C` / `sub 61°C`) 완주.

## 버린 방법

- 없음(UE8M0 DeepGEMM 자동 활성화 포함 1차 설정으로 통과).

## 값의 이유

- `kv-cache-memory-bytes: 8589934592`(노드당 8 GiB), `gpu-memory-utilization: 0.78`, `enforce-eager: true`: 노드당 77.7 GiB 가중치 적재 후 10 GiB 호스트 안전 바닥 준수.

