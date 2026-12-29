# 미검증 작업 기록

"미검증"은 아래 내용을 따로 다시 확인하지 않았다는 뜻이다. `serve/`에 없는 저장소 도구 이름이 나오면 찾지 않아도 된다. 태그에 담지 않았다.

## 막힌 곳

- `easy-vllm:0.36.0-cu134-aarch64-source` (`vllm 0.36.1.dev0+g770a0d5ea.d20261228`, `transformers 5.27.1`) 에서 `s2-h-dory1-4b-v036` 과 동시 서빙(`8922`/`8923`)했다.
- `s1-d-gpt-oss-120b-v036_patch.py` 에서 복사한 MXFP4 `triton_kernels 3.8` SM12x 호환 패치(`s2-g-gpt-oss-20b-v036_patch.py`)를 적용해 80초 만에 READY 및 functional smoke PASS (`content="G_OK"`, `finish_reason="stop"`).
- 동시 서빙 시 단일 `vllm-serve` 서비스명 충돌을 피하기 위해 컨테이너별 `COMPOSE_PROJECT_NAME` 을 분리했고, `exec vllm serve` 가 `BASH_ENV=/serve_time_gmu.sh` 의 `vllm()` 셸 함수를 우회하는 문제를 `type -t vllm` 분기 호출로 회피했다.
- 동시 벤치마크: lite PASS (output `20.75 tok/s`, peak `23.00`, mean TTFT `386.27 ms`, mean TPOT `45.53 ms`). 스윕(`levels=[1,2,4,8,16]`, `in=1024`, `out=256`, `n=16`, `warmup=2`, `repeats=3`, `backend=openai`, `vllm-bench-serve` 도구): 15/15 완주, 절삭 0건. output throughput (run1/2/3): `c=1` `21.92/21.10/23.58` (band `0.66%`), `c=2` `36.30/36.58/36.62` (`1.08%`), `c=4` `77.68/58.45/58.74` (`26.80%`), `c=8` `94.49/96.53/97.29` (`0.90%`), `c=16` `165.54/155.95/155.86` (`10.35%`). GPU 최고 온도 `69°C`, 최저 `MemAvailable` `61502 MiB`.

## 버린 방법

- 기본 `COMPOSE_PROJECT_NAME` 으로 동시 기동: 첫 컨테이너를 교체해 버리므로 모델별 `COMPOSE_PROJECT_NAME` 분리로 대체.
- `exec vllm serve`: bash `exec` 는 외부 바이너리만 실행해 `BASH_ENV` 의 `vllm()` 오버라이드를 건너뛰고 두 번째 컨테이너가 `desired 0.9 = 109.52 GiB > free 83.47 GiB` 로 실패하므로 `type -t vllm` 분기로 대체.
- 스윕 실행 시 `--tool guidellm` 미전달로 기본값 `vllm-bench-serve` 가 쓰임(의도적 포기라기보다 실행 인자 누락; 결과는 testlog 에 명시).

## 값의 이유

- `weights 13108 MiB`, `KV 12288 MiB`, 파생 `gmu 0.26`: `s2-h-dory1-4b-v036` 과 동시 상주를 위해 두 컨테이너 합산 share(`57569 MiB`) + floor(`6144 MiB`) ≤ `124608 MiB` (headroom `60895 MiB`) 안에 들도록 산정한 값이다.
- `s2-g-gpt-oss-20b-v036_patch.py`: `gpt-oss-120b` 와 동일한 `triton_kernels 3.8` / SM12x shared memory 한계 보정 패치다.

