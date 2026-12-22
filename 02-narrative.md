# 02 · 계보 서사. 이 셀의 형상에 도달하기까지

> 사람은 산문을, Agent 는 ` ```hint-event ` 블록을 읽는다(같은 사실의 두 표면). `kind: wall` 블록만 위에서부터 읽으면 넘은 벽의 순서가 나온다.
> `> [원문] <문서 stem> §<절>` 인용은 출처 문서(기계 치환 후)의 글자 그대로다. 해설은 인용 밖에 있다.

<!-- FACT:lineage -->
계보 문서 7건 — 서사는 **이 목록 전체**를 읽고 쓴다(이 셀 1회분이 아니다). 순서 = 계층 → 깊이 → 관련도 → 날짜. 크기(바이트)는 읽기 예산용이다. 원시 증거 후보(엔진 · 빌드 로그)는 발행자 평면 draft `inputs/LINEAGE.full.json` 의 `evidence_candidates` 다(페이로드 `LINEAGE.json` 은 수신자 요약 — plan_26092908 §4.6).

| # | 문서 | 종류 | 날짜 | 깊이 | 크기 | 셀 축 토큰 | 대체됨 |
|---|---|---|---|---|---|---|---|
| 1 | `docs/testlog/testlog_26122220_08_57_inkling_combo_261218_v2.md` | testlog | 26122220 | 0 | 779 | 0.35.0 · combo · inkling · inkling-combo | — |
| 2 | `docs/benchmark/bench_report_26121814_inkling-2-mini_GB10_0.35.0.md` | bench_report | 26121814 | 0 | 5789 | 0.35.0 · easy-vllm:0.35.0-cu134-aarch64-source-ink-sm121 · inkling | — |
| 3 | `docs/devlog/devlog_26122220_08_57_inkling_combo_261218_v2.md` | devlog | 26122220 | 0 | 677 | combo · inkling · inkling-combo | — |
| 4 | `docs/plan/plan_26122220_08_57_inkling_combo_261218_v2.md` | plan | 26122220 | 0 | 738 | combo · inkling · inkling-combo | — |
| 5 | `docs/testlog/testlog_26121817_Inkling_단일노드_검증.md` | testlog | 26121817 | 1 | 1164 | combo · inkling · inkling-combo | — |
| 6 | `docs/plan/plan_26121813_Inkling_단일노드_최적화.md` | plan | 26121813 | 1 | 997 | 0.35.0 · inkling | — |
| 7 | `docs/devlog/devlog_26121817_Inkling_최적화.md` | devlog | 26121817 | 1 | 627 | 0.35.0 · inkling | — |
<!-- /FACT:lineage -->

## 2.1 출발점
> 이 절이 답하는 질문: 이 계보는 무엇을 목표로, 어떤 조건에서 출발했는가, 첫 plan 은 무엇을 가정했고, 사람은 무엇을 결정했는가?

기존 Qwen4와 동시 적재하지 않고 단일 GB10에서 기준과 최적화 형상을 비교하는 계획으로 출발했다. 계획은 모델 저장소 `thinkingmachines/Inkling-2-Mini`와 스냅샷 리비전 `5703cc202c340ac1bfcaa761345d5fd4cfc1d21c`를 선언했다. 이 선언과 별개로 로컬 체크포인트의 git HEAD는 관측되지 않았다.

> [원문] plan_26121813_Inkling_단일노드_최적화 §Inkling 2 Mini 단일 GB10 비교
> 기준은 번들 DSpark 7개, 원본 혼합정밀도, BF16 KV와 TP 1, 동시 요청 1.

## 2.2 벽과 해소
> 아래는 블랙박스 원장에서 기계가 묶은 이 셀의 기동 시도다. 서사에 "몇 번 띄웠다" 를 적기 전에 대조한다(행 전문은 01 §1.4).

<!-- FACT:event_attempts -->
**이 셀의 기동 시도**(블랙박스 원장 · 01 §1.4 행 전문)

> **캠페인 경계 미관측** — 재생 모드(캠페인 밖 측정(측정 시점 ACTIVE=_bootstrap · 이 측정의 캠페인 인스턴스 없음)) — 캠페인 선언을 관측하지 못한다 · 경계 미관측 — 라벨(셀 이름)로 묶은 행 전부를 이 셀의 행으로 센다(같은 셀 이름의 앞선 캠페인 행이 섞였을 수 있다)

> **원장 관측 범위**(노드별 첫 행 → 마지막 행 · evidence.event_ledger_spans): main = 2026-12-15T06:49:27Z → 2026-12-22T12:37:35Z(`docs/logs/main/events/2026-12.jsonl` · `docs/logs/main/events/thermal.jsonl` · `docs/logs/main/events/watchdog.jsonl`)

| 시도 | 노드 | label | 선언(UTC) | 갱신(renew) | 사살 · 트립 · 거부 | 닫힘 | 그 밖 행 |
|---|---|---|---|---|---|---|---|
| 1 | main | `serve-inkling-combo` | 2026-12-18T04:59:32Z | 4회 · 첫 2026-12-18T04:59:33Z | 없음 | `budget_clear` 2026-12-18T05:14:26Z | 13 |
| 2 | main | `serve-inkling-base`(라벨 다름 — 같은 노드 · 이 셀 라벨 아님) | 2026-12-18T05:14:26Z | 1회 · 첫 2026-12-18T05:14:27Z | 없음 | `budget_clear` 2026-12-18T05:18:44Z | 0 |
| 3 | main | `serve-inkling-combo` | 2026-12-18T05:18:45Z | 1회 · 첫 2026-12-18T05:18:46Z | 없음 | `budget_clear` 2026-12-18T05:22:48Z | 7 |
| 4 | main | `serve-inkling-combo` | 2026-12-18T05:28:43Z | 1회 · 첫 2026-12-18T05:28:44Z | 없음 | `budget_clear` 2026-12-18T05:34:03Z | 6 |
| 5 | main | `serve-inkling-base`(라벨 다름 — 같은 노드 · 이 셀 라벨 아님) | 2026-12-18T05:34:03Z | 1회 · 첫 2026-12-18T05:34:04Z | 없음 | `budget_clear` 2026-12-18T05:44:21Z | 0 |
| 6 | main | `serve-inkling-combo` | 2026-12-18T05:44:22Z | 1회 · 첫 2026-12-18T05:44:22Z | 없음 | `budget_clear` 2026-12-18T05:53:34Z | 8 |
| 7 | main | `serve-inkling-combo` | 2026-12-18T06:16:55Z | 1회 · 첫 2026-12-18T06:16:56Z | 없음 | `budget_clear` 2026-12-18T06:37:58Z | 8 |
| 8 | main | `serve-inkling-combo` | 2026-12-18T07:44:56Z | 3회 · 첫 2026-12-18T07:44:57Z | 없음 | `budget_clear` 2026-12-18T09:05:21Z | 9 |
<!-- /FACT:event_attempts -->

> 이 절이 답하는 질문: 이 셀의 형상에 도달하기까지 어떤 벽을, 어떤 순서로, 무엇으로 넘었는가? (계보 전체, 이 셀 1회분이 아니다)

### W1 vision 기동 오류

첫 기동의 vision FlashAttention PTX JIT 오류 이후 CUDA compat 경로와 eager 적재를 함께 사용해 재기동했다. 두 변화의 개별 효과와 기전은 분리되지 않았다. 이후 health와 추론을 확인했다.

> [원문] testlog_26121817_Inkling_단일노드_검증 §Inkling 2 Mini 검증
> - 첫 기동은 vision FlashAttention PTX JIT 오류. 이미지 내 CUDA 13.4 compat/lib.real 경로로 두 헤드 크기 시험 후 eager 적재와 함께 재기동 성공. 원인별 효과는 분리하지 않았다. 모델 변경 없음.

```hint-event
id: W1
kind: wall
증상: 첫 기동 vision FlashAttention PTX JIT 오류
서명: "첫 기동은 vision FlashAttention PTX JIT 오류"
원인: PTX JIT 오류가 관측됐으나 개별 원인 효과는 분리되지 않았다
해소: CUDA compat 경로 시험과 eager 적재를 함께 적용
검증: testlog_26121817_Inkling_단일노드_검증 §Inkling 2 Mini 검증
전이등급: arch-scaled
출처: [testlog_26121817_Inkling_단일노드_검증 §Inkling 2 Mini 검증]
```

## 2.3 기각된 시도 · 반증된 축
> 이 절이 답하는 질문: 무엇을 시도했다가 버렸고, 어떤 축이 반증됐는가?

```hint-event
id: R1
kind: rejected
시도: 별도 DFlash2 추가 가중치를 요구하는 방식
기각사유: 이번 비교 범위에서 추가 가중치를 요구하는 방법을 제외했다. 실행 실패로 판정하지 않았다.
출처: [devlog_26121817_Inkling_최적화 §Inkling 2 Mini 서빙과 최적화]
```

동일 체크포인트를 사용하는 비교에 초점을 맞췄다.

## 2.4 오진과 정정
> 이 절이 답하는 질문: 계보 중 무엇을 잘못 진단했고, 어떻게 정정됐으며, 지금 그 주장의 지위는 무엇인가?

원인별 효과를 분리하지 않은 변화는 개별 처방의 확증이 아니다. 정밀도 검사기의 인식 한계는 Inkling 전용 텐서 대조로 보완했다.

> [원문] devlog_26121817_Inkling_최적화 §Inkling 2 Mini 서빙과 최적화
> 기존 정밀도 검사가 상세 양자화 설명을 인식하지 못해 Inkling 전용 전문가 텐서 대조를 추가했다.

## 2.5 값의 이력
> 이 절이 답하는 질문: 이 셀의 핵심 값들은 어떻게 정해졌고, 그 값의 형상이 버티는 기전은 무엇이며, 어떤 값이 조정된 적 없이 승계됐는가?

초기 계획은 원본 혼합 정밀도와 BF16 KV를 기준으로 삼았다. V1~V10은 이 형상의 선언과 지위를 보여 준다. 값별 독립적 물리 기전과 KV 필요량 산식은 현재 연결된 문서에서 확인하지 못했으므로 재산정한다.

> [원문] plan_26121813_Inkling_단일노드_최적화 §Inkling 2 Mini 단일 GB10 비교
> 기준은 번들 DSpark 7개, 원본 혼합정밀도, BF16 KV와 TP 1, 동시 요청 1.

## 2.6 되풀이하지 말 것
> 이 절이 답하는 질문: 다음 사람이 같은 비용을 치르지 않으려면 무엇을 하지 말아야 하는가?

- W1: compat 경로와 eager 적재를 동시에 바꾼 기록을 어느 한 가지의 확정 효과로 옮기지 않는다.
- R1: 별도 가중치가 필요한 DFlash2 경로는 이번에 평가하지 않았으므로 성공이나 실패로 기록하지 않는다.

## 2.7 열린 물음
> 이 절이 답하는 질문: 아직 설명되지 않았거나 시도되지 않은 것은 무엇인가?

```hint-event
id: Q1
kind: open-question
물음: 첫 기동 오류의 해소에 CUDA compat 경로와 eager 적재가 각각 어떤 기여를 했는가
현재상태: 함께 변경한 뒤 재기동했으며 원인별 효과는 분리하지 않았다.
다음관측: 같은 이미지와 입력에서 두 변수를 각각 분리한 대조
출처: [testlog_26121817_Inkling_단일노드_검증 §Inkling 2 Mini 검증]
```

다른 하드웨어와 새 버전에 대한 패치 필요성은 이 측정으로 판정할 수 없다.
