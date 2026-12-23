# 미검증 작업 기록

## 막힌 곳

아래 앞의 두 가지는 같은 날 같은 이미지·두 노드로 먼저 띄운 qwen3-4b에서 겪은 것이고, 이 모델 설정에는 그 결과를 미리 반영했다. 이 모델의 단독 기동은 기록상 한 번에 통과했다(2026-12-10, READY 약 220초).

- `gpu-memory-utilization` 0.9는 기동 시 남은 메모리(121.69 GiB 중 108.01 GiB)를 넘어 엔진이 ValueError를 냈다. 0.85로 낮췄다.
- 기본 attention(FLASH_ATTN)은 "PTX was compiled with an unsupported toolchain"으로 기동에 실패했다. `FLASHINFER`로 바꿨다.
- qwen3-4b와 함께 올릴 때는 몫에서 계산한 gmu 0.21로 통과했다(약 205초). 담은 파일의 값은 단독 기동용 0.85다.

## 버린 방법

- `gpu-memory-utilization: 0.9`(레시피 추정의 첫 값): 위의 메모리 초과 때문에 버렸다.
- 기본 FLASH_ATTN: 위의 PTX 오류 때문에 버렸다.

## 값의 이유

- `gpu-memory-utilization: 0.85`: 단일 노드에서 수렴한 값이며 두 노드에서도 통과했다.
- `attention-backend: FLASHINFER`: 같은 이미지의 단일 노드 수렴값이다. 설정 생성기는 이 값을 내지 않아 손으로 넣었다.
- `kv-cache-memory-bytes: 11205907052`: 실측이 아니라 계산값이다(단일 노드 TP=1 수렴값 22411814103 B를 2로 나눔). 엔진이 보고한 KV는 136,768 토큰(128k의 약 1.04배)이었다.
- `max-model-len: 131072`, bf16: 레시피 추정에서 통과한 값이다. 더 큰 값을 시험한 기록은 보지 못했다.
- 확인 범위: health 200과 chat 응답 1건(finish_reason stop), 동시성 1의 짧은 벤치. 높은 동시성은 확인하지 않았다.

