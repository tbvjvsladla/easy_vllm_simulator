# nemotron-labs-cascade-3-30b-a3b · vLLM 0.36.0 · NVIDIA GB10 · 서빙 성공

- 모델: `/app/models/hugging_face_ver_model/Nvidia/Nemotron/Nemotron-Labs-Cascade-3-30B-A3B`
- vLLM: 0.36.0
- 장비: NVIDIA GB10 1장 × 노드 1대
- 실행 방식: docker
- 결과: 서빙 성공
- 서빙 포트: `8920`
- 이미지: `easy-vllm:0.36.0-cu134-aarch64-source`
- 바탕 이미지: `nvcr.io/nvidia/pytorch:26.09-py3`

## 읽기

실제 장비에서 띄워 본 기록이다. 정답이 아니므로 자기 장비에 맞게 확인하고 고쳐 쓴다. 파일은 `serve/`에 서빙 때와 같은 배치로 들어 있고, 겪은 일은 `JOURNEY.md`에 있다.

## 고치기

`serve/` 안의 자리표시를 자기 값으로 바꾼다. 경로는 앞의 `/`를 남기고 바꾼다.

| 자리표시 | 뜻 | 넣을 값의 예 | 들어 있는 파일 |
|---|---|---|---|
| `__HINT_NAS_MODEL_DIR__` | 모델 체크포인트를 둔 폴더 | `data/models` | `serve/.env` |
| `__HINT_NODE_IP_2__` | 노드 사이 통신에 쓰는 IP | `192.0.2.10` | `serve/Dockerfile.source-build` |
| `__HINT_TIKTOKEN_DIR__` | tiktoken 캐시 폴더 | `data/tiktoken_cache` | `serve/.env` |

모델 위치: `/__HINT_NAS_MODEL_DIR__` 폴더가 컨테이너의 `/app/models`로 붙고, `serve/configs/s1-c-cascade-3-30b-v036.yaml`의 `model:`은 그 아래 `hugging_face_ver_model/Nvidia/Nemotron/Nemotron-Labs-Cascade-3-30B-A3B`다.

## 빌드

이미지 이름은 `serve/envs/.env.s1-c-cascade-3-30b-v036`의 `IMAGE_TAG`다. `docker images`에 같은 이름이 있으면 새 이름으로 바꾼다.

compose에 `runtime: nvidia`가 있어 도커에 `nvidia` 런타임이 등록돼 있어야 한다. `docker info | grep -i runtimes`에 `nvidia`가 없으면 `up`에서 막힌다. CDI(`nvidia.com/gpu=all`)가 설정된 장비라면 `serve/docker-compose.yaml`의 `runtime: nvidia` 줄을 아래로 바꾼다.

```yaml
deploy: {resources: {reservations: {devices: [{driver: cdi, device_ids: ["nvidia.com/gpu=all"], capabilities: [gpu]}]}}}
```

```bash
cd serve
docker compose --env-file .env --env-file envs/.env.s1-c-cascade-3-30b-v036 --profile serve config
docker compose --env-file .env --env-file envs/.env.s1-c-cascade-3-30b-v036 --profile serve build
```

## 모델 받기

이미 있으면 건너뛴다. 모델이 없으면 서빙이 바로 멈춘다.

모델 받는 곳: 기록에서 다운로드 출처/명령은 확인되지 않았다(모름). 서빙 시에는 미리 준비된 로컬 read-only 모델 마운트(`hugging_face_ver_model/Nvidia/Nemotron/Nemotron-Labs-Cascade-3-30B-A3B`, BF16, 약 58.82 GiB)를 사용했다.

## 서빙

```bash
cd serve
docker compose --env-file .env --env-file envs/.env.s1-c-cascade-3-30b-v036 --profile serve up -d
```

확인:

```bash
curl http://localhost:8920/v1/models
```

뜨면 추론 요청 예(`<id>`는 위 응답의 `id`):

```bash
curl http://localhost:8920/v1/completions -H 'Content-Type: application/json' -d '{"model": "<id>", "prompt": "Hello", "max_tokens": 16}'
```

내리기:

```bash
cd serve
docker compose --env-file .env --env-file envs/.env.s1-c-cascade-3-30b-v036 --profile serve down
```

## 막히면 묻기

이 폴더와 오류 로그를 에이전트에게 보여 주고 물어본다. 예:

- "이 폴더의 serve/를 내 장비에서 띄우려면 어떤 값을 바꿔야 해?"
- "configs/s1-c-cascade-3-30b-v036.yaml 의 메모리 설정이 내 GPU에도 맞아?"
- "이 오류가 JOURNEY.md에 적힌 것과 같은 원인이야?"

## 담은 파일

- `serve/.env`
- `serve/Dockerfile.source-build`
- `serve/build_patches/.gitkeep`
- `serve/build_patches_src/.gitkeep`
- `serve/configs/arm_patch.sh`
- `serve/configs/s1-c-cascade-3-30b-v036.sh`
- `serve/configs/s1-c-cascade-3-30b-v036.yaml`
- `serve/docker-compose.yaml`
- `serve/envs/.env.s1-c-cascade-3-30b-v036`
- `serve/requirements.txt`

### 값만 옮긴 것

`resolved.json` 원본은 담지 않고 아래 값만 옮겼다.

- vllm_version: `0.36.0`
- ngc_base.image: `nvcr.io/nvidia/pytorch:26.09-py3`
- wheel.wheel_url: `https://github.com/vllm-project/vllm/releases/download/v0.36.0/vllm-0.36.0-cp311-abi3-manylinux_2_28_aarch64.whl`
- requirements.source: `https://raw.githubusercontent.com/vllm-project/vllm/v0.36.0/requirements/cuda.txt`

## 이미 아는 차이

- 통합 메모리(`NVIDIA GB10`, 121.69 GiB) 및 CUDA 13.2 드라이버 / CUDA 13.4 소스 빌드 이미지(`vllm 0.36.1.dev0+g770a0d5ea.d20261228`) 조합에서 확인된 설정이다. 다른 드라이버·이미지에서는 `FLASH_ATTN`/`flashinfer_cutlass` 가 동작하거나 `mamba-cache-mode` 동작이 다를 수 있다.
- `kv-cache-memory-bytes: 8589934592` (8.0 GiB), `max-num-seqs: 16`, `max-num-batched-tokens: 2048` 은 GB10 통합 메모리 및 워치독 한도에 맞춘 값이다.
- `config.json` 에 `dtype: "float32"` 와 `torch_dtype: "bfloat16"` 가 혼재하므로 YAML 에 `dtype: bfloat16` 을 명시했다.
