# 미검증 작업 기록

"미검증"은 아래 내용을 따로 다시 확인하지 않았다는 뜻이다. `serve/`에 없는 저장소 도구 이름이 나오면 찾지 않아도 된다. 태그에 담지 않았다.

이 설정에는 2026-12-28 23:04(KST)의 서빙 실패 기록도 있다. 담은 파일은 지금 폴더의 것이다.

## 막힌 곳

- `easy-vllm:0.36.0-cu134-aarch64-source` (`vllm 0.36.1.dev0+g770a0d5ea.d20261228`, `transformers 5.27.1`) 는 `DoryForCausalLM` 을 기본 지원해 별도 모델 패치 없이 55초 만에 READY 되었다.
- `s2-g-gpt-oss-20b-v036` 과 동시 서빙(`8922`/`8923`)하기 위해 컨테이너별 `COMPOSE_PROJECT_NAME` 분리 및 `type -t vllm` 분기 호출(`BASH_ENV=/serve_time_gmu.sh` 우회 방지)을 적용했다.
- functional smoke: 일관된 추론 출력(`max_tokens=64`, `finish_reason="length"`)으로 PASS.
- 동시 벤치마크: lite PASS (output `12.26 tok/s`, peak `17.00`, mean TTFT `116.65 ms`, mean TPOT `81.28 ms`). 스윕(`levels=[1,2,4,8,16]`, `in=1024`, `out=256`, `n=16`, `warmup=2`, `repeats=3`, `backend=openai`, `vllm-bench-serve` 도구): 15/15 완주, 절삭 0건. output throughput (run1/2/3): `c=1` `8.25/8.79/9.23` (band `10.17%`), `c=2` `29.83/39.42/39.36` (`0.56%`), `c=4` `75.46/75.46/75.52` (`0.11%`), `c=8` `139.45/139.40/139.40` (`0.06%`), `c=16` `228.91/237.75/237.78` (`0.13%`). GPU 최고 온도 `69°C`, 최저 `MemAvailable` `61502 MiB`. `gpt-oss-20b` 스윕 종료(`14:36:20Z`) 이후 `14:49:49Z` 까지는 단독 GPU 로 측정되었다.

## 버린 방법

- 기본 `COMPOSE_PROJECT_NAME` 으로 동시 기동: 첫 컨테이너를 교체해 버리므로 모델별 `COMPOSE_PROJECT_NAME` 분리로 대체.
- `exec vllm serve`: bash `exec` 는 외부 바이너리만 실행해 `BASH_ENV` 의 `vllm()` 오버라이드를 건너뛰므로 `type -t vllm` 분기로 대체.
- 스윕 실행 시 `--tool guidellm` 미전달로 기본값 `vllm-bench-serve` 가 쓰임(결과는 testlog 에 명시).

## 값의 이유

- `weights 7578 MiB`, `KV 12288 MiB`, 파생 `gmu 0.21`: `s2-g-gpt-oss-20b-v036` 과 동시 상주를 위해 두 컨테이너 합산 share(`57569 MiB`) + floor(`6144 MiB`) ≤ `124608 MiB` (headroom `60895 MiB`) 안에 들도록 산정한 값이다.
- `s2-h-dory1-4b-v036` 자체의 2026-12-28 23:04(KST) 서빙 실패 기록의 세부 원인은 이 작업에서 참조한 요약 testlog 에 별도로 적혀 있지 않아 불확실하다.

