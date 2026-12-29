# 미검증 작업 기록

"미검증"은 아래 내용을 따로 다시 확인하지 않았다는 뜻이다. `serve/`에 없는 저장소 도구 이름이 나오면 찾지 않아도 된다. 태그에 담지 않았다.

## 막힌 곳

- 1차(BF16, KV 2 GiB, `enforce-eager: true`): 로드 2m04s 시점 master `mem-watchdog` 트립(`MemAvailable=9,614 MiB < 10,240 MiB → docker kill`).
- 2차 전략 재조정(온라인 `quantization: fp8`, KV 4 GiB, `enforce-eager: true`): 8m14s 시점 128-expert BF16→FP8 변환 버퍼 + 페이지캐시 피크로 양 노드 `mem-watchdog` 트립(`main 8,898 MiB`, `sub 9,480 MiB < 10,240 MiB`) → `vram_infeasible` 확정.

## 버린 방법

- BF16 원본 단독 적재(노드당 95.6 GiB) 및 vLLM 온라인 `quantization: fp8`(로드 피크 메모리 초과로 양안 모두 폐기).

## 값의 이유

- `enforce-eager: true`, `kv-cache-memory-bytes: 4294967296`, `quantization: fp8`: 2×GB10 한계 내에서 최소 메모리 피크를 시험하기 위한 재조정 설정.

