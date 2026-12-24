# 미검증 작업 기록

"미검증"은 아래 내용을 따로 다시 확인하지 않았다는 뜻이다. `serve/`에 없는 저장소 도구 이름이 나오면 찾지 않아도 된다. 태그에 담지 않았다.

이 설정에는 2026-12-09 15:50(KST)의 서빙 성공 기록도 있다. 담은 파일은 지금 폴더의 것이다.

## 막힌 곳

2026-12-09에 있었던 일이다. 시각은 UTC(KST는 +9시간).

1. 06:49, 혼자 띄워 성공했다. 앞방향 호환이 켜졌고 MXFP4(MarlinExperts)로 올라갔다. 짧은 요청 3건도 실패 없이 끝났다.
2. 13:16, 다른 모델과 함께 띄우다 실패했다. 빈 메모리(95.09 GiB)가 `gpu-memory-utilization 0.9`가 요구하는 양(109.52 GiB)보다 적었다. 이때 앞방향 호환은 켜져 있었다.
3. 13:31, 값을 0.19로 낮춰 다시 띄웠다. 같은 장비에는 다른 모델 두 개가 올라가 있었다. 이번에는 앞방향 호환이 꺼지고 "Minor Version Compatibility" 모드로 떴다(드라이버 580.178.04는 CUDA 13.0까지, 컨테이너는 13.4). 가중치는 다 읽었지만 MXFP4 커널용으로 바꾸는 `_repack_marlin_experts`에서 PTX 오류가 났다. 이것이 마지막 시도이고, **넘지 못했다.**

추정: 눈에 띄는 차이는 앞방향 호환 모드다. 호환이 없어서 580 드라이버가 더 새 도구로 만든 PTX를 처리하지 못했다고 보는 것이 가장 그럴듯하다. 확인 실험은 하지 않았다.

모르는 것:
- 13:31에 앞방향 호환이 왜 꺼졌는지.
- 호환을 되살리면 다시 뜨는지. 13:31 뒤에 이 모델을 띄운 기록은 찾지 못했다.
- 0.19와 동시 서빙이 영향을 줬는지. 원인이라는 근거도, 아니라는 확인도 없다.

참고: 13:47에 다른 모델(granite-4.2-8b, 양자화 지정 없음)은 같은 Minor Version 모드에서도 떴다. 이 모드라고 모든 서빙이 실패하지는 않는다.

## 버린 방법

- `gpu-memory-utilization 0.9`로 다른 모델과 함께 띄우기: 빈 메모리가 모자라 시작하지 못해 0.19로 낮췄다.
- PTX 오류 뒤에 다른 방법을 해 본 기록은 찾지 못했다.

## 값의 이유

- `gpu-memory-utilization`: yaml의 0.9는 손으로 정한 값이라고만 적혀 있다(`gmu_source=hand`). 0.19는 yaml에 없고 실행 때 CLI로 덮은 값이다. 이 모델에 나눠 준 몫 22771 MiB ÷ 전체 124608 MiB를 올림해서 계산했다. 그래서 로그에 `Found duplicate keys --gpu-memory-utilization`이 남는다. 담은 compose로 같은 덮어쓰기를 하려면 `serve/`에서 `SERVE_TIME_GMU=0.19 BASH_ENV=/serve_time_gmu.sh docker compose --env-file .env --env-file envs/.env.gpt-oss-20b-v035 --profile serve up -d`처럼 부른다(이 명령으로 다시 띄워 보지는 않았다).
- `kv-cache-memory-bytes: 3475753600`: yaml 주석의 VRAM 분해에 있는 KV 캐시 약 3.24 GiB다.
- `quantization: mxfp4`, `attention-backend: TRITON_ATTN`, `max-model-len: 131072`: yaml의 레시피 값이다. 고른 이유는 확인하지 못했다.

