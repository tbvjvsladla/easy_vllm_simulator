# 미검증 작업 기록

## 막힌 곳

- KV 절대 클램프를 선언하지 않은 설정으로 기동하면 도구(`single_serve_up`)가 메모리 예산을 선언하지 못해 2/7 단계에서 컨테이너를 띄우지 않고 멈췄다. `recipe.sh simulate`로 측정해 `kv-cache-memory-bytes`를 정하고 넘었다.
- `simulate` 첫 실행은 overhead 미선언으로 트라이얼 전에 멈췄고, `--overhead-mib 17971`을 주어 2회 트라이얼로 수렴했다.
- 빌드 때 NGC 선설치 패키지(flash-attn-4, grpcio-tools, datasets)와 vLLM 의존성의 pip 충돌 경고가 났다. 빌드와 스모크에는 영향이 없었고, 그 패키지의 기능은 확인하지 않았다.
- vLLM 0.35.0 로그에서 overhead와 attention 백엔드를 파서가 읽지 못해 실측 overhead가 비었다(미교정).

## 버린 방법

- 기록에서 따로 버린 서빙 방법은 보지 못했다. 클램프 없는 첫 트라이얼은 측정용이었다(KV 토큰 663040 → 클램프 뒤 34048).

## 값의 이유

- `max-model-len: 32768`, 양자화 없음(bf16): 고른 레시피 후보(bf16·32k)다.
- `kv-cache-memory-bytes: 5025649021`: 측정 트라이얼에서 32768 토큰 1건에 필요한 양으로 산정하고 검증 트라이얼을 통과한 값이다.
- `gpu-memory-utilization: 0.9`: 설정의 안전 여유를 그대로 썼다(손으로 정한 값).
- `attention-backend: FLASHINFER`: 후보(FLASHINFER, FLASH_ATTN) 중 첫 값이다. 둘의 성능을 비교한 기록은 보지 못했다.
- overhead 17971MiB: 이 모델의 실측이 아니라 같은 장비의 gpt-oss-120b 기록을 상한으로 빌린 값이다. 이 서빙의 실제 overhead 하한은 약 5.2GiB로 적혀 있다.

