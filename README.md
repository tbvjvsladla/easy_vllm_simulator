# whisper-large-v3-turbo · vLLM 0.35.0 · NVIDIA GeForce RTX 5090 · 서빙 성공

- 모델: `/app/models/Model/voice model/whisper-large-v3-turbo`
- vLLM: 0.35.0
- 장비: NVIDIA GeForce RTX 5090 1장 × 노드 1대
- 실행 방식: docker
- 결과: 서빙 성공
- 서빙 포트: `18080`
- 이미지: `easy-vllm:0.35.0-cu134-x86_64-source`
- 바탕 이미지: `nvcr.io/nvidia/pytorch:26.09-py3`

## 읽기

실제 장비에서 띄워 본 기록이다. 정답이 아니므로 자기 장비에 맞게 확인하고 고쳐 쓴다. 파일은 `serve/`에 서빙 때와 같은 배치로 들어 있고, 겪은 일은 `JOURNEY.md`에 있다.

## 고치기

`serve/` 안의 자리표시를 자기 값으로 바꾼다. 경로는 앞의 `/`를 남기고 바꾼다.

| 자리표시 | 뜻 | 넣을 값의 예 | 들어 있는 파일 |
|---|---|---|---|
| `__HINT_NAS_MODEL_DIR__` | 모델 체크포인트를 둔 폴더 | `data/models` | `serve/.env` |
| `__HINT_NODE_IP__` | 노드 사이 통신에 쓰는 IP | `192.0.2.10` | `serve/Dockerfile.source-build` |
| `__HINT_TIKTOKEN_DIR__` | tiktoken 캐시 폴더 | `data/tiktoken_cache` | `serve/.env` |

모델 위치: `/__HINT_NAS_MODEL_DIR__` 폴더가 컨테이너의 `/app/models`로 붙고, `serve/configs/whisper-large-v3-turbo.yaml`의 `model:`은 그 아래 `Model/voice model/whisper-large-v3-turbo`다.

## 빌드

이미지 이름은 `serve/envs/.env.whisper-large-v3-turbo`의 `IMAGE_TAG`다. `docker images`에 같은 이름이 있으면 새 이름으로 바꾼다.

compose에 `runtime: nvidia`가 있어 도커에 `nvidia` 런타임이 등록돼 있어야 한다. `docker info | grep -i runtimes`에 `nvidia`가 없으면 `up`에서 막힌다. CDI(`nvidia.com/gpu=all`)가 설정된 장비라면 `serve/docker-compose.yaml`의 `runtime: nvidia` 줄을 아래로 바꾼다.

```yaml
deploy: {resources: {reservations: {devices: [{driver: cdi, device_ids: ["nvidia.com/gpu=all"], capabilities: [gpu]}]}}}
```

```bash
cd serve
docker compose --env-file .env --env-file envs/.env.whisper-large-v3-turbo --profile serve config
docker compose --env-file .env --env-file envs/.env.whisper-large-v3-turbo --profile serve build
```

## 모델 받기

이미 있으면 건너뛴다. 모델이 없으면 서빙이 바로 멈춘다.

모델 받는 곳: Hugging Face `openai/whisper-large-v3-turbo` (`https://huggingface.co/openai/whisper-large-v3-turbo`, 공개 저장소). 체크포인트 폴더 전체를 `/__HINT_NAS_MODEL_DIR__/Model/voice model/whisper-large-v3-turbo`에 둔다.

## 서빙

```bash
cd serve
docker compose --env-file .env --env-file envs/.env.whisper-large-v3-turbo --profile serve up -d
```

확인:

```bash
curl http://localhost:18080/v1/models
```

뜨면 추론 요청 예(`<id>`는 위 응답의 `id`):

```bash
curl http://localhost:18080/v1/completions -H 'Content-Type: application/json' -d '{"model": "<id>", "prompt": "Hello", "max_tokens": 16}'
```

내리기:

```bash
cd serve
docker compose --env-file .env --env-file envs/.env.whisper-large-v3-turbo --profile serve down
```

## 막히면 묻기

이 폴더와 오류 로그를 에이전트에게 보여 주고 물어본다. 예:

- "이 폴더의 serve/를 내 장비에서 띄우려면 어떤 값을 바꿔야 해?"
- "configs/whisper-large-v3-turbo.yaml 의 메모리 설정이 내 GPU에도 맞아?"
- "이 오류가 JOURNEY.md에 적힌 것과 같은 원인이야?"

## 담은 파일

- `serve/.env`
- `serve/Dockerfile.source-build`
- `serve/build_patches/.gitkeep`
- `serve/build_patches_src/.gitkeep`
- `serve/configs/whisper-large-v3-turbo.sh`
- `serve/configs/whisper-large-v3-turbo.yaml`
- `serve/docker-compose.yaml`
- `serve/envs/.env.whisper-large-v3-turbo`
- `serve/requirements.txt`

### 값만 옮긴 것

`resolved.json` 원본은 담지 않고 아래 값만 옮겼다.

- vllm_version: `0.35.0`
- torch.pin: `2.14.0`
- ngc_base.image: `nvcr.io/nvidia/pytorch:26.09-py3`
- requirements.source: `https://raw.githubusercontent.com/vllm-project/vllm/v0.35.0/requirements/cuda.txt`

## 이미 아는 차이

- ASR 전용 엔드포인트는 `POST /v1/audio/transcriptions`다(위 `/v1/completions` 예시는 일반 LLM 기준).
- WSL2 64 GiB RAM 환경에서 `BUILD_JOBS=6`은 컴파일 피크 시 빌더 OOM(exit 137)이 나므로 `BUILD_JOBS=4` + 상한 빌더(48 GiB, swap 0)로 빌드했다.
- 소스빌드 이미지에는 `av`, `soundfile`, `soxr`, `librosa`가 없어 컨테이너 기동 시 `serve/configs/whisper-large-v3-turbo.sh`가 `vllm`/`torch`를 건드리지 않고 누락 패키지만 보충한다(오프라인 환경이면 사전 설치 필요).
- RTX 5090(32 GiB)에서 TTS 컨테이너와 동시 기동하기 위해 `gpu-memory-utilization: 0.25`로 제한했다. 단독 서빙이나 다른 GPU에서는 조정한다.
