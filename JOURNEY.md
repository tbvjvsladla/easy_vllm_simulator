# 미검증 작업 기록

"미검증"은 아래 내용을 따로 다시 확인하지 않았다는 뜻이다. `serve/`에 없는 저장소 도구 이름이 나오면 찾지 않아도 된다. 태그에 담지 않았다.

이 설정에는 2026-12-28 21:25(KST)의 서빙 실패 기록도 있다. 담은 파일은 지금 폴더의 것이다.

## 막힌 곳

- 1차 시도: vLLM 0.36.0 소스 빌드(`0.36.1.dev0+g770a0d5ea`)에서 `--mamba-cache-mode` 옵션이 제거되어 기동 14초 만에 실패했다. 옵션을 제거해 해결했다.
- 2~3차 시도: Mamba2/FlashInfer warmup 구간에서 호스트 RAM 이 약 40 GiB 급감해 워치독 ETA kill 이 발생했다(389s, 360s). `kv=8G`, `seqs=16`, `max-num-batched-tokens=2048`, `moe-backend=triton`, FlashInfer/CuteDSL/JIT warmup 비활성화로 넘었다.
- 4차 시도: CUDA graph capture 단계에서 `_vllm_fa2_C.varlen_fwd` `cudaErrorUnsupportedPtxVersion`(cu134 빌드 PTX vs 호스트 CUDA 13.2 드라이버)로 실패했다(279s). `attention-backend: TRITON_ATTN` 으로 바꿔 255초 만에 READY 및 smoke/lite/full bench PASS 했다.
- 벤치마크: 첫 `sweep_bench.sh` 호출 시 `--tool guidellm` 을 명시하지 않아 기본값 `vllm` 으로 동작했고, 이를 중단 후 `--tool guidellm` (GuideLLM 0.7.3)으로 재실행해 `levels=[1,2,4,8,16]`, `repeats=3` (15/15 완주, 실패 0)을 마쳤다.
- full bench 결과: `c=1` decode `29.10 tok/s` (output `29.16 tok/s`, TTFT p50 `335.46 ms`, TPOT p50 `34.37 ms`, 재현 밴드 `0.45%`), `c=16` output `94.23 tok/s`. 루프라인 판정(`judge_bench`, authority=`weak`, e-search=`empty`): `PASS` (`expected_achievable=13.34 tok/s`, `R_fp=38.13 tok/s`).

## 버린 방법

- `mamba-cache-mode: align`: vLLM 0.36.0 소스 빌드에서 옵션이 제거됨.
- `FLASH_ATTN` 및 `flashinfer_cutlass` 조합: Mamba2/FlashInfer warmup 구간 메모리 급락(워치독 kill) 및 cu134 PTX / CUDA 13.2 드라이버 불일치(`cudaErrorUnsupportedPtxVersion`).
- `kv=16G`, `max-num-seqs=32`, `max-num-batched-tokens=8192`: warmup 구간 RAM 급감으로 안정적으로 기동되지 않음.

## 값의 이유

- `dtype: bfloat16`: `config.json` 에 `dtype: "float32"` 와 `torch_dtype: "bfloat16"` 가 혼재해 BF16 으로 명시했다.
- `attention-backend: TRITON_ATTN`, `moe-backend: triton`: 호스트 CUDA 13.2 드라이버 호환성과 warmup RAM 안정성을 확보하기 위해 선택했다.
- `kv-cache-memory-bytes: 8589934592` (8.0 GiB), `max-num-seqs: 16`, `max-num-batched-tokens: 2048`: GB10 121.69 GiB 통합 메모리 환경에서 가중치(58.93 GiB)와 KV(8.0 GiB, 773,558 tokens), 호스트 RAM 여유(실측 점유 77.4 GiB, 64%)를 맞추기 위한 값이다.
- `cudagraph_capture_sizes: [1, 2, 4, 8, 16]`: `max-num-seqs: 16` 에 맞춘 설정이다.

