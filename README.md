# minicpm-o-5_5 · vLLM 0.36.0 · NVIDIA GB10 · 서빙 성공

- 모델: `/app/models/hugging_face_ver_model/Openbmb/MiniCPM-o/MiniCPM-o-5_5`
- vLLM: 0.36.0
- 장비: NVIDIA GB10 1장 × 노드 1대
- 실행 방식: docker
- 결과: 서빙 성공
- 서빙 포트: `8000`
- 이미지: `easy-vllm:0.36.0-cu134-aarch64-source-sm12x`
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

모델 위치: `/__HINT_NAS_MODEL_DIR__` 폴더가 컨테이너의 `/app/models`로 붙고, `serve/configs/mcpo55-fin2.yaml`의 `model:`은 그 아래 `hugging_face_ver_model/Openbmb/MiniCPM-o/MiniCPM-o-5_5`다.

## 빌드

이미지 이름은 `serve/envs/.env.mcpo55-fin2`의 `IMAGE_TAG`다. `docker images`에 같은 이름이 있으면 새 이름으로 바꾼다.

compose에 `runtime: nvidia`가 있어 도커에 `nvidia` 런타임이 등록돼 있어야 한다. `docker info | grep -i runtimes`에 `nvidia`가 없으면 `up`에서 막힌다. CDI(`nvidia.com/gpu=all`)가 설정된 장비라면 `serve/docker-compose.yaml`의 `runtime: nvidia` 줄을 아래로 바꾼다.

```yaml
deploy: {resources: {reservations: {devices: [{driver: cdi, device_ids: ["nvidia.com/gpu=all"], capabilities: [gpu]}]}}}
```

```bash
cd serve
docker compose --env-file .env --env-file envs/.env.mcpo55-fin2 --profile serve config
docker compose --env-file .env --env-file envs/.env.mcpo55-fin2 --profile serve build
```

## 모델 받기

이미 있으면 건너뛴다. 모델이 없으면 서빙이 바로 멈춘다.

모델 받는 곳: Hugging Face `openbmb/MiniCPM-o-5_5` revision `22e33b1e4e59ae15bf1ea925605e6c79917dfd32`(받은 폴더 `.cache/huggingface/download/*.metadata` 에서 확인 · 88개 파일 · 약 71.9 GB · BF16 원본). `hf download openbmb/MiniCPM-o-5_5 --revision 22e33b1e4e59ae15bf1ea925605e6c79917dfd32 --local-dir <모델 폴더>/hugging_face_ver_model/Openbmb/MiniCPM-o/MiniCPM-o-5_5` 로 받았다. 양자화 체크포인트는 쓰지 않았다(FP8 은 vLLM 이 읽을 때 적용). 드래프트 모델은 이 레시피에 필요 없다.

## 서빙

```bash
cd serve
docker compose --env-file .env --env-file envs/.env.mcpo55-fin2 --profile serve up -d
```

확인:

```bash
curl http://localhost:8000/v1/models
```

뜨면 추론 요청 예(`<id>`는 위 응답의 `id`):

```bash
curl http://localhost:8000/v1/completions -H 'Content-Type: application/json' -d '{"model": "<id>", "prompt": "Hello", "max_tokens": 16}'
```

내리기:

```bash
cd serve
docker compose --env-file .env --env-file envs/.env.mcpo55-fin2 --profile serve down
```

## 막히면 묻기

이 폴더와 오류 로그를 에이전트에게 보여 주고 물어본다. 예:

- "이 폴더의 serve/를 내 장비에서 띄우려면 어떤 값을 바꿔야 해?"
- "configs/mcpo55-fin2.yaml 의 메모리 설정이 내 GPU에도 맞아?"
- "이 오류가 JOURNEY.md에 적힌 것과 같은 원인이야?"

## 담은 파일

- `serve/.env`
- `serve/Dockerfile.source-build`
- `serve/build_patches/.gitkeep`
- `serve/build_patches/50-audio-extras.sh`
- `serve/build_patches_src/.gitkeep`
- `serve/build_patches_src/40-minicpmo5_5-backport.sh`
- `serve/build_patches_src/PROVENANCE.json`
- `serve/configs/arm_patch.sh`
- `serve/configs/mcpo55-fin2.sh`
- `serve/configs/mcpo55-fin2.yaml`
- `serve/configs/mcpo55-fin2_patch.py`
- `serve/docker-compose.yaml`
- `serve/envs/.env.mcpo55-fin2`
- `serve/requirements.txt`

### 값만 옮긴 것

`resolved.json` 원본은 담지 않고 아래 값만 옮겼다.

- vllm_version: `0.36.0`
- default_track: `source-build`
- torch.pin: `2.14.0`
- ngc_base.image: `nvcr.io/nvidia/pytorch:26.09-py3`
- requirements.source: `https://raw.githubusercontent.com/vllm-project/vllm/v0.36.0/requirements/cuda.txt`

## 이미 아는 차이

- 빌드가 vLLM 0.36.0 에 MiniCPM-o 5.5 지원 PR 두 개(#76852 · #78475)를 얹는다(`serve/build_patches_src/40-minicpmo5_5-backport.sh` · `SM12X_PORT=1`). 0.36.0 릴리스 자체에는 이 모델이 없다. 두 PR 이 들어간 vLLM 이면 이 패치는 필요 없다.
- `serve/build_patches/50-audio-extras.sh` 는 vLLM `audio` extra(av·soundfile·soxr·mistral_common[audio])를 기존 패키지를 바꾸지 않고 더한다. 없으면 오디오 입력이 "install vllm[audio]" 500 으로 죽는다.
- `serve/configs/mcpo55-fin2_patch.py` 는 오디오 리샘플러를 torchaudio 대신 soxr 로 바꾼다. NGC torch 이미지에 torchaudio 가 없어서다. torchaudio 가 있는 이미지면 필요 없다.
- 이미지는 NGC CUDA forward-compat libcuda 를 `BASH_ENV=/etc/bash.bashrc` 로 고른다(compose 가 그 값을 넘긴다). 호스트 드라이버가 이미지 CUDA 13.4 이상이면 영향이 없다.
- `kv-cache-memory-bytes: 5523081001` 은 GB10(128 GB 통합 메모리)에서 262144 토큰 1개 시퀀스분(엔진 KV 267,284 토큰)으로 맞춘 절대값이다. 메모리가 다르면 다시 잰다. 긴 요청을 여러 개 동시에 받으려면 이 값을 늘려야 한다.
- 온라인 FP8(`quantization: fp8`) + `moe-backend: marlin` 은 W8A16 경로다. FP8 활성화를 지원하는 GPU(SM90/SM100)에서는 다른 MoE 백엔드가 더 빠를 수 있다. GB10(sm_121)에서 `flashinfer_cutlass` 는 이 양자화 방식을 지원하지 않아 기동이 실패했다.
- 측정(GB10 · GuideLLM 0.9.0 기본 합성 텍스트 · 3회 반복): 동시 1 = 51.1 tok/s/요청, 동시 16 = 225.6 tok/s 합계. 23만 토큰 입력 한 번의 prefill 은 약 92 초.
- `serve/Dockerfile.source-build` 의 `__HINT_NODE_IP_2__` 는 주석 속 문서 절 번호가 IP 형식이라 가려진 것이다. 값을 넣을 필요가 없다.
- 멀티모달(이미지·오디오)은 켠 채로 두었고 기동 확인만 했다. 성능 측정은 텍스트로만 했다.
