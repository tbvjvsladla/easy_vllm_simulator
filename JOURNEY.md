# 미검증 작업 기록

"미검증"은 아래 내용을 따로 다시 확인하지 않았다는 뜻이다. `serve/`에 없는 저장소 도구 이름이 나오면 찾지 않아도 된다. 태그에 담지 않았다.

이 설정에는 2026-12-28 22:23(KST)의 서빙 실패 기록도 있다. 담은 파일은 지금 폴더의 것이다.

## 막힌 곳

- 1차 시도 (`moe_backend=auto`, `attention=auto`): `MarlinExperts` 자동 선택 후 `prepare_moe_mxfp4_layer_for_marlin` 에서 `CUDA error: the provided PTX was compiled with an unsupported toolchain` (이미지 CUDA 13.4 toolkit PTX vs 호스트 드라이버 CUDA 13.2).
- 2차 시도 (`moe_backend=triton`, `attention-backend=TRITON_ATTN`): `OAITritonMxfp4ExpertsMonolithic` 선택에는 성공했으나 `mxfp4_utils.py:106` 에서 `TypeError: cannot unpack non-iterable BlackwellMXValueLayout object` (vLLM 은 `(layout, opts)` 2-튜플 기대, 이미지 내 `triton_kernels 3.8` 은 단일 `Layout` 반환).
- 3차 시도 (`+ _patch.py` 튜플 래퍼): 가중치 64.88 GiB 로드 및 `torch.compile` 6.54s 성공 후 `triton_kernels/matmul.py:642` 에서 `OutOfResources: shared memory, Required: 115804, Hardware limit: 101376` (`gpt_oss_triton_kernels_moe.py:773` 의 `triton_kernels_version == "3.8"` 분기가 `_constrain_sm12x_block_m` 호출을 누락).
- 4차 시도 (`+ _patch.py` SM12x `block_m <= 32` 캡): 220s 만에 READY (`KV cache 16.0 GiB`, `412,061 tokens`). 첫 스모크 요청에서 `/encodings` 가 비어 `invalid tiktoken vocab file` 이 발생해 `TIKTOKEN_ENCODINGS_BASE` / `TIKTOKEN_RS_CACHE_DIR` 를 `OpenAI/harmony_tokenizer` 로 지정하고 재기동(230s)해 스모크 PASS (`finish_reason=stop`, `content="OK"`).
- 벤치마크: lite PASS (warm decode `41.03 tok/s`, cold TTFT `1085 ms`, VRAM ~`80.9 GiB`, RAM `91.6 GiB`/`75%`). full bench (GuideLLM 0.7.3, `openai` backend `/v1/completions`, `levels=[1,2,4,8,16]`, `repeats=3`, 15/15 완주, 에러 0, GPU 종료 `57°C`): `c=1` `33.39 tok/s`, `c=2` `28.11`, `c=4` `20.16`, `c=8` `14.85`, `c=16` `10.08 tok/s`. `judge_bench` (`authority=weak`, e-search=`no`): `PASS` (`floor=13.18`).

## 버린 방법

- `moe_backend=auto` (`MarlinExperts`): CUDA 13.4 toolkit PTX vs 호스트 CUDA 13.2 드라이버 불일치로 실행 불가.
- `triton_kernels 3.8` 무패치 실행: `BlackwellMXValueLayout` 언패킹 `TypeError` 및 SM12x shared memory 초과(`115804 > 101376`).
- Full bench `openai-chat` backend: harmony 모델 규약으로 도구가 정상 거부해 `openai` (`/v1/completions`)로 전환.

## 값의 이유

- `attention-backend: TRITON_ATTN`, `moe-backend: triton`: CUDA 13.2 드라이버에서 Marlin PTX 오류를 피하고 `OAITritonMxfp4ExpertsMonolithic` 경로를 쓰기 위함.
- `s1-d-gpt-oss-120b-v036_patch.py`: `triton_kernels 3.8` 단일 `Layout` 반환 호환과 SM12x `block_m <= 32` 캡을 런타임에 적용(정본 이미지 미수정).
- `kv-cache-memory-bytes: 17179869184` (16.0 GiB), `max-model-len: 32768`, `max-num-seqs: 16`, `max-num-batched-tokens: 2048`: GB10 121.69 GiB 통합 메모리에서 가중치(~64.9 GiB) + KV 16.0 GiB + 호스트 여유 RAM(`31,262 MiB`)을 맞추기 위한 값이다.
- `cudagraph_mode: PIECEWISE`, `cudagraph_capture_sizes: [1, 2, 4, 8, 16]`: `max-num-seqs: 16` 에 맞춘 설정이다.

