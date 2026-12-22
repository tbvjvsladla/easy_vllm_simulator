# 02 · 계보 서사. 이 셀의 형상에 도달하기까지

> 사람은 산문을, Agent 는 ` ```hint-event ` 블록을 읽는다(같은 사실의 두 표면). `kind: wall` 블록만 위에서부터 읽으면 넘은 벽의 순서가 나온다.
> `> [원문] <문서 stem> §<절>` 인용은 출처 문서(기계 치환 후)의 글자 그대로다. 해설은 인용 밖에 있다.

<!-- FACT:lineage -->
계보 문서 11건 — 서사는 **이 목록 전체**를 읽고 쓴다(이 셀 1회분이 아니다). 순서 = 계층 → 깊이 → 관련도 → 날짜. 크기(바이트)는 읽기 예산용이다. 원시 증거 후보(엔진 · 빌드 로그)는 발행자 평면 draft `inputs/LINEAGE.full.json` 의 `evidence_candidates` 다(페이로드 `LINEAGE.json` 은 수신자 요약 — plan_26092908 §4.6).

| # | 문서 | 종류 | 날짜 | 깊이 | 크기 | 셀 축 토큰 | 대체됨 |
|---|---|---|---|---|---|---|---|
| 1 | `docs/benchmark/bench_report_26121719_qwen4-35b-a3b_GB10_0.35.0.md` | bench_report | 26121719 | 0 | 5782 | 0.35.0 · bf16 · both · easy-vllm:0.35.0-cu134-aarch64-source-gb10-bf16 · qwen4 | — |
| 2 | `docs/testlog/testlog_26122220_08_57_qwen4_bf16_261217_v2.md` | testlog | 26122220 | 0 | 742 | 0.35.0 · bf16 · both · qwen4 · qwen4-bf16-both | — |
| 3 | `docs/testlog/testlog_26121516_Qwen4_035_호환성.md` | testlog | 26121516 | 0 | 10215 | 0.35.0 · bf16 · qwen4 | — |
| 4 | `docs/devlog/devlog_26121719_Qwen4_BF16_디코딩.md` | devlog | 26121719 | 0 | 632 | 0.35.0 · bf16 · qwen4 | — |
| 5 | `docs/testlog/testlog_261217_Qwen4_1M_디코드_탐색.md` | testlog | 미관측 | 0 | 5793 | 0.35.0 · bf16 · qwen4 | — |
| 6 | `docs/devlog/devlog_26122220_08_57_qwen4_bf16_261217_v2.md` | devlog | 26122220 | 0 | 637 | bf16 · qwen4 | — |
| 7 | `docs/plan/plan_26122220_08_57_qwen4_bf16_261217_v2.md` | plan | 26122220 | 0 | 730 | bf16 · qwen4 | — |
| 8 | `docs/testlog/testlog_26121719_Qwen4_BF16_디코딩.md` | testlog | 26121719 | 1 | 1356 | 0.35.0 · bf16 · both · qwen4 · qwen4-bf16-both | — |
| 9 | `docs/benchmark/bench_report_26121518_qwen4-35b-a3b_GB10_0.35.0.md` | bench_report | 26121518 | 1 | 5741 | 0.35.0 · both · qwen4 | — |
| 10 | `docs/benchmark/bench_report_26121714_qwen4-35b-a3b_GB10_0.35.0.md` | bench_report | 26121714 | 1 | 5774 | 0.35.0 · both · qwen4 | — |
| 11 | `docs/plan/plan_26121716_Qwen4_디코딩_패치_조사.md` | plan | 26121716 | 1 | 3777 | 0.35.0 · bf16 · qwen4 | — |
<!-- /FACT:lineage -->

## 2.1 출발점
> 이 절이 답하는 질문: 이 계보는 무엇을 목표로, 어떤 조건에서 출발했는가, 첫 plan 은 무엇을 가정했고, 사람은 무엇을 결정했는가?

목표는 Qwen4 계열을 단일 GB10의 vLLM 0.35.0에서 장문으로 구동하고 BF16 디코딩을 조사하는 것이었다. 초기 테스트에서 모델 설정 파싱이 막혔으며, 이후 호환 계층과 소스 빌드가 쓰였다.

> [원문] plan_26121716_Qwen4_디코딩_패치_조사 §기준과 목표
> vLLM 0.35.0 소스 4cc0dd4cb95e7cbe783e2532778520cfda95b914, TP=1, BF16 본 모델과 KV 24 GiB, 초안 헤드만 FP8, MTP 1, Engram 디스크 오프로드, Hermes 유지. 기존 [장문 비교](../benchmark/context_compare_261217_qwen4_gb10.md)의 983,040 입력 목표에서 40.22 tok/s/user, TTFT 482초가 기준이다. 이때 128토큰 중 첫 토큰 이후는 약 3.16초다. 장문 신규 요청과 캐시가 재사용되는 에이전트 후속 턴의 체감은 다르다.

이후 사용자는 초안 헤드를 포함한 BF16 유지를 지정했다. 체크포인트 전체 해시와 HF revision은 확인되지 않았고 장문 회상은 단일 사례다. 이미지 CUDA와 호스트 드라이버는 00의 출처별 표를 따른다.


## 2.2 벽과 해소
> 아래는 블랙박스 원장에서 기계가 묶은 이 셀의 기동 시도다. 서사에 "몇 번 띄웠다" 를 적기 전에 대조한다(행 전문은 01 §1.4).

<!-- FACT:event_attempts -->
**이 셀의 기동 시도**(블랙박스 원장 · 01 §1.4 행 전문)

> **캠페인 경계 미관측** — 재생 모드(캠페인 밖 측정(측정 시점 ACTIVE=_bootstrap · 이 측정의 캠페인 인스턴스 없음)) — 캠페인 선언을 관측하지 못한다 · 경계 미관측 — 라벨(셀 이름)로 묶은 행 전부를 이 셀의 행으로 센다(같은 셀 이름의 앞선 캠페인 행이 섞였을 수 있다)

> **원장 관측 범위**(노드별 첫 행 → 마지막 행 · evidence.event_ledger_spans): main = 2026-12-15T06:49:27Z → 2026-12-22T12:37:35Z(`docs/logs/main/events/2026-12.jsonl` · `docs/logs/main/events/thermal.jsonl` · `docs/logs/main/events/watchdog.jsonl`)

| 시도 | 노드 | label | 선언(UTC) | 갱신(renew) | 사살 · 트립 · 거부 | 닫힘 | 그 밖 행 |
|---|---|---|---|---|---|---|---|
| 1 | main | `serve-qwen4-bf16-qsa`(라벨 다름 — 같은 노드 · 이 셀 라벨 아님) | 2026-12-17T07:46:36Z | 1회 · 첫 2026-12-17T07:46:37Z | 없음 | `budget_clear` 2026-12-17T07:50:27Z | 3 |
| 2 | main | `serve-qwen4-bf16-both` | 2026-12-17T07:50:27Z | 1회 · 첫 2026-12-17T07:50:28Z | 없음 | `budget_clear` 2026-12-17T07:54:48Z | 7 |
| 3 | main | `serve-qwen4-bf16-both2`(라벨 다름 — 같은 노드 · 이 셀 라벨 아님) | 2026-12-17T07:54:48Z | 1회 · 첫 2026-12-17T07:54:49Z | 없음 | `budget_clear` 2026-12-17T07:59:14Z | 0 |
| 4 | main | `serve-qwen4-bf16-both2`(라벨 다름 — 같은 노드 · 이 셀 라벨 아님) | 2026-12-17T09:21:33Z | 1회 · 첫 2026-12-17T09:21:34Z | 없음 | `budget_clear` 2026-12-17T09:49:20Z | 0 |
| 5 | main | `serve-qwen4-bf16-both` | 2026-12-17T09:49:20Z | 1회 · 첫 2026-12-17T09:49:21Z | 없음 | `budget_clear` 2026-12-17T10:16:54Z | 8 |
| 6 | main | `serve-qwen4-bf16-both` | 2026-12-17T10:16:54Z | 1회 · 첫 2026-12-17T10:16:55Z | 없음 | `budget_clear` 2026-12-17T10:22:15Z | 8 |
| 7 | main | `serve-qwen4-bf16-both` | 2026-12-17T10:22:15Z | 1회 · 첫 2026-12-17T10:22:16Z | 없음 | `budget_clear` 2026-12-17T10:30:08Z | 7 |
| 8 | main | `serve-qwen4-bf16-both` | 2026-12-17T10:30:08Z | 39회 · 첫 2026-12-17T10:30:09Z | 없음 | `budget_clear` 2026-12-18T04:25:43Z | 49 |
| 9 | main | `serve-qwen4-bf16-both` | 2026-12-18T09:05:22Z | 123회 · 첫 2026-12-18T09:05:22Z | 없음 | —(닫힘 행 없음) | 129 |
| 10 | main | `serve-qwen4-bf16-both` | 2026-12-20T23:07:31Z | 76회 · 첫 2026-12-20T23:07:32Z | 없음 | —(닫힘 행 없음) | 78 |
<!-- /FACT:event_attempts -->

> 이 절이 답하는 질문: 이 셀의 형상에 도달하기까지 어떤 벽을, 어떤 순서로, 무엇으로 넘었는가? (계보 전체, 이 셀 1회분이 아니다)

### W1 설정 파싱
초기 시험의 실패는 설정 파싱 단계다. 실제 GPU 적재 실패로 확대하지 않는다. 이후 호환 계층을 적용한 구성의 기능 검증이 기록됐다.

```hint-event
id: W1
kind: wall
증상: 이미지의 설정 파서가 qwen4_moe를 인식하지 못했다
서명: "Transformers가 `qwen4_moe`를 인식하지 못한다"
원인: 모델 설정 유형이 당시 이미지의 인식 목록에 없다
해소: Qwen4 설정 호환 계층을 사용했다
검증: testlog_26121719_Qwen4_BF16_디코딩 §GB10 단일 노드 Qwen4 BF16 검증
전이등급: arch-invariant
출처: [testlog_26121516_Qwen4_035_호환성 §Qwen4-35B-A3B / vLLM 0.35.0 초기 호환성 검사, testlog_26121719_Qwen4_BF16_디코딩 §GB10 단일 노드 Qwen4 BF16 검증]
```

> [원문] testlog_26121516_Qwen4_035_호환성 §Qwen4-35B-A3B / vLLM 0.35.0 초기 호환성 검사
> - 로컬 설정의 architecture `Qwen4MoeForConditionalGeneration`, model_type `qwen4_moe`가 이미지의 vLLM registry에 없다. 이미지 내부 vLLM `get_config`를 로컬 read-only 마운트 및 HF offline으로 수행한 결과 exit 1: Transformers가 `qwen4_moe`를 인식하지 못한다. 원문: `docs/simlog/26121516_Qwen4_초기_호환성/config-probe.log`. 설정 파싱 단계 실패이며 실제 serve 실행 실패나 GPU 로딩 실패로 확대하지 않는다.

### W7 Docker GPU 런타임
이 환경에는 이름 지정 nvidia 런타임이 없어 기존 trial과 single Compose가 실패했다. GPU device request 방식으로 수정했으며, 당시 torch GPU 조회 성공은 실제 모델 서빙 검증과 구별된다.

```hint-event
id: W7
kind: wall
증상: 기존 trial과 single Compose가 GPU 런타임을 지정할 수 없었다
서명: "Docker에 이름 지정 `nvidia` 런타임이 없어 기존 trial 및 single Compose가 실패"
원인: Docker에 이름 지정 nvidia 런타임이 없었다
해소: trial과 single Compose를 GPU device request로 변경했다
검증: testlog_26121516_Qwen4_035_호환성 §Qwen4-35B-A3B / vLLM 0.35.0 초기 호환성 검사
전이등급: arch-invariant
출처: [testlog_26121516_Qwen4_035_호환성 §Qwen4-35B-A3B / vLLM 0.35.0 초기 호환성 검사]
```

### W8 site-init 출력 부작용
모델 호환 패치의 표준 출력이 cpuinfo 하위 프로세스의 JSON 파싱을 손상했다. 메시지를 stderr로 옮긴 별도 v2 이미지의 로컬 JSON 검사는 통과했으나 그 검사 자체는 가중치 추론 증명이 아니다.

```hint-event
id: W8
kind: wall
증상: cpuinfo 하위 프로세스의 JSON 파싱이 손상됐다
서명: "패치의 site-init 표준 출력이 `cpuinfo.get_cpu_info()` 하위 프로세스의 JSON 파싱을 손상"
원인: site-init 메시지가 표준 출력에 기록됐다
해소: 메시지를 stderr로 옮긴 v2 별도 이미지를 빌드했다
검증: testlog_26121516_Qwen4_035_호환성 §Qwen4-35B-A3B / vLLM 0.35.0 초기 호환성 검사
전이등급: arch-invariant
출처: [testlog_26121516_Qwen4_035_호환성 §Qwen4-35B-A3B / vLLM 0.35.0 초기 호환성 검사]
```

### W3 자동 KV 예약과 호스트 보호
초기 4K 무제한 시험에서 KV 자동 예약 뒤 호스트 여유 메모리가 급락해 워치독이 프로세스를 종료했다. 다음 4K 기동에서는 실측에 기반한 절대 KV 제한으로 health에 도달했지만, 이는 뒤의 1M 셀 값이나 장문 성공을 증명하지 않는다.

```hint-event
id: W3
kind: wall
증상: 4K 무제한 시험의 자동 KV 예약 뒤 워치독이 종료했다
서명: "host `MemAvailable`이 6614 MiB까지 급락해 ETA 워치독이 SIGKILL했다"
원인: 43.37 GiB KV 자동 예약 후 호스트 가용 메모리가 급락했다
해소: 실측 바탕 288,575,693 B KV 제한으로 다음 4K 기동을 시험했다
검증: testlog_26121516_Qwen4_035_호환성 §Qwen4-35B-A3B / vLLM 0.35.0 초기 호환성 검사
전이등급: arch-scaled
출처: [testlog_26121516_Qwen4_035_호환성 §Qwen4-35B-A3B / vLLM 0.35.0 초기 호환성 검사]
```

### W4 chat template 부재
KV 제한 뒤 health는 200이었지만 모델 루트에 chat template이 없어 completion은 400이었다. 기존 tokenizer-compat의 템플릿을 trial과 레시피에 전달한 뒤 4K·32K 짧은 completion이 통과했다.

```hint-event
id: W4
kind: wall
증상: health 200 뒤 chat completion이 HTTP 400으로 실패했다
서명: "completion은 HTTP 400(모델 루트에 chat template 부재)으로 실패"
원인: 모델 루트에 chat template이 없었다
해소: 기존 tokenizer-compat의 템플릿과 토크나이저를 전달했다
검증: testlog_26121516_Qwen4_035_호환성 §Qwen4-35B-A3B / vLLM 0.35.0 초기 호환성 검사
전이등급: arch-invariant
출처: [testlog_26121516_Qwen4_035_호환성 §Qwen4-35B-A3B / vLLM 0.35.0 초기 호환성 검사]
```

### W5 MTP override 호환
기존 config 어댑터가 MTP 1 기동에서 `hf_overrides`를 거부했다. upstream `get_config`의 후처리 계약을 유지하도록 호환 레이어를 수정하고 오프라인 config probe를 확인했다. 별도 CUDA 재컴파일은 없었다.

```hint-event
id: W5
kind: wall
증상: MTP 1 기동에서 config 어댑터가 override를 거부했다
서명: "원래 config 어댑터가 `hf_overrides`를 거부했다"
원인: 어댑터가 upstream 후처리에 필요한 override를 거부했다
해소: get_config의 후처리 override 적용 계약을 유지하도록 수정했다
검증: testlog_261217_Qwen4_1M_디코드_탐색 §Qwen4
전이등급: arch-invariant
출처: [testlog_261217_Qwen4_1M_디코드_탐색 §Qwen4]
```

### W6 포트 바인딩 충돌
재부팅 뒤 다른 서비스가 특정 인터페이스의 포트를 먼저 점유해 Docker의 전체 인터페이스 바인딩이 실패했다. 단일 Compose 템플릿과 출력을 SERVING_IP를 사용하도록 바꾸고 해당 Hermes env는 루프백으로 지정했다. 기존 두 세션은 안전 teardown으로 회수했다.

```hint-event
id: W6
kind: wall
증상: 재부팅 후 Docker 전체 인터페이스 바인딩이 실패했다
서명: "Tailscale이 특정 인터페이스 8080을 먼저 점유해 Docker의 0.0.0.0 바인딩에 실패했다"
원인: 특정 인터페이스의 같은 포트가 이미 점유됐다
해소: Compose에 SERVING_IP를 적용하고 해당 env를 루프백으로 지정했다
검증: testlog_261217_Qwen4_1M_디코드_탐색 §Qwen4
전이등급: arch-invariant
출처: [testlog_261217_Qwen4_1M_디코드_탐색 §Qwen4]
```

### W2 SM121 BF16 경로
SM121 표에 이 모델의 일부 가중치 형상이 없었고 QSA 전체 패치는 충돌했다. GEMM 표와 BF16 QSA 설정을 이식해 시험했다. 배포된 사본과 이미지 내부 파일이 같은 바이트라는 관측은 독립 재빌드 성공을 뜻하지 않는다.

```hint-event
id: W2
kind: wall
증상: QSA 전체 패치가 충돌했다
서명: "qsa_fp8.py 충돌로 전체 패치는 실패했다"
원인: QSA FP8 경로에 적용 충돌이 관측됐다
해소: SM121 BF16 경로만 이식하고 FP8 경로는 제외했다
검증: testlog_26121719_Qwen4_BF16_디코딩 §GB10 단일 노드 Qwen4 BF16 검증
전이등급: arch-locked
출처: [plan_26121716_Qwen4_디코딩_패치_조사 §후보와 이식 근거, testlog_26121719_Qwen4_BF16_디코딩 §GB10 단일 노드 Qwen4 BF16 검증]
```


## 2.3 기각된 시도 · 반증된 축
> 이 절이 답하는 질문: 무엇을 시도했다가 버렸고, 어떤 축이 반증됐는가?

```hint-event
id: R1
kind: rejected
시도: ReplaySSM과 MTP1 조합
기각사유: GDN에서 speculative decoding 미지원 가드로 서버 기동 전에 거절됐다
재개조건: 상위 엔진이 해당 조합을 정식 지원하고 기능 스모크를 통과할 때
출처: [testlog_261217_Qwen4_1M_디코드_탐색 §Qwen4 1M 디코드 탐색]
```

FP8 초안 헤드는 사용자의 BF16 유지 결정으로 최종 형상에서 제외됐다. 성능 비교의 조건 차이를 인과로 해석하지 않는다.

```hint-event
id: R2
kind: rejected
시도: 1M 탐색 중 GuideLLM 0.7.3 스윕
기각사유: 최신 릴리스 정책에 대한 사용자 정정에 따라 미완료 스윕을 중단했고 성능 판정에 사용하지 않았다
재개조건: 별도 조건의 이력으로 보존하고 현행 도구 정책을 다시 확인한다
출처: [testlog_261217_Qwen4_1M_디코드_탐색 §Qwen4]
```

같은 testlog는 공식 0.9.0 이미지 태그를 찾지 못해 공식 소스의 Containerfile에서 Docker 미지원 옵션만 제거한 ARM64 이미지를 빌드하고 버전을 확인한 과정을 기록한다. 이는 이전 16K의 이미 완료된 0.7.3 측정과 구별해야 한다.

```hint-event
id: R3
kind: rejected
시도: upstream Qwen4 지원 PR #71659 전체 이식
기각사유: 별도 clone 적용에서 7개 파일 reject와 Rust frontend 및 CUDA 연산자 변경이 있어 전체 PR을 검증 없이 이미지에 넣지 않았다
재개조건: 이식 대상 버전에서 변경분을 다시 적용하고 빌드 및 기능을 검증한다
출처: [testlog_26121516_Qwen4_035_호환성 §Qwen4-35B-A3B / vLLM 0.35.0 초기 호환성 검사]
```


## 2.4 오진과 정정
> 이 절이 답하는 질문: 계보 중 무엇을 잘못 진단했고, 어떻게 정정됐으며, 지금 그 주장의 지위는 무엇인가?

초기 네이티브 확장 확인에서 구 이름을 사용한 검사가 실패했지만, 정식 확장명으로 다시 확인했다. 이는 모델 적재 실패의 증거가 아니다.

```hint-event
id: M1
kind: misdiagnosis
증상: 초기 네이티브 확장 import 검사 실패
서명: "첫 `_C` import 실패는 검사에서 구 명칭을 쓴 오류였으며 0.35.0 정식 확장명으로 교정했다."
원인: 검사에서 이전 확장명으로 import를 시도했다
해소: 정식 확장명으로 검사한 결과 두 확장 import가 성공했다
검증: testlog_26121516_Qwen4_035_호환성 §Qwen4-35B-A3B / vLLM 0.35.0 초기 호환성 검사
전이등급: judgment
현재지위: 확증
출처: [testlog_26121516_Qwen4_035_호환성 §Qwen4-35B-A3B / vLLM 0.35.0 초기 호환성 검사]
```

> [원문] testlog_26121516_Qwen4_035_호환성 §Qwen4-35B-A3B / vLLM 0.35.0 초기 호환성 검사
> - source-build 완료: 이미지 digest `sha256:d2655a45982e0238e449b49b9372f2361bacb9fac9d70f1dc8e2ee79aa790e82`, `vllm.__version__=0.35.0`, 설치 메타데이터 `0.35.0+cu134`, torch 2.14.0a0+b2c75dd062.nv26.09 / CUDA 13.4 / transformers 5.25.1. GPU torch matmul 결과 1024, `_C_stable_libtorch` 및 `_moe_C_stable_libtorch` import 성공. 첫 `_C` import 실패는 검사에서 구 명칭을 쓴 오류였으며 0.35.0 정식 확장명으로 교정했다. 원문 `source-image-gpu-probe-corrected.log`.


## 2.5 값의 이력
> 이 절이 답하는 질문: 이 셀의 핵심 값들은 어떻게 정해졌고, 그 값의 형상이 버티는 기전은 무엇이며, 어떤 값이 조정된 적 없이 승계됐는가?

MTP 1은 장문을 우선해 유지됐다(V10). KV 크기와 최대 문맥은 이 단일 GB10 형상의 선언값이며 다른 장치에 옮길 때 재산출해야 한다. 초기 자동 예약은 호스트 메모리 부족을 유발했지만 서로 다른 시도이므로 현재 값의 필요량을 증명하지는 않는다.

> [원문] plan_26121716_Qwen4_디코딩_패치_조사 §기준과 목표
> vLLM 0.35.0 소스 4cc0dd4cb95e7cbe783e2532778520cfda95b914, TP=1, BF16 본 모델과 KV 24 GiB, 초안 헤드만 FP8, MTP 1, Engram 디스크 오프로드, Hermes 유지. 기존 [장문 비교](../benchmark/context_compare_261217_qwen4_gb10.md)의 983,040 입력 목표에서 40.22 tok/s/user, TTFT 482초가 기준이다. 이때 128토큰 중 첫 토큰 이후는 약 3.16초다. 장문 신규 요청과 캐시가 재사용되는 에이전트 후속 턴의 체감은 다르다.


## 2.6 되풀이하지 말 것
> 이 절이 답하는 질문: 다음 사람이 같은 비용을 치르지 않으려면 무엇을 하지 말아야 하는가?

- 설정 파싱 오류를 GPU 적재 실패로 단정하지 말 것 — W1 — 단계별 로그를 확인한다.
- SM121 이외 장치에 최적화 결과를 그대로 대입하지 말 것 — W2 — 각 장치에서 스모크와 성능을 측정한다.
- ReplaySSM과 MTP 가드를 우회하지 말 것 — R1 — 지원 버전에서 기능을 재확인한다.
- 이전 짧은 측정과 장문 측정의 조건을 혼합하지 말 것 — testlog_261217_Qwen4_1M_디코드_탐색 — 입력과 반복 조건을 나란히 기록한다.
- 호스트 예산 없이 기동하지 말 것 — plan_26121716_Qwen4_디코딩_패치_조사 — 안전 게이트를 통과한다.


## 2.7 열린 물음
> 이 절이 답하는 질문: 아직 설명되지 않았거나 시도되지 않은 것은 무엇인가?

```hint-event
id: Q1
kind: open-question
물음: 상위 vLLM에서 SM121 BF16 자체 이식이 여전히 필요한가
현재상태: 이 결과는 0.35.0 소스 빌드의 관측이다
다음관측: 상위 버전의 해당 심볼과 동일 형상의 기능 및 성능을 확인한다
출처: [plan_26121716_Qwen4_디코딩_패치_조사 §후보와 이식 근거]
```

파생 diff에 대한 원본 라이선스와 배포 시 필요한 고지의 충족 여부도 미확인이다. PR #71974와 #74416의 해당 커밋 및 라이선스를 검토해야 한다.

