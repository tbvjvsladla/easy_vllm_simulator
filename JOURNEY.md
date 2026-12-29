# 미검증 작업 기록

"미검증"은 아래 내용을 따로 다시 확인하지 않았다는 뜻이다. `serve/`에 없는 저장소 도구 이름이 나오면 찾지 않아도 된다. 태그에 담지 않았다.

이 설정에는 2026-12-28 22:39(KST)의 서빙 실패 기록도 있다. 담은 파일은 지금 폴더의 것이다.

## 막힌 곳

- 기본 어텐션·비전 경로에서 `cudaErrorUnsupportedPtxVersion` 발생 → `attention-backend: FLASHINFER`, `language-model-only: true`로 해소.
- 2노드 총 4컨테이너 동시 공존 및 동시 Full sweep(`levels=[1,2,4,8] × repeats=3`, 48m09s, GPU 61°C, `lite 16.41 t/s`) 완주.

## 버린 방법

- 기본 `FLASH_ATTN` 및 VLM 비전 인코더 활성화 조합(PTX 불일치로 폐기).

## 값의 이유

- `gpu-memory-utilization: 0.31`: 단일 GB10(121.7 GiB)에서 2개 컨테이너 동시 공존 예산 분할.

