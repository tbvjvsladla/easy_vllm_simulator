# 02 · 계보 서사. 이 셀의 형상에 도달하기까지

> 사람은 산문을, Agent 는 ` ```hint-event ` 블록을 읽는다(같은 사실의 두 표면). `kind: wall` 블록만 위에서부터 읽으면 넘은 벽의 순서가 나온다.
> `> [원문] <문서 stem> §<절>` 인용은 출처 문서(기계 치환 후)의 글자 그대로다. 해설은 인용 밖에 있다.

<!-- FACT:lineage -->
계보 문서 7건 — 서사는 **이 목록 전체**를 읽고 쓴다(이 셀 1회분이 아니다). 순서 = 계층 → 깊이 → 관련도 → 날짜. 크기(바이트)는 읽기 예산용이다. 원시 증거 후보(엔진 · 빌드 로그)는 발행자 평면 draft `inputs/LINEAGE.full.json` 의 `evidence_candidates` 다(페이로드 `LINEAGE.json` 은 수신자 요약 — plan_26092908 §4.6).

| # | 문서 | 종류 | 날짜 | 깊이 | 크기 | 셀 축 토큰 | 대체됨 |
|---|---|---|---|---|---|---|---|
| 1 | `docs/testlog/testlog_26122216_뮤즈글리머15_B언락.md` | testlog | 26122216 | 0 | 8551 | 15 · 30b · easy-vllm:0.35.0-cu134-x86_64-wheel · glimmer · muse · muse-glimmer-15-30b | — |
| 2 | `docs/plan/plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인.md` | plan | 26122201 | 0 | 11108 | 15 · 30b · glimmer · muse · muse-glimmer-15-30b | — |
| 3 | `docs/devlog/devlog_26122211_뮤즈글리머15_A단계.md` | devlog | 26122211 | 0 | 6772 | 15 · 30b · glimmer · muse · muse-glimmer-15-30b | — |
| 4 | `docs/benchmark/bench_report_26122216_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0.md` | bench_report | 26122216 | 0 | 6309 | 15 · 30b · easy-vllm:0.35.0-cu134-x86_64-wheel · glimmer · muse | — |
| 5 | `docs/testlog/testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선.md` | testlog | 26122211 | 1 | 5924 | 15 · 30b · easy-vllm:0.35.0-cu134-x86_64-wheel · glimmer · muse · muse-glimmer-15-30b | — |
| 6 | `docs/report/perf_26122216_RTX4090_gpu_unlock_서빙_성능비교.md` | report | 26122216 | 1 | 6567 | 15 · 30b · easy-vllm:0.35.0-cu134-x86_64-wheel · glimmer · muse | — |
| 7 | `docs/benchmark/bench_report_26122211_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0.md` | bench_report | 26122211 | 2 | 6310 | 15 · 30b · easy-vllm:0.35.0-cu134-x86_64-wheel · glimmer · muse | — |
<!-- /FACT:lineage -->

## 2.1 출발점
> 이 절이 답하는 질문: 이 계보는 무엇을 목표로, 어떤 조건에서 출발했는가, 첫 plan 은 무엇을 가정했고, 사람은 무엇을 결정했는가?

(1) **목표**: Muse-Glimmer-1.5-30B-NVFP4 를 RTX 4090 한 장에서 vLLM 최신 릴리스로 띄워 최대 성능 설정을 찾는다. 그 설정을 고정한 채 호스트에 gpu-unlock(GeForce 의 FP32 누산 텐서코어 반속 제한 해제)만 켜서 성능과 출력 동일성을 비교한다(A → B → A′ 설계).

> [원문] plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §1. 질문과 목표
> 1. Muse-Glimmer-1.5-30B-NVFP4 를 현재 호스트(origin, unlock 없음)에서 vLLM 최신 릴리즈로 기동하고 최대 성능 설정과 지표를 얻는다.
> 2. 같은 설정을 고정한 채 gpu-unlock 만 켜서 성능 차이를 측정한다.
> 3. unlock 상태에서 출력이 틀어지지 않는지 함께 검증한다.

(2) **HW 출발 조건**: RTX 4090 24564 MiB · 노드당 1장 · 노드 1대 · 전력 상한 450 W · 호스트 RAM 31218 MiB(분리형 GPU · 통합메모리 아님) · 인터커넥트 해당 없음 · 호스트 드라이버 620.70.06 open DKMS · kernel 7.0.0-48 · Secure Boot 켜짐 · 분산 없음(TP=1)(plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §2. 확인한 사실).
(3) **모델 구조**: 체크포인트 리비전 `10be8b0abc62ea899ac715f7d9ad29517b203604`, 크기 17.40 GB(HF API 값 · 파일시스템 du 가 아니다). 계획은 텍스트 417개 층을 NVFP4 156 + W4A16_NVFP4 261 로 셌고, 임베딩과 lm_head 도 4bit 다(plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §2. 확인한 사실). 00 §0.4 의 양자화 표는 비전 타워를 포함한 quantized_layers 전체를 센 것이라 수가 다르다(범위가 다르다). 엔진 실측 가중치 로드는 15.07 GiB 다. 총·활성 파라미터, 층 종류 구성, 네이티브 컨텍스트는 이 계보에 기록되지 않았다.
(4) **stock 에서 예상한 장벽**: v0.35.0 의 `embed_tokens` 가 quant_config 를 받지 않아 4bit 임베딩이 형상 불일치로 막힐 것이다(정적 분석 · 실제 기동 확인 전 · W1). 1.5 지원 업스트림 PR 은 v0.35.0 에 없고 그 PR 의 `muse_glimmer.py` 변경분은 v0.35.0 에 그대로 적용되지 않는다(R5). 호스트 RAM 이 빠듯하다.
(5) **선례와 사람의 결정**: 업스트림 레시피 PR 75957 이 같은 모델을 RTX 4090 1장에서 검증했다(동시성 1 50.7 tok/s · 동시성 16 616.8 tok/s · DFlash-2 121.2/414.6). gpu-unlock 은 RTX 3090 에서 프리필 +25~50%, 4090 에서 원시 mma 2배를 보고했고, 4080 에서 조용한 오답 약 1/6000 보고(#397)도 있었다(plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §3. 외부 참조 수치). 사람은 재빌드 없이 그 PR 의 한 hunk 를 런타임 패치로 얹는 자체이식 경로를 택했다. 포크 핀·공식 이미지는 실패 시 대안으로만 두었다. 커밋은 로컬만 하기로 했다("A단계에 해당하는 모든 작업은 '푸시'없이 '로컬 커밋'으로만", "오케이 작업 진행 커밋은 로컬 커밋만" · plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 머리). B 측정 뒤에는 unlock 을 영구 채택하고 A′ 를 생략했다("A'생략 바로 B에서 나머지 벤치 돌리고 report발행하자").

## 2.2 벽과 해소
> 아래는 블랙박스 원장에서 기계가 묶은 이 셀의 기동 시도다. 서사에 "몇 번 띄웠다" 를 적기 전에 대조한다(행 전문은 01 §1.4).

<!-- FACT:event_attempts -->
**이 셀의 기동 시도**(블랙박스 원장 · 01 §1.4 행 전문)

> **캠페인 경계** 2026-12-22T01:37:22Z(`camp-261222-muse-glimmer-ab` · evidence.event_campaign_boundary): campaigns/camp-261222-muse-glimmer-ab/campaign.yaml declared_utc 2026-12-22T01:37:22Z · 이 발행이 묶인 측정을 서빙한 budget_declare 창 시작 2026-12-22T07:40:50Z → 경계 = 앞선 값 2026-12-22T01:37:22Z(이전 행 = 같은 셀 이름 · 앞선 캠페인)

> **원장 관측 범위**(노드별 첫 행 → 마지막 행 · evidence.event_ledger_spans): main = 2026-12-21T07:30:25Z → 2026-12-22T07:58:24Z(`docs/logs/main/events/2026-12.jsonl` · `docs/logs/main/events/thermal.jsonl` · `docs/logs/main/events/watchdog.jsonl`)

| 시도 | 노드 | label | 선언(UTC) | 갱신(renew) | 사살 · 트립 · 거부 | 닫힘 | 그 밖 행 |
|---|---|---|---|---|---|---|---|
| 1 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T01:47:50Z | 1회 · 첫 2026-12-22T01:47:51Z | 없음 | `budget_clear` 2026-12-22T01:51:35Z | 6 |
| 2 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T01:51:35Z | 1회 · 첫 2026-12-22T01:51:37Z | 없음 | `budget_clear` 2026-12-22T01:54:45Z | 5 |
| 3 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T01:54:46Z | 1회 · 첫 2026-12-22T01:54:47Z | 없음 | `budget_clear` 2026-12-22T01:57:09Z | 5 |
| 4 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T01:57:09Z | 1회 · 첫 2026-12-22T01:57:11Z | 없음 | `budget_clear` 2026-12-22T01:58:37Z | 5 |
| 5 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T01:58:37Z | 1회 · 첫 2026-12-22T01:58:39Z | 없음 | `budget_clear` 2026-12-22T02:00:50Z | 8 |
| 6 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T02:03:02Z | 1회 · 첫 2026-12-22T02:03:03Z | 없음 | `budget_clear` 2026-12-22T02:04:05Z | 7 |
| 7 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T02:04:06Z | 1회 · 첫 2026-12-22T02:04:07Z | 없음 | `budget_clear` 2026-12-22T02:05:44Z | 6 |
| 8 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T02:05:44Z | 17회 · 첫 2026-12-22T02:05:46Z | 없음 | `budget_clear` 2026-12-22T02:38:01Z | 6 |
| 9 | main | `serve-muse-glimmer-15-30b-dflash2`(라벨 다름 — 같은 노드 · 이 셀 라벨 아님) | 2026-12-22T02:38:01Z | 1회 · 첫 2026-12-22T02:38:03Z | 없음 | `budget_clear` 2026-12-22T02:44:48Z | 0 |
| 10 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T02:44:48Z | 1회 · 첫 2026-12-22T02:44:50Z | 없음 | `budget_clear` 2026-12-22T02:47:35Z | 5 |
| 11 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T06:54:55Z | 1회 · 첫 2026-12-22T06:54:57Z | 없음 | `budget_clear` 2026-12-22T07:12:23Z | 6 |
| 12 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T07:12:23Z | 1회 · 첫 2026-12-22T07:12:25Z | 없음 | `budget_clear` 2026-12-22T07:13:39Z | 5 |
| 13 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T07:13:40Z | 1회 · 첫 2026-12-22T07:13:41Z | 없음 | `budget_clear` 2026-12-22T07:15:02Z | 8 |
| 14 | main | `serve-muse-glimmer-15-30b` | 2026-12-22T07:40:50Z | 16회 · 첫 2026-12-22T07:40:52Z | 없음 | `budget_clear` 2026-12-22T07:53:36Z | 14 |
<!-- /FACT:event_attempts -->

> 이 절이 답하는 질문: 이 셀의 형상에 도달하기까지 어떤 벽을, 어떤 순서로, 무엇으로 넘었는가? (계보 전체, 이 셀 1회분이 아니다)

### W1 v0.35.0 의 muse_glimmer 가 4bit 임베딩을 만들지 못한다
계획 단계에서 소스를 읽어, 체크포인트의 `embed_tokens` 가 W4A16_NVFP4 로 패킹돼 있는데 v0.35.0 의 모델 코드가 이 층에 quant_config 를 넘기지 않음을 확인했다. 임베딩 양자화 구현(`ModelOptNvFp4EmbeddingMethod`)은 이미 0.35.0 에 있었으므로, 업스트림 PR 75696 에서 생성자 인자 두 개만 옮기면 된다. 원인은 정적 분석이고 stock 기동 실패는 관측하지 않았다(추론 · 계획이 "실제 기동으로는 아직 확인하지 않았다"고 적었다). 해소는 런타임 패치 `muse-glimmer-15-30b_patch.py` 다. 재빌드 없이 import 시점에 소스를 치환한다. 다른 버전이나 다른 원문이면 import 에서 멈추게 만들어, 조용히 넘어가는 경우를 없앴다. 통과 판정은 엔진 로그의 `[muse_glimmer_patch] applied` 서명과 health 200 + 추론 1회다.

> [원문] plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §v0.35.0 이 그대로는 막힐 것으로 보는 이유
> `muse_glimmer.py` 의 `embed_tokens` 가 `quant_config` 를 받지 않는다. 체크포인트의 임베딩은 4bit 패킹이라 형상이 맞지 않는다.
> 필요한 임베딩 구현(`ModelOptNvFp4EmbeddingMethod`)은 v0.35.0 에 이미 있고, #75696 의 텍스트 쪽 변경은 인자 2개를 넘기는 것이다.

```hint-event
id: W1
kind: wall
증상: v0.35.0 stock 모델 코드가 4bit 패킹 임베딩에 맞는 파라미터를 만들지 않는다(정적 분석 · 기동 실패는 관측 안 함)
서명: "`muse_glimmer.py` 의 `embed_tokens` 가 `quant_config` 를 받지 않는다."
원인: 0.35.0 muse_glimmer 의 embed_tokens 생성자에 quant_config·prefix 인자가 없다(업스트림 PR 75696 이 추가 · 0.35.0 미포함)
해소: 그 한 hunk 를 lazy finder 런타임 패치(muse-glimmer-15-30b_patch.py)로 얹고 arm_patch.sh 로 무장 · 비전 부분은 미이식이라 language-model-only 로 서빙
검증: testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §환경 (엔진 로그에서 적용 확인) · 측정 기동 로그의 [muse_glimmer_patch] applied 서명
전이등급: arch-invariant
출처: [plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §v0.35.0 이 그대로는 막힐 것으로 보는 이유, testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §환경, muse-glimmer-15-30b_patch.py, output/single/benchlog/sweep_muse-glimmer-15-30b/lite_engine_head_muse-glimmer-15-30b.log]
```

### W2 explorer 트라이얼이 런타임 패치를 무장하지 않았다
KV 수렴 트라이얼(`recipe.sh simulate`)은 생성 러너와 달리 `arm_patch.sh` 를 부르지 않았다. 그래서 패치가 필요한 이 셀은 트라이얼 경로에서 패치 없이 떴을 것이다. 배선 누락으로 판단해 트라이얼도 셀의 런타임 패치를 무장하도록 고쳤다(로컬 커밋 `9437d639`). 그 뒤의 두 수렴 런은 모두 converged 다.

```hint-event
id: W2
kind: wall
증상: KV 수렴 트라이얼 경로가 셀의 런타임 패치를 무장하지 않음
서명: "`recipe.sh simulate`가 런타임 패치를 무장하지 않던 배선 누락을 고쳤다"
원인: 트라이얼 실행기가 생성 러너와 달리 arm_patch.sh 를 source 하지 않았다(침묵 누락)
해소: 트라이얼도 셀 런타임 패치를 arm 하도록 배선 수정(로컬 커밋 9437d639)
검증: docs/simlog/2026122202_1_meta-models_Muse-Glimmer-1.5-30B-NVFP4/correction_history.jsonl (converged · 트라이얼 2회)
전이등급: arch-invariant
출처: [devlog_26122211_뮤즈글리머15_A단계 §결정, docs/simlog/2026122202_1_meta-models_Muse-Glimmer-1.5-30B-NVFP4/correction_history.jsonl]
```

### W3 트라이얼의 호스트 메모리 예산 선언
트라이얼 1차는 KV 클램프가 아직 없어 예산을 선언하지 않고 들어갔다. 2차의 선언은 호스트 워치독의 하한 때문에 거부됐다. explorer 경로에는 분리형 GPU 예산이 아직 없다. 정식 서빙은 VRAM 감시를 켜고 진행했다. 이 벽은 우회했지만 해소하지는 않았다(후속으로 남아 있다).

```hint-event
id: W3
kind: wall
증상: explorer 트라이얼 2차의 호스트 예산 선언이 거부됨
서명: "2차 선언은 호스트 워치독 하한 때문에 거부됐다"
원인: explorer 트라이얼 경로에 분리형 GPU(VRAM ≠ 호스트 RAM) 예산 배선이 없다
해소: 정식 서빙은 VRAM 감시를 켜고 진행 · 트라이얼 예산 배선은 미해소(후속)
검증: testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §한계
전이등급: arch-scaled
출처: [testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §한계]
```

### W4 첫 두 스윕이 측정 도구 문제로 멈췄다
첫 스윕은 `--tool guidellm` 을 빠뜨려 중단했다. 둘째는 최신 GuideLLM 0.9.0 의 이미지가 이 노드에 없어 멈췄다. 두 디렉터리는 버리는 이름으로 남겼다. GuideLLM 을 0.8.1 로 고정하고(A·B 의 도구가 같아야 한다) 다시 돌려 완주했다.

```hint-event
id: W4
kind: wall
증상: 표준 부하 스윕 두 번이 측정 전에 중단됨
서명: "첫 스윕은 `--tool guidellm`을 빠뜨려 중단했고, 둘째는 0.9.0 이미지 부재로 멈췄다."
원인: 도구 인자 누락과 GuideLLM 0.9.0 이미지 부재
해소: --tool guidellm 명시 · GuideLLM 0.8.1 고정(A·B 공통)
검증: bench_report_26122211_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0 §측정 구성 (bench_tool guidellm 0.8.1 · 반복 3 완주)
전이등급: arch-invariant
출처: [devlog_26122211_뮤즈글리머15_A단계 §시행착오, bench_report_26122211_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0]
```

### W5 판정 스크립트가 CUSTOM 모델 루트를 해소하지 못했다
`judge_bench.sh` 는 manifest 의 모델 경로가 비어 있는 CUSTOM 루트에서 루프라인 계산에 필요한 모델 경로를 받지 못해 실패했다. 같은 `roofline.sh`·`verdict_rule.sh` 에 `--nas-root` 를 직접 넘겨 판정했다. A·B 두 번 똑같이 재현됐고, 하네스 결함으로 남았다.

```hint-event
id: W5
kind: wall
증상: 벤치 판정 단계가 CUSTOM 모델 루트에서 실패
서명: "`judge_bench.sh`가 CUSTOM 모델 루트를 해소하지 못해 같은 `roofline.sh`·`verdict_rule.sh`에 `--nas-root`를 직접 넘겨 실행했다."
원인: judge_bench.sh 가 manifest 모델 경로 비어 있음(CUSTOM 루트)을 해소하지 못함(하네스 결함)
해소: roofline.sh --nas-root 와 verdict_rule.sh 를 직접 실행(A·B 같은 절차) · 스크립트 수정은 후속
검증: bench_report_26122216_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0 §판정 (verdict PASS · floor 43.09)
전이등급: arch-invariant
출처: [testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §full 벤치, testlog_26122216_뮤즈글리머15_B언락 §C1 full 벤치, bench_report_26122216_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0]
```

### W6 gpu-unlock 설치 경로
B 팔의 호스트 상태를 만들려면 비공식 커널 모듈을 설치해야 했다. 공식 `make install` 은 NVIDIA 저장소의 dkms 3.4.5 로 시스템 dkms 를 올리므로 쓰지 않았다. Makefile 개별 타깃과 기존 dkms 경로로 바꿨고, 사람이 수행지시서로 설치·서명 확인·부팅 인자 반영·냉부팅을 했다. 통과는 커널 로그의 해제 서명과 원시 mma 의 FP32 누산 2.0배로 판정했다.

```hint-event
id: W6
kind: wall
증상: gpu-unlock 공식 설치 경로가 시스템 dkms 를 교체함
서명: "공식 `make install`은 NVIDIA 저장소의 dkms 3.4.5로 시스템 dkms를 올리므로 쓰지 않고"
원인: 업스트림 설치 타깃이 외부 저장소의 dkms 로 시스템 패키지를 올린다
해소: Makefile 개별 타깃 + 기존 dkms 경로 · Secure Boot MOK 서명 확인 · 부팅 인자 gpu_unlock.targets · 냉부팅(사람 수행)
검증: testlog_26122216_뮤즈글리머15_B언락 §원시 연산 (mma f32 누산 179.4 → 351.5~359.1)
전이등급: arch-locked
출처: [devlog_26122211_뮤즈글리머15_A단계 §추가 (2026-12-22 12시 KST), testlog_26122216_뮤즈글리머15_B언락 §원시 연산]
```

### W7 B 의 첫 greedy 비교가 요청 0건으로 끝났다
B 의 cold greedy 비교 첫 실행은 데이터 디렉터리를 `scripts/` 밖에 복사해서 요청이 0건이었다. 서버가 cold 인 채로(`prompt_tokens_total 0`) 경로를 고쳐 다시 돌렸으므로, cold 대 cold 비교의 조건은 지켜졌다.

```hint-event
id: W7
kind: wall
증상: 출력 동일성 비교 스크립트가 요청 0건으로 끝남
서명: "첫 greedy 실행은 데이터 디렉터리를 `scripts/` 밖에 복사해 요청 0건으로 끝났다."
원인: 측정 스크립트가 scripts/ 아래 상대 경로의 데이터만 읽는다
해소: 데이터를 scripts/data 로 옮기고 서버 cold 상태(prompt_tokens_total 0)에서 재실행
검증: testlog_26122216_뮤즈글리머15_B언락 §H4 정확성 (cold 5개 실행 비트 동일)
전이등급: arch-invariant
출처: [testlog_26122216_뮤즈글리머15_B언락 §시행착오]
```

## 2.3 기각된 시도 · 반증된 축
> 이 절이 답하는 질문: 무엇을 시도했다가 버렸고, 어떤 축이 반증됐는가?

```hint-event
id: R1
kind: rejected
시도: attention 백엔드 엔진 기본값 FLASH_ATTN(짧은 1회 측정)
기각사유: 디코드 동시 1 52.1 · 동시 16 출력 489 로 TRITON_ATTN(54.8 · 533)보다 느림 · 프리필 8K 는 2981 대 2871 로 Flash 가 약 4% 빠름
재개조건: 프리필이 중요한 용도
출처: [testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §튜닝]
```

```hint-event
id: R2
kind: rejected
시도: 슬라이딩 층=Triton · 전체 층=Flash 층별 혼합 백엔드
기각사유: 54.0 · 531 로 Triton 단일과 차이가 없어 단순한 쪽을 골랐다
출처: [testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §튜닝, devlog_26122211_뮤즈글리머15_A단계 §결정]
```

```hint-event
id: R3
kind: rejected
시도: 층별 혼합 + 배치 토큰 8192
기각사유: VRAM 이 1.4 GiB 더 들고 디코드·부하는 측정하지 않았다 · 배치 토큰은 기본값 유지
출처: [testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §튜닝, devlog_26122211_뮤즈글리머15_A단계 §결정]
```

```hint-event
id: R4
kind: rejected
시도: 최신 GuideLLM 0.9.0 으로 표준 스윕
기각사유: 이 노드에 0.9.0 이미지가 없어 스윕이 멈췄고 A·B 의 도구가 같아야 해 0.8.1 로 고정
재개조건: 0.9.0 이미지를 받고 A·B 를 같은 도구로 다시 잴 때
출처: [devlog_26122211_뮤즈글리머15_A단계 §결정, devlog_26122211_뮤즈글리머15_A단계 §시행착오]
```

```hint-event
id: R5
kind: rejected
시도: 업스트림 PR 75696 의 muse_glimmer.py 변경분 전체를 v0.35.0 에 git apply
기각사유: git apply --check 실패 · 텍스트 경로에 필요한 것은 인자 2개라 그 한 hunk 만 런타임 패치로 이식
재개조건: 이 PR 이 포함된 릴리스로 올릴 때(패치 자체가 불필요)
출처: [plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §v0.35.0 이 그대로는 막힐 것으로 보는 이유]
```

```hint-event
id: R6
kind: rejected
시도: 표준 GuideLLM 스윕을 unlock 비교의 주 지표로 쓰기
기각사유: 같은 프롬프트 집합을 반복해 prefix cache 적중이 98% 라 프리필 차이를 숨긴다 · 매 요청 새 프롬프트(적중 0) 측정으로 주 지표를 옮김
출처: [devlog_26122211_뮤즈글리머15_A단계 §결정, testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §full 벤치]
```

이 셀의 형상을 좁힌 것은 세 가지다. attention 백엔드는 디코드·부하 기준으로 Triton 단일로 좁혔다(R1~R3). 측정 도구는 A·B 동일성 때문에 GuideLLM 0.8.1 로 고정했다(R4). 업스트림 변경은 전부가 아니라 텍스트 경로의 한 hunk 만 옮겼다(R5). 비교 기준을 표준 스윕에서 새 프롬프트 측정으로 바꾼 것(R6)은 이 태그의 03 수치를 읽을 때도 중요하다. 03 은 표준 스윕이다.

## 2.4 오진과 정정
> 이 절이 답하는 질문: 계보 중 무엇을 잘못 진단했고, 어떻게 정정됐으며, 지금 그 주장의 지위는 무엇인가?

```hint-event
id: M1
kind: misdiagnosis
증상: 표준 스윕 동시성 1 의 반복 재현 밴드가 6.83%(A) · 5.26%(B)로 나머지 레벨(0.54% 이하)보다 크게 기록됨
서명: "50.84 / 54.48 / 54.48 | 6.83"
원인: 벤치 리포트가 반복 run 사이의 차이를 측정 분산(재현 밴드)으로 집계했으나 첫 run 만 새 프롬프트였다
해소: 동시성 1 의 1회차만 prefix cache 적중 10.9% 이고 나머지 run 은 98% 라 밴드는 분산이 아니라 캐시 유무 차이다 · 이 스윕에는 프리필이 거의 없다
검증: testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §full 벤치 · testlog_26122216_뮤즈글리머15_B언락 §C1 full 벤치
전이등급: judgment
현재지위: 반증
출처: [bench_report_26122211_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0 §반복 축, testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §full 벤치, testlog_26122216_뮤즈글리머15_B언락 §C1 full 벤치]
```

벤치 리포트의 반복 축 표는 동시성 1 의 밴드를 측정 분산으로 적는다(A 6.83 · B 5.26). 판정 문서는 이것이 캐시 유무 차이라고 정정했다. 대표 run(첫 완주 run)이 판정점이므로, 03 의 동시성 1 값은 새 프롬프트 run 의 값이고 나머지 run 의 54.7 내외는 캐시 적중 run 이다.

> [원문] testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §full 벤치
> **주의**: 동시성 1의 1회차만 새 프롬프트(적중 10.9%)이고 나머지 14회는 prefix cache 적중률 98%다. 같은 프롬프트 집합을 반복하기 때문이다. 따라서 이 표에는 프리필이 거의 없고, 1회차의 "6.8% 밴드"도 분산이 아니라 캐시 유무 차이다. unlock 비교에는 위의 새 프롬프트 표를 쓴다.

```hint-event
id: M2
kind: misdiagnosis
증상: TRITON_ATTN 튜닝 측정에서 동시 16 출력이 762 로 기록됨
서명: "Triton 동시 16의 첫 수치(762)가 캐시로 부풀었다"
원인: 시간 초과로 끊긴 클라이언트가 컨테이너 안에서 계속 돌아 다음 측정이 캐시 적중을 받았다
해소: 그 값을 버리고 새 시드로 다시 재 533 을 채택(V5 의 근거)
검증: testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §튜닝 (TRITON_ATTN 533)
전이등급: judgment
현재지위: 반증
출처: [devlog_26122211_뮤즈글리머15_A단계 §시행착오, testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §튜닝]
```

```hint-event
id: M3
kind: misdiagnosis
증상: 커널 로그에 XID 표기가 보여 GPU Xid 오류로 읽힐 수 있었다
서명: "GPU Xid 0건(커널 로그의 `XID 688`은 r8169 랜 칩 번호다)"
원인: 커널 로그의 XID 문자열이 NVRM Xid 가 아니라 랜 칩(r8169) 드라이버의 칩 번호였다
해소: GPU Xid 는 0건 · 출력 동일성 판정은 NVRM Xid 와 엔진 로그 오류로 본다
검증: testlog_26122216_뮤즈글리머15_B언락 §H4 정확성 (NVRM Xid 0)
전이등급: judgment
현재지위: 반증
출처: [testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §정확성 기준, testlog_26122216_뮤즈글리머15_B언락 §H4 정확성]
```

교정 묶음(항목 id 가 붙은 교정 목록)은 이 계보 7건에 없다(7건 모두 훑음). M1 은 이 태그의 03 판정점 값을 읽는 방법을 바꾼다. M2 는 V5(attention 백엔드 채택)의 근거 수치를 762 에서 533 으로 바꿨다.

## 2.5 값의 이력
> 이 절이 답하는 질문: 이 셀의 핵심 값들은 어떻게 정해졌고, 그 값의 형상이 버티는 기전은 무엇이며, 어떤 값이 조정된 적 없이 승계됐는가?

**`kv-cache-memory-bytes`(V4)**: 처음 값은 없었다(트라이얼 1차는 클램프 없이 측정). explorer 가 측정 트라이얼에서 엔진이 보고한 KV 토큰 수로 토큰당 KV 바이트를 얻어 131072 토큰 필요량(required)을 산정했다. 가중치·overhead 는 상한 max_safe 만 정하며 여기서는 묶이지 않았다. 기본 attention 백엔드 런에서는 3166900759, TRITON_ATTN 을 고정한 런에서는 3227807269 로 수렴했다. 설정값은 필요량 그대로다(배수 1.0 · max_safe 6183249668 보다 작다). 엔진은 이 클램프를 212,270 토큰 · 131,072 토큰 요청 기준 1.62배로 보고한다. 산정 필요량보다 엔진 토큰 수가 큰 이유는 계보에 설명이 없다(Q3).

> [원문] docs/simlog/2026122202_1_meta-models_Muse-Glimmer-1.5-30B-NVFP4/correction_history.jsonl §L1-1
> {"trial_number": 1, "failure_class": "measure", "adjust_target": "kv_cache_memory_bytes", "note": "측정 트라이얼 통과 → (max-num-seqs 산출) → 절대 KV 클램프 산정 후 검증 트라이얼.", "before": {"kv_cache_memory_bytes": null, "batch": null}, "after": {"kv_cache_memory_bytes": 3227807269, "batch": 16}, "after_note": "kv=min(required=3227807269, max_safe=6183249668)=3227807269. (max(max_model_len=131072, L=2048×batch=16)=131072 tokens)"}

**`max-num-seqs`(V3) · `max-model-len`(V2) · `gpu-memory-utilization`(V1)**: 계획의 C1 형상(텍스트 전용 · BF16 KV · `--max-num-seqs 16` · 투기 디코딩 없음)과 셀 선언(target_gmu 0.95 · 대표 요청 2048 토큰)에서 왔다. 스윕은 계획하지 않았고 시도 0 이라 승계값이다. 계획은 A 에서만 튜닝하고(attention backend · 배치 토큰 · KV 클램프) 그 뒤 고정한다고 적었다. unlock 상태의 최적점이 다를 수 있다는 점은 한계로 남는다(plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §5. 실험 설계).

**`attention-backend`(V5)**: 처음은 엔진 기본(FLASH_ATTN)이었고, 디코드·부하 비교로 TRITON_ATTN 이 됐다(M2 정정 뒤 533).

**graph/eager**: `enforce-eager` 를 설정하지 않아 엔진 기본(CUDA graph)이다. eager 와의 비교나 캡처 스파이크 측정은 이 계보에 없다.

**호스트 메모리 예산**: 계획 산식을 그대로 옮긴다. 원장 선언은 floor 23026 MiB · overhead 8192 MiB 였다(01 §1.4).

> [원문] plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §9. 위험
> 7. **시스템 RAM**: 가중치 16596 MiB + 기동 여유 8192 MiB + 밴드 4096 MiB = 28884 MiB 로 전체 31218 MiB 안이지만 빠듯하다. 8192 는 어제의 가설값이며 기동 전 RAM 게이트가 중재한다.

**판정 산정에 손으로 승계된 입력**: 루브릭 primary 50.7 t/s 는 외부 레퍼런스(업스트림 레시피 PR 75957 · 같은 모델 · RTX 4090 · stock)에서 왔다. spec 이 꺼져 있어 acceptance length 는 1.0 선언값이다(03 §3.1).

**이 형상이 버티는 기전 대 다른 형상**
- KV 클램프 3166900759 → 3227807269 — attention 백엔드(기본 FLASH_ATTN → TRITON_ATTN) 하나가 다르다 — 두 측정 트라이얼의 가중치 15.07 · non-KV overhead 1.96 · CUDA graph 0.93 GiB 와 KV 풀 6.29 GiB 는 같고, 같은 KV 풀에 엔진이 보고한 토큰 수가 285119(FLASH) 대 279739(TRITON)로 달라 토큰당 KV 바이트가 달라졌다 — 그 차이로 131072 토큰 필요량(클램프)이 달라졌다 — 확정(관측 · 백엔드가 토큰당 바이트를 바꾸는 기전은 미결) — docs/simlog/2026122201_1_meta-models_Muse-Glimmer-1.5-30B-NVFP4/trial01_profile.json · docs/simlog/2026122202_1_meta-models_Muse-Glimmer-1.5-30B-NVFP4/trial01_profile.json — docs/simlog/2026122201_1_meta-models_Muse-Glimmer-1.5-30B-NVFP4/correction_history.jsonl · docs/simlog/2026122202_1_meta-models_Muse-Glimmer-1.5-30B-NVFP4/correction_history.jsonl.
- unlock 켬 대 끔 — 호스트 커널 모듈·부팅 인자만 다르고 노브는 바이트 동일 — FP32 누산 mma 처리율이 2배가 되어(확정) 연산 지배인 새 프롬프트 프리필이 오르고(확정) 대역폭 지배인 동시성 1 디코드는 그대로다(확정). 고동시성 이득이 배치 안 프리필·연산 비중 때문이라는 설명은 분리 실험이 없다 — 프리필·디코드 확정 · 고동시성 기전은 가설(미검증) — testlog_26122216_뮤즈글리머15_B언락 §C1 부하 · testlog_26122216_뮤즈글리머15_B언락 §원시 연산.
- 긴 입력에서 이득이 줄어드는 것(2K +32.8% → 128K +19.3%) — 같은 형상 · 입력 길이만 다르다 — 어텐션 비중이 커지기 때문이라고 판정 문서가 추정했다 — 미결(추정 · 미검증) — testlog_26122216_뮤즈글리머15_B언락 §C1 프리필.

## 2.6 되풀이하지 말 것
> 이 절이 답하는 질문: 다음 사람이 같은 비용을 치르지 않으려면 무엇을 하지 말아야 하는가?

- 표준 GuideLLM 스윕 수치로 프리필 개선을 판정하지 말 것 — R6 · M1 — 매 요청 새 프롬프트(prefix cache 적중 0)로 프리필을 따로 잰다.
- 동시성 1 의 반복 밴드를 측정 분산으로 읽지 말 것 — M1 — 레벨별 prefix cache 적중률(`prefix_cache_*.json`)을 함께 본다.
- 출력 동일성을 cold 대 warm 으로 비교하지 말 것 — testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §정확성 기준(cold 대 warm 14/15 · 캐시 경로 차이) — 서버 재시작을 사이에 둔 cold 대 cold 로 비교한다.
- 끊긴 벤치 클라이언트를 두고 다음 측정을 시작하지 말 것 — M2 — 컨테이너 안 클라이언트 프로세스를 확인하고 새 시드로 다시 잰다.
- 런타임 패치를 다른 vLLM 버전에 그대로 얹지 말 것 — W1 · `muse-glimmer-15-30b_patch.py` — 목표 버전 원문에서 생성자 인자를 확인하고, 이미 들어 있으면 패치를 뺀다.
- 패치 무장 서명 없이 기동 성공을 판정하지 말 것 — W2 — `[arm_patch] runtime patch armed` 와 `[muse_glimmer_patch] applied` 두 줄을 확인한다.
- `kv-cache-memory-bytes` 를 다른 카드·백엔드로 그대로 옮기지 말 것 — V4 — explorer 트라이얼로 다시 수렴한다.
- 엔진 기동 배너의 0.35.0 을 빌드 입력으로 착각하지 말 것 — 00 §0.4 (2) — 릴리스 태그 `v0.35.0` 또는 40자 SHA 로 재현한다.
- 이 태그의 수치를 순정 GeForce 기대값으로 쓰지 말 것 — W6 · testlog_26122216_뮤즈글리머15_B언락 §원시 연산 — 호스트 gpu-unlock 상태를 먼저 확인하고 A 기준선과 갈라 본다.
- GuideLLM 버전을 비교 쌍 사이에 바꾸지 말 것 — R4 · W4 — 도구와 버전을 고정한다.
- 예산 선언 없이 트라이얼에 들어가지 말 것 — W3 — VRAM 감시를 켜고, 분리형 GPU 예산 배선이 생기면 그것으로 선언한다.

## 2.7 열린 물음
> 이 절이 답하는 질문: 아직 설명되지 않았거나 시도되지 않은 것은 무엇인가?

```hint-event
id: Q1
kind: open-question
물음: 순정(unlock 없음) 상태로 되돌렸을 때 이 셀의 수치가 A 기준선으로 돌아오는가(A′ 팔)
현재상태: 사람 결정으로 A′ 를 생략했다(unlock 영구 채택) · 드리프트는 unlock 무관 경로(FP16 누산 mma 357.7 → 358.3 · 동시 1 디코드 54.5 → 54.8 · 전력 411 → 406 W)가 같다는 내부 대조로 대신했다 · 원복 경로는 실행 검증 ✗
다음관측: 부팅 인자를 제거한 냉부팅 뒤 mma f32 ≈ 179 확인과 같은 순서의 측정
출처: [testlog_26122216_뮤즈글리머15_B언락 §A′ 생략, plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §5. 실험 설계]
```

```hint-event
id: Q2
kind: open-question
물음: 벤치 리포트 루프라인의 expected_achievable(루프라인×MBU) 20.27 t/s 가 측정 51.9 t/s 보다 훨씬 낮은 이유
현재상태: R_fp 57.93 t/s(100% MBU) 상한 안이라 측정이 물리상한을 넘지는 않았다 · expected_achievable 계수의 출처는 계보에 설명이 없다
다음관측: roofline.sh 의 MBU 계수 산정 입력 확인
출처: [bench_report_26122216_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0 §루프라인 컨텍스트, bench_report_26122211_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0 §루프라인 컨텍스트]
```

```hint-event
id: Q3
kind: open-question
물음: explorer 가 131072 토큰 필요량으로 잡은 KV 클램프를 엔진이 212,270 토큰으로 보고하는 이유
현재상태: 클램프 3227807269 = required(131072 토큰 기준) · 엔진 GPU KV cache size 212,270 tokens · 1.62x · 차이의 기전(층 종류별 KV 소비 등)은 계보에 없다
다음관측: 모델 config 의 층 종류 구성과 엔진의 토큰당 KV 바이트 산정 대조
출처: [docs/simlog/2026122202_1_meta-models_Muse-Glimmer-1.5-30B-NVFP4/correction_history.jsonl, output/single/benchlog/sweep_muse-glimmer-15-30b/lite_engine_head_muse-glimmer-15-30b.log]
```

```hint-event
id: Q4
kind: open-question
물음: 상위 vLLM 릴리스에서 런타임 패치가 불필요해지는가
현재상태: 업스트림 PR 75696 은 2026-12-21 머지(db427dc2) · 계획 시점 v0.35.0 과 v0.36.0rc1 에는 없음 · 그 뒤 릴리스는 확인하지 않았다
다음관측: 목표 릴리스 muse_glimmer.py 의 embed_tokens 생성자에 quant_config 인자가 있는지
출처: [plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §2. 확인한 사실]
```

```hint-event
id: Q5
kind: open-question
물음: 긴 입력에서 unlock 이득이 줄어드는 원인과 unlock 상태의 최적 설정
현재상태: 프리필 2K +32.8% · 8K +31.2% · 32K +27.6% · 128K +19.3%(1회) · 어텐션 비중 추정은 미검증 · 튜닝은 A 에서만 했고 B 에서는 다시 하지 않았다
다음관측: B 상태에서 FLASH_ATTN 대 TRITON_ATTN 프리필 재비교 · 128K 반복 3회
출처: [testlog_26122216_뮤즈글리머15_B언락 §C1 프리필, plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §5. 실험 설계]
```

```hint-event
id: Q6
kind: open-question
물음: 호스트 상주 예산 8192 MiB 의 실제 필요량
현재상태: 계획 산식의 기동 여유 8192 는 가설값 · 기동 뒤 lite 측정 시점 호스트 RAM 점유는 5.6 GiB(18%)(기동 피크 아님)
다음관측: 기동 피크 RSS 실측
출처: [testlog_26122216_뮤즈글리머15_B언락 §한계, bench_report_26122216_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0 §lite 지표]
```

현행 측정 등급은 03 §3.5 사실 블록대로 full 정의를 충족한다(반복 3 · GuideLLM). 그래서 측정 등급은 열린 물음이 아니다. 단일 노드라 멀티노드 ABI 축은 해당 없다.
