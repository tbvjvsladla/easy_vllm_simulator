# 미검증 작업 기록

"미검증"은 아래 내용을 따로 다시 확인하지 않았다는 뜻이다. `serve/`에 없는 저장소 도구 이름이 나오면 찾지 않아도 된다. 태그에 담지 않았다.

## 막힌 곳

- `config.json` 부재(`params.json` 전용)로 파서 1차 차단 → `model_config.rs`에 Mistral `params.json` 정규화 반영 후 서빙 진입.
- 스톡 vLLM 0.36.0 기동 시 `ModelConfig` 검증 단계에서 `Assertion failed, Mistral DSA requires MLA + MoE`로 실패.

## 버린 방법

- 스톡 vLLM 0.36.0 단독 기동 시도 폐기(모델 README에서 Mistral 전용 포크 요구 확인).

## 값의 이유

- NVIDIA GB10 단일노드(통합 메모리 121.7 GiB) 기준 58.94 GiB MXFP4+FP8+BF16 혼합 체크포인트 검증용 설정.

