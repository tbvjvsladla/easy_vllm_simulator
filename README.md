# gpt-oss-20b · vLLM 0.35.0 · NVIDIA GB10 · 서빙 실패

서빙 실패. 이유: MXFP4 커널용으로 가중치를 바꾸다 `CUDA error: the provided PTX was compiled with an unsupported toolchain`으로 엔진이 멈췄다. CUDA 앞방향 호환(Forward Compatibility)이 꺼진 채 떴다. 같은 설정이 같은 날 앞서는 성공했다.

- 모델: `/app/models/hugging_face_ver_model/OpenAI/gpt-oss-20b`
- vLLM: 0.35.0
- 장비: NVIDIA GB10 1장 × 노드 1대
- 실행 방식: docker
- 결과: 서빙 실패
- 서빙 포트: `8903`
- 이미지: `easy-vllm:0.35.0-cu134-aarch64-wheel`
- 바탕 이미지: `nvcr.io/nvidia/pytorch:26.09-py3`

## 읽기

실제 장비에서 띄워 본 기록이다. 정답이 아니므로 자기 장비에 맞게 확인하고 고쳐 쓴다. 파일은 `serve/`에 서빙 때와 같은 배치로 들어 있고, 겪은 일은 `JOURNEY.md`에 있다.

## 고치기

`serve/` 안의 자리표시를 자기 값으로 바꾼다. 경로는 앞의 `/`를 남기고 바꾼다.

| 자리표시 | 뜻 | 넣을 값의 예 | 들어 있는 파일 |
|---|---|---|---|
| `__HINT_NAS_MODEL_DIR__` | 모델 체크포인트를 둔 폴더 | `data/models` | `serve/.env` |
| `__HINT_TIKTOKEN_DIR__` | tiktoken 캐시 폴더 | `data/tiktoken_cache` | `serve/.env` |

모델 위치: `/__HINT_NAS_MODEL_DIR__` 폴더가 컨테이너의 `/app/models`로 붙고, `serve/configs/gpt-oss-20b-v035.yaml`의 `model:`은 그 아래 `hugging_face_ver_model/OpenAI/gpt-oss-20b`다.

## 빌드

이미지 이름은 `serve/envs/.env.gpt-oss-20b-v035`의 `IMAGE_TAG`다. `docker images`에 같은 이름이 있으면 새 이름으로 바꾼다.

compose에 `runtime: nvidia`가 있어 도커에 `nvidia` 런타임이 등록돼 있어야 한다. `docker info | grep -i runtimes`에 `nvidia`가 없으면 `up`에서 막힌다. CDI(`nvidia.com/gpu=all`)가 설정된 장비라면 `serve/docker-compose.yaml`의 `runtime: nvidia` 줄을 아래로 바꾼다.

```yaml
deploy: {resources: {reservations: {devices: [{driver: cdi, device_ids: ["nvidia.com/gpu=all"], capabilities: [gpu]}]}}}
```

```bash
cd serve
docker compose --env-file .env --env-file envs/.env.gpt-oss-20b-v035 --profile serve config
docker compose --env-file .env --env-file envs/.env.gpt-oss-20b-v035 --profile serve build
```

## 모델 받기

이미 있으면 건너뛴다. 모델이 없으면 서빙이 바로 멈춘다.

모델 받는 곳: Hugging Face `openai/gpt-oss-20b`(공개, Apache-2.0). 받은 폴더의 git 원격이 이 주소다. 실제로 쓴 명령은 기록에서 확인하지 못했다.

## 서빙

```bash
cd serve
docker compose --env-file .env --env-file envs/.env.gpt-oss-20b-v035 --profile serve up -d
```

확인:

```bash
curl http://localhost:8903/v1/models
```

뜨면 추론 요청 예(`<id>`는 위 응답의 `id`):

```bash
curl http://localhost:8903/v1/completions -H 'Content-Type: application/json' -d '{"model": "<id>", "prompt": "Hello", "max_tokens": 16}'
```

내리기:

```bash
cd serve
docker compose --env-file .env --env-file envs/.env.gpt-oss-20b-v035 --profile serve down
```

## 막히면 묻기

이 폴더와 오류 로그를 에이전트에게 보여 주고 물어본다. 예:

- "이 폴더의 serve/를 내 장비에서 띄우려면 어떤 값을 바꿔야 해?"
- "configs/gpt-oss-20b-v035.yaml 의 메모리 설정이 내 GPU에도 맞아?"
- "이 오류가 JOURNEY.md에 적힌 것과 같은 원인이야?"

## 담은 파일

- `serve/.env`
- `serve/Dockerfile`
- `serve/configs/gpt-oss-20b-v035.sh`
- `serve/configs/gpt-oss-20b-v035.yaml`
- `serve/docker-compose.yaml`
- `serve/envs/.env.gpt-oss-20b-v035`
- `serve/requirements.txt`

### 값만 옮긴 것

`resolved.json` 원본은 담지 않고 아래 값만 옮겼다.

- vllm_version: `0.35.0`
- default_track: `wheel`
- torch.pin: `2.14.0`
- ngc_base.image: `nvcr.io/nvidia/pytorch:26.09-py3`
- wheel.wheel_url: `https://github.com/vllm-project/vllm/releases/download/v0.35.0/vllm-0.35.0-cp38-abi3-manylinux_2_28_aarch64.whl`
- requirements.source: `https://github.com/vllm-project/vllm/releases/download/v0.35.0/vllm-0.35.0-cp38-abi3-manylinux_2_28_aarch64.whl`

## 이미 아는 차이

- 드라이버가 컨테이너의 CUDA 13.4보다 낮으면 앞방향 호환이 켜지는지 시작 로그에서 먼저 확인한다. 실패 때 드라이버는 580.178.04(CUDA 13.0까지 지원)였다.
- `gpu-memory-utilization`은 yaml에 0.9로 적혀 있지만 실패한 실행은 0.19로 덮어 띄웠다. 혼자 띄울지 다른 모델과 나눠 쓸지에 맞게 정한다.
- 서빙 포트 `8903`과 모델 폴더 위치는 자기 환경에 맞게 바꾼다.
