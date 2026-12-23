# qwen3-4b · vLLM 0.35.0 · NVIDIA GB10 · 서빙 성공

- 모델: `/app/models/hugging_face_ver_model/Qwen/Qwen3/Qwen3-4B`
- vLLM: 0.35.0
- 장비: NVIDIA GB10 1장 × 노드 1대
- 실행 방식: docker
- 결과: 서빙 성공
- 서빙 포트: `8902`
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

모델 위치: `/__HINT_NAS_MODEL_DIR__` 폴더가 컨테이너의 `/app/models`로 붙고, `serve/configs/qwen3-4b-e2e-v035.yaml`의 `model:`은 그 아래 `hugging_face_ver_model/Qwen/Qwen3/Qwen3-4B`다.

## 빌드

```bash
cd serve
docker compose --env-file .env --env-file envs/.env.qwen3-4b-e2e-v035 --profile serve config
docker compose --env-file .env --env-file envs/.env.qwen3-4b-e2e-v035 --profile serve build
```

## 서빙

```bash
cd serve
docker compose --env-file .env --env-file envs/.env.qwen3-4b-e2e-v035 --profile serve up -d
```

확인:

```bash
curl http://localhost:8902/v1/models
```

## 막히면 묻기

이 폴더와 오류 로그를 에이전트에게 보여 주고 물어본다. 예:

- "이 폴더의 serve/를 내 장비에서 띄우려면 어떤 값을 바꿔야 해?"
- "configs/qwen3-4b-e2e-v035.yaml 의 메모리 설정이 내 GPU에도 맞아?"
- "이 오류가 JOURNEY.md에 적힌 것과 같은 원인이야?"

## 담은 파일

- `serve/.env`
- `serve/Dockerfile`
- `serve/configs/qwen3-4b-e2e-v035.sh`
- `serve/configs/qwen3-4b-e2e-v035.yaml`
- `serve/docker-compose.yaml`
- `serve/envs/.env.qwen3-4b-e2e-v035`
- `serve/requirements.txt`
- resolved.json: 원본은 담지 않고 값만 옮김
  - vllm_version: `0.35.0`
  - default_track: `wheel`
  - torch.pin: `2.14.0`
  - ngc_base.image: `nvcr.io/nvidia/pytorch:26.09-py3`
  - wheel.wheel_url: `https://github.com/vllm-project/vllm/releases/download/v0.35.0/vllm-0.35.0-cp38-abi3-manylinux_2_28_aarch64.whl`
  - requirements.source: `https://github.com/vllm-project/vllm/releases/download/v0.35.0/vllm-0.35.0-cp38-abi3-manylinux_2_28_aarch64.whl`

## 이미 아는 차이

- GPU: GB10 통합 메모리(MemTotal 124608MiB)에서 잰 값이다. 외장 GPU나 메모리가 다른 장비는 `gpu-memory-utilization`과 `kv-cache-memory-bytes`를 다시 정한다.
- 동시성: KV 클램프가 32k 요청 1건 기준이다. 긴 요청을 여럿 받으려면 `kv-cache-memory-bytes`를 늘린다.
- 아키텍처: aarch64용 wheel과 `cu134` 이미지다. x86_64는 wheel과 바탕 이미지를 바꿔 빌드한다.
- 기능: tool/reasoning 파서를 켜지 않았다.
- 성능: lite 측정 1회(warm 22.73 tok/s, 요청 3건·동시 1)뿐이라 기준값이 아니다.
