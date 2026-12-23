# granite-4.2-8b · vLLM 0.35.0 · NVIDIA GB10 · 서빙 성공

- 모델: `/app/models/hugging_face_ver_model/IBM/Granite-4.2/granite-4.2-8b`
- vLLM: 0.35.0
- 장비: NVIDIA GB10 1장 × 노드 2대
- 실행 방식: docker
- 결과: 서빙 성공
- 서빙 포트: `8914`
- 이미지: `easy-vllm:0.35.0-cu134-aarch64-wheel`
- 바탕 이미지: `nvcr.io/nvidia/pytorch:26.09-py3`

## 읽기

실제 장비에서 띄워 본 기록이다. 정답이 아니므로 자기 장비에 맞게 확인하고 고쳐 쓴다. 파일은 `serve/`에 서빙 때와 같은 배치로 들어 있고, 겪은 일은 `JOURNEY.md`에 있다.

## 고치기

`serve/` 안의 자리표시를 자기 값으로 바꾼다. 경로는 앞의 `/`를 남기고 바꾼다.

| 자리표시 | 뜻 | 넣을 값의 예 | 들어 있는 파일 |
|---|---|---|---|
| `__HINT_NAS_MODEL_DIR__` | 모델 체크포인트를 둔 폴더 | `data/models` | `serve/.env` |
| `__HINT_NIC_2__` | 노드 사이 통신 장치 이름(`ip link`, `ibdev2netdev`) | `eth0` | `serve/envs/.env.interconnect` |
| `__HINT_NIC_3__` | 노드 사이 통신 장치 이름(`ip link`, `ibdev2netdev`) | `eth0` | `serve/envs/.env.interconnect` |
| `__HINT_NIC__` | 노드 사이 통신 장치 이름(`ip link`, `ibdev2netdev`) | `eth0` | `serve/envs/.env.interconnect` |
| `__HINT_NODE_IP_2__` | 노드 사이 통신에 쓰는 IP | `192.0.2.10` | `serve/envs/.env.cluster` |
| `__HINT_NODE_IP__` | 노드 사이 통신에 쓰는 IP | `192.0.2.10` | `serve/envs/.env.cluster` |
| `__HINT_SSH_USER__` | SSH 계정 | `user` | `serve/envs/.env.cluster` |
| `__HINT_TIKTOKEN_DIR__` | tiktoken 캐시 폴더 | `data/tiktoken_cache` | `serve/.env` |

모델 위치: `/__HINT_NAS_MODEL_DIR__` 폴더가 컨테이너의 `/app/models`로 붙고, `serve/configs/granite-42-8b-v035-mn.yaml`의 `model:`은 그 아래 `hugging_face_ver_model/IBM/Granite-4.2/granite-4.2-8b`다.

## 빌드

```bash
cd serve
docker compose --env-file .env --env-file envs/.env.cluster --env-file envs/.env.granite-42-8b-v035-mn --profile master config
docker compose --env-file .env --env-file envs/.env.cluster --env-file envs/.env.granite-42-8b-v035-mn --profile master build
```

## 서빙

```bash
cd serve
docker compose --env-file .env --env-file envs/.env.cluster --env-file envs/.env.granite-42-8b-v035-mn --profile master up -d
# 두 번째 노드에서 같은 serve 폴더를 두고:
docker compose --env-file .env --env-file envs/.env.cluster --env-file envs/.env.granite-42-8b-v035-mn --profile slave up -d
```

확인:

```bash
curl http://localhost:8914/v1/models
```

## 막히면 묻기

이 폴더와 오류 로그를 에이전트에게 보여 주고 물어본다. 예:

- "이 폴더의 serve/를 내 장비에서 띄우려면 어떤 값을 바꿔야 해?"
- "configs/granite-42-8b-v035-mn.yaml 의 메모리 설정이 내 GPU에도 맞아?"
- "이 오류가 JOURNEY.md에 적힌 것과 같은 원인이야?"

## 담은 파일

- `serve/.env`
- `serve/Dockerfile`
- `serve/configs/arm_patch.sh`
- `serve/configs/granite-42-8b-v035-mn.sh`
- `serve/configs/granite-42-8b-v035-mn.yaml`
- `serve/configs/serve_runner.sh`
- `serve/docker-compose.yaml`
- `serve/envs/.env.cluster`
- `serve/envs/.env.granite-42-8b-v035-mn`
- `serve/envs/.env.interconnect`
- `serve/requirements.txt`
- resolved.json: 원본은 담지 않고 값만 옮김
  - vllm_version: `0.35.0`
  - default_track: `wheel`
  - torch.pin: `2.14.0`
  - ngc_base.image: `nvcr.io/nvidia/pytorch:26.09-py3`
  - wheel.wheel_url: `https://github.com/vllm-project/vllm/releases/download/v0.35.0/vllm-0.35.0-cp38-abi3-manylinux_2_28_aarch64.whl`
  - requirements.source: `https://github.com/vllm-project/vllm/releases/download/v0.35.0/vllm-0.35.0-cp38-abi3-manylinux_2_28_aarch64.whl`
- 워커 쪽 서빙 기록: 담지 않음(메인에 있는 워커 로그에서 오류는 보지 못했다). 워커에 넘긴 값은 `serve/envs/.env.cluster`, `.env.interconnect`

## 이미 아는 차이

- `__HINT_NIC__`는 랜카드 이름(예: `eth0`)이고, `__HINT_NIC_2__`와 `__HINT_NIC_3__`은 RDMA 장치 이름이다(예: `mlx5_0`, `ibdev2netdev`의 왼쪽 이름).
- 통신 장치 이름, 노드 IP, SSH 계정, 모델·tiktoken 폴더는 장비마다 다르다(위 표).
- 이 기록은 NCCL이 소켓 통신(`NCCL_NET=Socket`, `NCCL_IB_DISABLE=1`)인 상태다. InfiniBand/RoCE를 켠 구성은 확인하지 않았다.
- Ray head 포트는 6380이다(`envs/.env.granite-42-8b-v035-mn`이 `.env.cluster`의 6379를 덮는다). `--env-file` 순서를 바꾸지 않는다.
- 위 빌드 명령은 첫 노드 것이다. 두 번째 노드에도 같은 이미지가 있어야 한다(기록에서는 두 노드의 torch·드라이버·빌드 원장이 같았다).
- 드라이버 580.178.04에서의 결과다. 다른 드라이버·이미지에서는 `attention-backend` 선택이 달라질 수 있다.
- `gpu-memory-utilization`은 기동 시점의 남은 메모리에 달려 있다. 다른 프로세스가 메모리를 쓰면 낮춰야 한다.
