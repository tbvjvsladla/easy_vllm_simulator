# 미검증 작업 기록

"미검증"은 아래 내용을 따로 다시 확인하지 않았다는 뜻이다. `serve/`에 없는 저장소 도구 이름이 나오면 찾지 않아도 된다. 태그에 담지 않았다.

## 막힌 곳

- vLLM 0.36.0 에는 MiniCPM-o 5.5 가 없다. 지원 PR #76852(모델)·#78475(후속 수정)를 소스빌드에 얹어 넘었다(`40-minicpmo5_5-backport.sh`).
- 오디오 입력이 "Please install vllm[audio]" 로 500 이 났다. 빌드 뒤 단계에서 audio extra 를 기존 패키지 고정 상태로 더했다(`50-audio-extras.sh` · 새 패키지 3개 · 기존 329개 그대로).
- 그다음 "No module named 'torchaudio'". MiniCPM-o 의 입력 파서가 리샘플러 기본값으로 torchaudio 를 쓰는데 NGC torch 이미지에는 없다. 런타임 패치로 soxr 리샘플러로 바꿨다(`mcpo55-fin2_patch.py`). 같은 방식의 선례는 phi4mm(scipy)다.
- 컨테이너 안 PTX JIT 가 호스트 드라이버보다 새 CUDA 를 요구했다. 이미지가 `BASH_ENV` 로 forward-compat libcuda 를 고르는데 compose 가 그 값을 넘기지 않았다. compose 에 넘기도록 고쳤다.
- `vllm serve --config` yaml 의 `<flag>: false` 는 조용히 무시된다(상위 파서에 `--no-<flag>` 가 없다). 그래서 `no-enable-prefix-caching: true` 로 적는다. 앞선 두 셀은 이 때문에 prefix caching 이 켜진 채로 측정됐다.

## 버린 방법

- `moe-backend: flashinfer_cutlass`: 온라인 FP8(정적 per-tensor) 방식을 지원하지 않아 기동이 ValueError 로 멈췄다. marlin 을 썼다.
- DSpark 드래프트 speculative decoding(k=15, k=7+adaptive): 자연문 4개 프롬프트로는 k=7+adaptive+TRITON_ATTN 이 64.0 tok/s 로 non-spec 53.2 보다 빨랐다. 그러나 full 벤치(GuideLLM 합성 텍스트 · 3회)에서는 동시 1~16 모든 단계에서 non-spec 이 앞섰다(동시 1: 51.1 대 48.1). 수락 길이가 입력 글에 따라 2.3~3.5 로 흔들린다. adaptive 는 sm_121 에서 TRITON_ATTN 에서만 동작했고(FA2 는 UNIFORM_BATCH, FLASHINFER 는 SM100 전용 기능), 23만 토큰 prefill 이 209 초로 FLASH_ATTN(92 초)보다 느렸다. 그래서 버렸다. 실제 대화 글에서는 다시 잴 가치가 있다.
- KV fp8(FLASHINFER): 동시 1 에서 52.99 로 차이가 없었다. 긴 맥락에서의 이득은 재지 않았다.
- attention FLASHINFER(bf16 KV): 52.85 로 FLASH_ATTN 과 차이가 없었다.
- prefix caching on: 53.05 로 차이가 없었다. 기본 벤치가 공유 접두어를 거의 만들지 않아서일 수 있다.

## 값의 이유

- `quantization: fp8`: BF16 대비 단일 스트림 31.9(eager)/33.6(cudagraph) → 52.7 tok/s. 가장 큰 레버였다. 정확도 영향은 재지 않았다.
- `moe-backend: marlin`: triton 52.66 과 marlin 53.11 로 거의 같다. 둘 중 빠른 쪽을 골랐다.
- cudagraph(`enforce-eager` 없음): eager 31.9 → 33.6.
- `max-model-len: 262144`: 모델 max_position_embeddings 가 262144 다. 23만 토큰 needle 질의가 정답을 냈다.
- `kv-cache-memory-bytes`·`max-num-seqs: 16`: 최대 길이 시퀀스 1개가 들어가게 KV 를 절대값으로 묶었다. 16 은 벤치 동시성 상한(요구값)이다. 8192 토큰 요청이면 32 개까지 들어간다.
- `limit-mm-per-prompt`·`trust-remote-code`: 멀티모달을 켠 채로 두려고 넣었다. 토크나이저가 체크포인트 코드(`MiniCPMOTokenizerFast`)라 trust-remote-code 가 필요하다.
- `default-chat-template-kwargs: {"enable_thinking":false}`: 벤치와 스모크를 사고 과정 없이 돌리려고 넣었다. 사고 모드가 필요하면 지운다.
