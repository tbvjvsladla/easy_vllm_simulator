# 미검증 작업 기록

"미검증"은 아래 내용을 따로 다시 확인하지 않았다는 뜻이다. `serve/`에 없는 저장소 도구 이름이 나오면 찾지 않아도 된다. 태그에 담지 않았다.

## 막힌 곳

- **vLLM-Omni 최신 릴리즈 태그 확인**: 2026-12-24 기준 `vllm-project/vllm-omni`는 정식 `v0.35.0` 태그가 미발행이고 `v0.35.0rc1`이 최신이라 `vllm/vllm-omni:v0.35.0rc1` 이미지를 사용했다.
- **임시 설정 경로 영속화**: 이전 실험에서 `/tmp`에 두었던 `deploy.yaml`을 `output/single/configs/qwen3-tts-deploy.yaml`로 옮겨 영속화했다.
- **기존 컨테이너 워치독 종료 이력(12/23)**: 메모리 급감 이벤트 시 미선언 컨테이너로 강제 종료(Exit 137)된 이력이 있어, 기동 전 `preload_ram_gate.sh` 통과와 컨테이너 `--memory 16g`·`--oom-score-adj 800` 제한을 유지했다.

## 버린 방법

- 커스텀 `easy-vllm` 소스빌드 이미지로 TTS를 띄우는 방식은 `vllm-omni` 2-stage(talker → code2wav) 런타임이 별도로 필요해 쓰지 않고 공식 `vllm/vllm-omni:v0.35.0rc1`을 채택했다.
- 대용량 이미지 `docker pull`을 소스빌드와 동시에 돌리는 것은 WSL 메모리·호스트 안정성 리스크 때문에 버리고 빌드 완료 후 단독 순차 실행했다.

## 값의 이유

- Stage 0 `gpu_memory_utilization: 0.22` + Stage 1 `0.10` (`max_num_seqs: 1`): RTX 5090(32 GiB)에서 Whisper ASR(`GMU=0.25`)과 동시 기동 시 총 VRAM `21.6 / 32.6 GiB` (WDDM 상한 `31.6 GiB` 이내, 여유 `11.0 GiB`)를 유지하기 위한 실측값(`testlog_26122416`).
- `max_model_len: 4096` (Stage 0) / `65536` (Stage 1), `max_num_batched_tokens: 512` (Stage 0) / `65536` (Stage 1): `vllm-omni` Qwen3-TTS MRV2 async-chunk 공식 프로파일 기반.
- 포트 `18081`: ASR(`18080`)과 분리해 독립 컨테이너로 동시 서빙하기 위해 지정.

