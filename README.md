# qwen3-8b · vLLM 0.35.0 · NVIDIA GeForce RTX 4090 · 서빙 성공

- 모델: `/app/models/Qwen/Qwen3-8B`
- vLLM: 0.35.0
- 장비: NVIDIA GeForce RTX 4090 1장 × 노드 1대
- 실행 방식: docker
- 결과: 서빙 성공
- 서빙 포트: `8902`
- 이미지: `easy-vllm:0.35.0-cu134-x86_64-wheel`
- 바탕 이미지: `nvcr.io/nvidia/pytorch:26.09-py3`

## 읽기

실제 장비에서 띄워 본 기록이다. 정답이 아니므로 자기 장비에 맞게 확인하고 고쳐 쓴다. 파일은 `serve/`에 서빙 때와 같은 배치로 들어 있고, 겪은 일은 `JOURNEY.md`에 있다.

## 고치기

`serve/` 안의 자리표시를 자기 값으로 바꾼다. 경로는 앞의 `/`를 남기고 바꾼다.

| 자리표시 | 뜻 | 넣을 값의 예 | 들어 있는 파일 |
|---|---|---|---|
| `__HINT_NAS_MODEL_DIR__` | 모델 체크포인트를 둔 폴더 | `data/models` | `serve/.env` |
| `__HINT_TIKTOKEN_DIR__` | tiktoken 캐시 폴더 | `data/tiktoken_cache` | `serve/.env` |

모델 위치: `/__HINT_NAS_MODEL_DIR__` 폴더가 컨테이너의 `/app/models`로 붙고, `serve/configs/qwen3-8b.yaml`의 `model:`은 그 아래 `Qwen/Qwen3-8B`다.

## 빌드

이미지 이름은 `serve/envs/.env.qwen3-8b`의 `IMAGE_TAG`다. `docker images`에 같은 이름이 있으면 새 이름으로 바꾼다.

compose에 `runtime: nvidia`가 있어 도커에 `nvidia` 런타임이 등록돼 있어야 한다. `docker info | grep -i runtimes`에 `nvidia`가 없으면 `up`에서 막힌다. CDI(`nvidia.com/gpu=all`)가 설정된 장비라면 `serve/docker-compose.yaml`의 `runtime: nvidia` 줄을 아래로 바꾼다.

```yaml
deploy: {resources: {reservations: {devices: [{driver: cdi, device_ids: ["nvidia.com/gpu=all"], capabilities: [gpu]}]}}}
```

```bash
cd serve
docker compose --env-file .env --env-file envs/.env.qwen3-8b --profile serve config
docker compose --env-file .env --env-file envs/.env.qwen3-8b --profile serve build
```

## 모델 받기

이미 있으면 건너뛴다. 모델이 없으면 서빙이 바로 멈춘다.

모델 받는 곳: Hugging Face의 `Qwen/Qwen3-8B`, 리비전 `b968826d9c46dd6066d109eabc6255188de91218`(Apache-2.0). 받은 뒤 safetensors 5개와 tokenizer의 SHA256을 Hugging Face API의 LFS 해시와 대조했다. 실제로 쓴 다운로드 명령은 기록에서 확인하지 못했다.

## 서빙

```bash
cd serve
docker compose --env-file .env --env-file envs/.env.qwen3-8b --profile serve up -d
```

확인:

```bash
curl http://localhost:8902/v1/models
```

뜨면 추론 요청 예(`<id>`는 위 응답의 `id`):

```bash
curl http://localhost:8902/v1/completions -H 'Content-Type: application/json' -d '{"model": "<id>", "prompt": "Hello", "max_tokens": 16}'
```

내리기:

```bash
cd serve
docker compose --env-file .env --env-file envs/.env.qwen3-8b --profile serve down
```

## 막히면 묻기

이 폴더와 오류 로그를 에이전트에게 보여 주고 물어본다. 예:

- "이 폴더의 serve/를 내 장비에서 띄우려면 어떤 값을 바꿔야 해?"
- "configs/qwen3-8b.yaml 의 메모리 설정이 내 GPU에도 맞아?"
- "이 오류가 JOURNEY.md에 적힌 것과 같은 원인이야?"

## 담은 파일

- `serve/.env`
- `serve/Dockerfile`
- `serve/configs/arm_patch.sh`
- `serve/configs/qwen3-8b.sh`
- `serve/configs/qwen3-8b.yaml`
- `serve/docker-compose.yaml`
- `serve/envs/.env.qwen3-8b`
- `serve/requirements.txt`

### 값만 옮긴 것

`resolved.json` 원본은 담지 않고 아래 값만 옮겼다.

- vllm_version: `0.35.0`
- torch.pin: `2.14.0`
- wheel.wheel_url: `https://github.com/vllm-project/vllm/releases/download/v0.35.0/vllm-0.35.0-cp38-abi3-manylinux_2_28_x86_64.whl`
- requirements.source: `https://github.com/vllm-project/vllm/releases/download/v0.35.0/vllm-0.35.0-cp38-abi3-manylinux_2_28_x86_64.whl`

## 이미 아는 차이

- 이 기록은 RTX 4090 24564 MiB 1장, 시스템 RAM 31218 MiB, x86_64 기준이다. VRAM이 다르면 `kv-cache-memory-bytes`와 `max-model-len`을 다시 맞춘다.
- 모델 폴더, tiktoken 캐시 폴더, 서빙 포트(8902)는 자기 값으로 바꾼다.
- 16384 토큰 설정으로 띄웠지만 성능은 입력 1024, 출력 256 토큰의 합성 부하로만 쟀다.
- 이미지의 `pip check`는 불일치가 있었다. 기능 확인은 통과했다.
