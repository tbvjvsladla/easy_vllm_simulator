# qwen3-4b · vLLM 0.35.0 · NVIDIA GB10 · 서빙 성공

- 모델: `/app/models/hugging_face_ver_model/Qwen/Qwen3/Qwen3-4B`
- vLLM: 0.35.0
- 장비: NVIDIA GB10 1장 × 노드 1대
- 실행 방식: venv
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
| `__HINT_NAS_MODEL_DIR__` | 모델 체크포인트를 둔 폴더 | `data/models` | `serve/.env`, `serve/venv/qwen3-4b-e2e-v035/serve.sh` |
| `__HINT_TIKTOKEN_DIR__` | tiktoken 캐시 폴더 | `data/tiktoken_cache` | `serve/.env` |

모델 위치: `serve/configs/qwen3-4b-e2e-v035.yaml`의 `model:`은 `/app/models/hugging_face_ver_model/Qwen/Qwen3/Qwen3-4B`이다.

## 빌드

도커 이미지가 먼저 필요합니다. venv에 넣을 휠을 그 이미지에서 꺼냅니다.

```bash
cd serve
docker build -f Dockerfile -t easy-vllm:0.35.0-cu134-aarch64-wheel .
bash venv/qwen3-4b-e2e-v035/build.sh
```

## 서빙

```bash
cd serve
bash venv/qwen3-4b-e2e-v035/serve.sh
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
- `serve/envs/.env.qwen3-4b-e2e-v035`
- `serve/requirements.txt`
- `serve/venv/qwen3-4b-e2e-v035/build.sh`
- `serve/venv/qwen3-4b-e2e-v035/serve.sh`
- resolved.json: 원본은 담지 않고 값만 옮김
  - vllm_version: `0.35.0`
  - default_track: `wheel`
  - torch.pin: `2.14.0`
  - ngc_base.image: `nvcr.io/nvidia/pytorch:26.09-py3`
  - wheel.wheel_url: `https://github.com/vllm-project/vllm/releases/download/v0.35.0/vllm-0.35.0-cp38-abi3-manylinux_2_28_aarch64.whl`
  - requirements.source: `https://github.com/vllm-project/vllm/releases/download/v0.35.0/vllm-0.35.0-cp38-abi3-manylinux_2_28_aarch64.whl`

## 이미 아는 차이

- 이 기록은 저장소의 정식 venv 절차가 아니다. 도커 이미지에서 휠을 직접 뽑아 띄웠고, 메모리 예산 선언과 감시가 없었다.
- 모델 폴더는 `serve.sh`의 `MODEL_DIR`가 정한다. `--model`로 넘기므로 yaml의 `model:`(컨테이너 경로 `/app/models/...`)을 덮는다. 다른 곳에 있으면 `MODEL_DIR=<폴더> bash venv/qwen3-4b-e2e-v035/serve.sh`로 띄운다.
- venv의 두 스크립트는 `serve/.env`를 읽지 않는다. 이 파일의 자리표시는 venv 실행에는 쓰이지 않는다.
- 호스트에 Python 3.12, venv, g++, Python 헤더(python3.12-dev)가 있어야 한다. triton이 서빙 때 C 코드를 컴파일한다.
- 작업 폴더 `work/`(휠, venv, 라이브러리)가 27GB쯤 생긴다. `work/venv`가 있으면 `build.sh`는 멈춘다.
- 이 장비의 GPU 드라이버(580)는 이미지의 CUDA(615 계열)보다 오래돼 이미지의 호환 라이브러리를 먼저 썼다. `serve.sh`가 드라이버를 보고 정한다.
- 이미지의 editable 설치 패키지(torchao)는 venv에 담지 않았다.
- 도커 이미지는 이미 있던 것을 썼다. 이번 기록에서 위의 `docker build`는 다시 돌리지 않았다.
