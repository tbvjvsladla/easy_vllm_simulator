# 미검증 작업 기록

"미검증"은 아래 내용을 따로 다시 확인하지 않았다는 뜻이다. `serve/`에 없는 저장소 도구 이름이 나오면 찾지 않아도 된다. 태그에 담지 않았다.

이 설정에는 2026-12-28 21:00(KST)의 서빙 실패 기록도 있다. 담은 파일은 지금 폴더의 것이다.

## 막힌 곳

- 1차 기동 시 `fused_moe_120` JIT 무제한 병렬로 OOM → `MAX_JOBS=4`, `--ready-max 1500` 적용으로 해소.
- 2차 스모크 시 `/v1/chat/completions` 400 오류(`qwen4 tokenizer mode requires native chat encoding`) → `trust-remote-code: true` 추가로 해소.
- `lite_bench` PASS(`8.67 t/s`), Full sweep(`levels=[1,2,4,8] × repeats=3`, 51m43s, `conc=8` `65.33 tok/s`, GPU 49°C) 완주.

## 버린 방법

- Engram 오프로드 없는 전량 상주(105.8 GiB)는 단일 GB10 메모리 바닥(6 GiB) 위반 우려로 폐기.

## 값의 이유

- `kv-cache-memory-bytes: 17179869184`(16 GiB): 상주 가중치 65.43 GiB + 16 GiB KV + 호스트 여유 확보.
- `language-model-only: true`: VLM 비전 인코더의 `_vllm_fa2_C` PTX 불일치 회피.

