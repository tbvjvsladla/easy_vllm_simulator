# 미검증 작업 기록

"미검증"은 아래 내용을 따로 다시 확인하지 않았다는 뜻이다. `serve/`에 없는 저장소 도구 이름이 나오면 찾지 않아도 된다. 태그에 담지 않았다.

## 막힌 곳

- **빌드 1차(`BUILD_JOBS=6`) 빌더 종료(ExitCode 137)**: 32분 17초 시점 `#21 Building editable for vllm`에서 16초 만에 WSL 가용 RAM이 `39,960 → 7,087 MiB`로 급감하며 상한 빌더(48 GiB)가 안전 종료했다(호스트·VM 무사고). `BUILD_JOBS=4`로 낮춰 재시도해 1시간 12분 55초 만에 rc 0으로 완료했다(최저 가용 RAM `36,457 MiB`, 최대 `load1=9.22`).
- **오디오 의존성 누락**: 소스빌드 이미지에 `av`, `soundfile`, `soxr`, `librosa`가 빠져 있어 기동 스크립트에서 `--upgrade-strategy only-if-needed`로 누락 패키지만 설치해 해결했다.

## 버린 방법

- 공식 이미지 기동 스크립트처럼 `uv pip install "vllm[audio]==0.35.0"`을 실행하는 방법은 소스빌드 `vllm`과 NGC `torch` ABI를 덮어쓸 위험이 있어 버렸다.
- `BUILD_JOBS=6` 및 렌더 파생값 `BUILD_JOBS=7`은 48 GiB 상한 빌더에서 피크 메모리를 초과해 버렸다.

## 값의 이유

- `dtype: float16`: `openai/whisper-large-v3-turbo` 체크포인트 저장 dtype(FP16, 약 1.51 GiB).
- `max-model-len: 448`: Whisper 디코더 `max_target_positions=448`.
- `gpu-memory-utilization: 0.25`, `max-num-seqs: 4`: RTX 5090(32 GiB)에서 별도 TTS 컨테이너와 동시 기동하며 단건~소수 동시 전사를 처리하기 위한 실측값(단독 13.0 GiB, TTS 동시 21.6 GiB / 32.6 GiB).
- `BUILD_JOBS=4`: WSL2 64 GiB + 48 GiB 상한 빌더에서 무사고 빌드 실측값(`testlog_26122416`).

