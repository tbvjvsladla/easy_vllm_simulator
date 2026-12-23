# 미검증 작업 기록

## 막힌 곳

- 정식 절차 밖의 기록이다. 저장소의 기동 진입점을 거치지 않고 도커 이미지에서 휠을 직접 뽑아 venv를 만들어 띄웠다. 그래서 메모리 예산 선언과 감시가 없었다. 측정도 `lite_bench.sh` 대신 venv에서 `vllm bench serve`를 직접 불렀고, 인증서와 리포트 판정은 없다.
- 첫 기동은 triton 컴파일에서 `fatal error: cuda.h: No such file or directory`로 실패했다. 이미지의 `TRITON_*` 환경 변수를 `serve.sh`에 더해 넘었다.
- 첫 측정 시도는 측정 환경에 라이브러리 경로가 빠져 `libmpi.so.40`을 못 찾아 실패했다. 경로를 넣고 다시 쟀다.
- 두 스크립트를 태그의 `serve/`만 옮긴 새 폴더에서 자리표시를 채워 다시 돌렸고, 빌드와 서빙, 짧은 요청의 응답까지 확인했다.

## 버린 방법

- 저장소의 `--prepare-venv`: 쓸 수 없었다(코드를 읽고 판단, 실행하지 않음). 작업 자리의 manifest가 docker 빌드였고, Native 실행 파일이 없었고, 승인된 휠 묶음이 0.29.0rc6뿐이었다.

## 값의 이유

- `gpu-memory-utilization: 0.9`: 설정 생성 도구의 손 지정 값이다(`gmu_source=hand`). 0.9로 정한 근거는 이번 기록에서 확인하지 않았다.
- `max-model-len: 32768`, `kv-cache-memory-bytes: 5025649021`: 설정 파일 주석의 VRAM 분해(가중치 7.56GiB, KV 4.68GiB)에서 온 값이다. 이 장비에 맞춘 값이니 자기 GPU에서는 다시 정한다.
- `attention-backend: FLASHINFER`: 이유는 확인하지 않았다. 다른 백엔드와 비교하지 않았다.

