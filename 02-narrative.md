# 02 · 계보 서사. 이 셀의 형상에 도달하기까지

> 사람은 산문을, Agent 는 ` ```hint-event ` 블록을 읽는다(같은 사실의 두 표면). `kind: wall` 블록만 위에서부터 읽으면 넘은 벽의 순서가 나온다.
> `> [원문] <문서 stem> §<절>` 인용은 출처 문서(기계 치환 후)의 글자 그대로다. 해설은 인용 밖에 있다.

<!-- FACT:lineage -->
계보 문서 13건 — 서사는 **이 목록 전체**를 읽고 쓴다(이 셀 1회분이 아니다). 순서 = 계층 → 깊이 → 관련도 → 날짜. 크기(바이트)는 읽기 예산용이다. 원시 증거 후보(엔진 · 빌드 로그)는 발행자 평면 draft `inputs/LINEAGE.full.json` 의 `evidence_candidates` 다(페이로드 `LINEAGE.json` 은 수신자 요약 — plan_26092908 §4.6).

| # | 문서 | 종류 | 날짜 | 깊이 | 크기 | 셀 축 토큰 | 대체됨 |
|---|---|---|---|---|---|---|---|
| 1 | `docs/testlog/testlog_26122223_뮤즈글리머15_1M_SD_탐색.md` | testlog | 26122223 | 0 | 7756 | 15 · 30b · dflash2 · easy-vllm:0.35.0-cu134-x86_64-wheel · glimmer · len1048576 · muse · muse-glimmer-15-30b-len1048576-dflash2 | — |
| 2 | `docs/devlog/devlog_26122223_뮤즈글리머15_1M_SD_탐색.md` | devlog | 26122223 | 0 | 2367 | 15 · 30b · dflash2 · glimmer · len1048576 · muse · muse-glimmer-15-30b-len1048576-dflash2 | — |
| 3 | `docs/plan/plan_26122221_뮤즈글리머15_최대컨텍스트_서빙.md` | plan | 26122221 | 0 | 1801 | 15 · 30b · easy-vllm:0.35.0-cu134-x86_64-wheel · glimmer · len1048576 · muse | — |
| 4 | `docs/plan/plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인.md` | plan | 26122201 | 0 | 11108 | 15 · 30b · dflash2 · glimmer · muse | — |
| 5 | `docs/testlog/testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선.md` | testlog | 26122211 | 0 | 5924 | 15 · 30b · easy-vllm:0.35.0-cu134-x86_64-wheel · glimmer · muse | — |
| 6 | `docs/testlog/testlog_26122216_뮤즈글리머15_B언락.md` | testlog | 26122216 | 0 | 8551 | 15 · 30b · easy-vllm:0.35.0-cu134-x86_64-wheel · glimmer · muse | — |
| 7 | `docs/benchmark/bench_report_26122222_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0.md` | bench_report | 26122222 | 0 | 6155 | 15 · 30b · easy-vllm:0.35.0-cu134-x86_64-wheel · glimmer · muse | — |
| 8 | `docs/benchmark/bench_report_26122223_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0.md` | bench_report | 26122223 | 0 | 6151 | 15 · 30b · easy-vllm:0.35.0-cu134-x86_64-wheel · glimmer · muse | — |
| 9 | `docs/devlog/devlog_26122211_뮤즈글리머15_A단계.md` | devlog | 26122211 | 0 | 6772 | 15 · 30b · glimmer · muse | — |
| 10 | `docs/plan/plan_26122221_44_00_뮤즈글리머15_1M_SD_디코딩_탐색.md` | plan | 26122221 | 0 | 3525 | 15 · 30b · glimmer · muse | — |
| 11 | `docs/benchmark/bench_report_26122211_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0.md` | bench_report | 26122211 | 1 | 6310 | 15 · 30b · easy-vllm:0.35.0-cu134-x86_64-wheel · glimmer · muse | — |
| 12 | `docs/benchmark/bench_report_26122216_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0.md` | bench_report | 26122216 | 1 | 6309 | 15 · 30b · easy-vllm:0.35.0-cu134-x86_64-wheel · glimmer · muse | — |
| 13 | `docs/report/perf_26122216_RTX4090_gpu_unlock_서빙_성능비교.md` | report | 26122216 | 1 | 6567 | 15 · 30b · easy-vllm:0.35.0-cu134-x86_64-wheel · glimmer · muse | — |
<!-- /FACT:lineage -->

## 2.1 출발점
> 이 절이 답하는 질문: 이 계보는 무엇을 목표로, 어떤 조건에서 출발했는가, 첫 plan 은 무엇을 가정했고, 사람은 무엇을 결정했는가?

(1) **목표**: Muse-Glimmer-1.5-30B-NVFP4 를 RTX 4090 한 장에서 모델이 지원하는 최대 컨텍스트로 띄우고, 같은 구성에 `-assistant` 드래프터(DFlash-2)의 투기 디코딩을 얹어 디코딩이 가장 빠른 레시피를 찾는다. 두 조건을 **함께** 만족해야 한다는 것이 이 탐색의 제약이다. 같은 날 앞서 131K 컨텍스트로 두 셀(투기 디코딩 없음 · DFlash-2)을 쟀고, 이 탐색은 그 이미지와 호스트를 그대로 쓴다.

> [원문] plan_26122221_44_00_뮤즈글리머15_1M_SD_디코딩_탐색 §합격 기준
> 1. `max-model-len 1048576` + DFlash-2 로 기동하고, 긴 입력에서 OOM·엔진 오류 0.
> 2. 긴 입력 문장 회수와 GSM8K 200문항이 기존(195/200) 대비 반복 오차 안.
> 3. 선정 = 1·2 를 통과한 케이스 중 동시성 1 디코딩 tok/s 최대. 긴 컨텍스트에서의 디코딩도 함께 적는다.

(2) **HW 출발 조건**: RTX 4090 24564 MiB · 노드당 1장 · 노드 1대 · 전력 상한 450 W · 호스트 RAM 31218 MiB(분리형 GPU · 통합메모리 아님) · 인터커넥트 해당 없음 · 호스트 드라이버 620.70.06 · kernel 7.0.0-48 · 분산 없음(TP=1)(plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §2. 확인한 사실). 호스트에는 gpu-unlock 이 켜져 있다(testlog_26122216_뮤즈글리머15_B언락 §환경).
(3) **모델 구조**: 체크포인트 리비전 `10be8b0abc62ea899ac715f7d9ad29517b203604`, 드래프터 리비전 `29586efd3008f8df8f0c6fd573ec283e3cd85e43`(testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §환경). 체크포인트 크기 17.40 GB 는 HF API 값이다(파일시스템 du 가 아니다 · plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §2. 확인한 사실). 모델 한도는 1,048,576 토큰이고, 52층 중 전체 어텐션이 13층, 슬라이딩(창 2048)이 39층, KV 헤드는 2개다(plan_26122221_뮤즈글리머15_최대컨텍스트_서빙 §사실). 모델 카드는 전역 13층 KV 를 NVFP4, 로컬 39층을 BF16 으로 두고 학습했다고 적는다(plan_26122221_44_00_뮤즈글리머15_1M_SD_디코딩_탐색 §근거). 최종 기동의 엔진 실측 로드는 드래프터를 포함해 16.88 GiB 다(`docs/simlog/26122223_뮤즈글리머15_1M_SD_탐색/engine/engine_final_len1048576-dflash2.log` L104). 총·활성 파라미터 수는 이 계보에 기록되지 않았다.
(4) **출발할 때 예상한 장벽**: 1M 의 KV 는 bf16 으로 계산하면 24 GiB 카드에 담기지 않아 4비트 KV 가 필요하다. 4090 에서 NVFP4 KV 를 읽는 경로(FA2)는 vLLM 0.35.0 소스에 있지만 이 노드에서 실행해 본 적이 없었다. FA2 는 슬라이딩 층에서 느리다는 보고(vllm#75819)가 있어 슬라이딩은 Triton 으로 둔다. 타깃의 NVFP4 KV dtype 이 드래프터로 새는 문제(vllm#72096)는 드래프터 dtype 을 명시해 피한다(plan_26122221_44_00_뮤즈글리머15_1M_SD_디코딩_탐색 §근거). 임베딩 벽(W1)은 131K 셀에서 이미 넘었다.
(5) **선례와 사람의 결정**: 업스트림 레시피(vllm#75957)는 4090 에서 512K 를 FP8 KV 로, 투기 디코딩 없이만 검증했고 1M + 투기 디코딩 기록은 찾지 못했다(plan_26122221_44_00_뮤즈글리머15_1M_SD_디코딩_탐색 §근거). 사람은 최대 컨텍스트와 투기 디코딩을 함께 만족하는 탐색, 외부자료 검색과 패치 작성, 살아남은 케이스마다 full bench, 가장 좋은 케이스로 서빙 유지를 지시했다. 루브릭 권한은 문턱이 없는 `explore` 다.

## 2.2 벽과 해소
> 아래는 블랙박스 원장에서 기계가 묶은 이 셀의 기동 시도다. 서사에 "몇 번 띄웠다" 를 적기 전에 대조한다(행 전문은 01 §1.4).

<!-- FACT:event_attempts -->
**이 셀의 기동 시도**(블랙박스 원장 · 01 §1.4 행 전문)

> **캠페인 경계 미관측** — 재생 모드(캠페인 camp-261222-muse-glimmer-ab 보존 · 이 셀은 그 캠페인에 미등록) — 캠페인 선언을 관측하지 못한다 · 경계 미관측 — 라벨(셀 이름)로 묶은 행 전부를 이 셀의 행으로 센다(같은 셀 이름의 앞선 캠페인 행이 섞였을 수 있다)

> **원장 관측 범위**(노드별 첫 행 → 마지막 행 · evidence.event_ledger_spans): main = 2026-12-21T07:30:25Z → 2026-12-22T15:21:12Z(`docs/logs/main/events/2026-12.jsonl` · `docs/logs/main/events/thermal.jsonl` · `docs/logs/main/events/watchdog.jsonl`)

| 시도 | 노드 | label | 선언(UTC) | 갱신(renew) | 사살 · 트립 · 거부 | 닫힘 | 그 밖 행 |
|---|---|---|---|---|---|---|---|
| 1 | main | `serve-muse-glimmer-15-30b-x-pb`(라벨 다름 — 같은 노드 · 이 셀 라벨 아님) | 2026-12-22T13:47:01Z | 1회 · 첫 2026-12-22T13:47:02Z | 없음 | `budget_clear` 2026-12-22T13:51:10Z | 0 |
| 2 | main | `serve-muse-glimmer-15-30b-len1048576-dflash2` | 2026-12-22T13:51:10Z | 13회 · 첫 2026-12-22T13:51:12Z | 없음 | —(닫힘 행 없음) | 14 |
<!-- /FACT:event_attempts -->

> 이 절이 답하는 질문: 이 셀의 형상에 도달하기까지 어떤 벽을, 어떤 순서로, 무엇으로 넘었는가? (계보 전체, 이 셀 1회분이 아니다)

### W1 v0.35.0 의 muse_glimmer 가 4bit 임베딩을 만들지 못한다
체크포인트의 `embed_tokens` 는 W4A16_NVFP4 로 패킹돼 있는데 v0.35.0 의 모델 코드가 이 층에 quant_config 를 넘기지 않는다. 131K 셀의 계획 단계에서 소스를 읽어 확인했고, stock 기동 실패는 관측하지 않았다(정적 분석). 업스트림 PR 75696 에서 생성자 인자 두 개만 옮긴 런타임 패치로 넘었다. 임베딩 양자화 구현은 0.35.0 에 이미 있어 인자만 넘기면 된다. 이 셀도 같은 hunk 를 쓴다. 통과 판정은 엔진 로그의 `applied: embed_tokens quant_config` 서명과 health 200 + 추론 1회다.

> [원문] plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §v0.35.0 이 그대로는 막힐 것으로 보는 이유
> `muse_glimmer.py` 의 `embed_tokens` 가 `quant_config` 를 받지 않는다. 체크포인트의 임베딩은 4bit 패킹이라 형상이 맞지 않는다.

```hint-event
id: W1
kind: wall
증상: v0.35.0 stock 모델 코드가 4bit 패킹 임베딩에 맞는 파라미터를 만들지 않는다(정적 분석 · 기동 실패는 관측 안 함)
서명: "`muse_glimmer.py` 의 `embed_tokens` 가 `quant_config` 를 받지 않는다."
원인: 0.35.0 muse_glimmer 의 embed_tokens 생성자에 quant_config·prefix 인자가 없다(업스트림 PR 75696 이 추가 · 0.35.0 미포함)
해소: 그 한 hunk 를 lazy finder 런타임 패치로 얹고 arm_patch.sh 로 무장 · 비전 부분은 미이식이라 language-model-only 로 서빙
검증: 최종 서버 엔진 로그의 [muse_glimmer_patch] applied 서명(engine_final_len1048576-dflash2.log L44)
전이등급: arch-invariant
출처: [plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §v0.35.0 이 그대로는 막힐 것으로 보는 이유, muse-glimmer-15-30b-len1048576-dflash2_patch.py, docs/simlog/26122223_뮤즈글리머15_1M_SD_탐색/engine/engine_final_len1048576-dflash2.log]
```

### W2 판정 스크립트가 CUSTOM 모델 루트를 해소하지 못한다
`judge_bench.sh` 는 manifest 의 모델 경로가 비어 있는 CUSTOM 루트에서 루프라인 계산에 필요한 경로를 받지 못한다. 131K 셀에서 처음 만났고 이 셀에서도 rc 2 로 되풀이됐다. 같은 체인의 `roofline.sh` 에 `--nas-root` 를 주고 `verdict_rule.sh --authority explore` 를 직접 실행해 판정했다. 스크립트 자체는 고치지 않았다(후속).

```hint-event
id: W2
kind: wall
증상: 벤치 판정 단계가 CUSTOM 모델 루트에서 실패(rc 2)
서명: "`judge_bench.sh` 는 CUSTOM 모델 루트를 풀지 못해 rc 2."
원인: judge_bench.sh 가 manifest 모델 경로가 비어 있는 CUSTOM 루트를 해소하지 못한다(하네스 결함)
해소: roofline.sh --nas-root 와 verdict_rule.sh --authority explore 를 직접 실행 · 스크립트 수정은 후속
검증: testlog_26122223_뮤즈글리머15_1M_SD_탐색 §Full bench (직접 실행한 6건 PASS)
전이등급: arch-invariant
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §Full bench, testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §full 벤치]
```

### W3 GeForce 의 FP32 누산 텐서코어가 절반 속도다
이 체크포인트의 선형층은 4090 에서 Marlin 의 BF16 행렬곱(FP32 누산)으로 돈다. 순정 GeForce 는 이 연산이 FP16 누산의 절반이다. 호스트에 gpu-unlock 커널 모듈을 켜고 냉부팅해 풀었고, 원시 mma 가 2.0배가 된 것으로 판정했다. 131K DFlash-2 셀에서 이 해제의 효과는 실제 문장 디코딩 +1.7~3.7%, 프리필 8K +31.3% 였다. 이 셀(1M)에서는 해제를 끈 비교를 하지 않았다.

```hint-event
id: W3
kind: wall
증상: GeForce RTX 4090 의 FP32 누산 BF16 mma 처리율이 FP16 누산의 절반
서명: "FP32 누산이 정확히 절반이다."
원인: 순정 GeForce 의 FP32 누산 텐서코어 처리율 제한
해소: 호스트 gpu-unlock 커널 모듈 + 부팅 인자 + 냉부팅(사람 수행)
검증: testlog_26122216_뮤즈글리머15_B언락 §원시 연산 (mma f32 누산 179.4 → 351.5~359.1)
전이등급: arch-locked
출처: [testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §원시 연산, testlog_26122216_뮤즈글리머15_B언락 §원시 연산, testlog_26122216_뮤즈글리머15_B언락 §C2 DFlash-2 (H3)]
```

### W4 1M + 4비트 KV 첫 기동이 페이지 크기 단언에서 죽는다 (k1)
전역 층 KV 를 nvfp4, 슬라이딩 층을 bf16 으로 두고 block-size 를 지정하지 않았더니(엔진 기본 64) 모델 로드 뒤 KV 배치에서 단언이 실패했다. `block-size 256` 으로 바꾸자 이 단언은 다시 나오지 않았다. 최종 기동의 엔진 로그는 KV 그룹별 블록 크기를 (64, 64, 64, 256, 16), 공배수를 256 으로 보고한다. 256 보다 작은 다른 값은 시도하지 않았고, 256 이 필요한 최솟값인지는 확인하지 않았다.

> [원문] docs/simlog/26122223_뮤즈글리머15_1M_SD_탐색/engine/engine_x-k1.log §L159-161
>     assert self.page_size_padded >= self.unpadded_page_size_bytes
>            ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
> AssertionError

```hint-event
id: W4
kind: wall
증상: 1M + 전역 nvfp4 KV + 슬라이딩 bf16 KV 기동이 KV 배치 단계의 단언에서 종료
서명: "assert self.page_size_padded >= self.unpadded_page_size_bytes"
원인: block-size 64 에서 섞인 dtype 의 층이 공유 페이지 크기에 들어가지 않는다(단언 위치에서 읽은 해석 · 층별 바이트는 로그에 없다)
해소: block-size 256
검증: testlog_26122223_뮤즈글리머15_1M_SD_탐색 §기동 실패와 해소 (k2 부터 이 단언이 나오지 않음)
전이등급: arch-scaled
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §기동 실패와 해소, docs/simlog/26122223_뮤즈글리머15_1M_SD_탐색/engine/engine_x-k1.log]
```

### W5 엔진이 1M 의 KV 필요량을 7.04 GiB 로 계산해 거부한다 (k2 · k3)
단언을 넘자 엔진은 1M 요청 한 건에 7.04 GiB 가 필요하다며 기동을 거부했다. k3 에서 기본 백엔드를 FLASHINFER 로 바꾸고 KV 를 늘려도 필요량은 7.04 GiB 그대로였다. 소스를 읽어 원인을 찾았다. 공유 페이지 크기를 정할 때 **첫 층의 백엔드**로 계산하는데, 이 모델의 0번 층은 슬라이딩(Triton)이고 Triton 은 NVFP4 KV 의 묶음 방식을 모른다. 그래서 전역 층을 토큰당 288 B 가 아니라 512 B 로 잡는다. 런타임 패치 `kvalign` 이 그 계산에 FlashInfer 백엔드를 고르게 하자 k4 에서 KV 배치를 통과했다. 이 패치는 자체 수정이며 업스트림 PR 이 아니다.

> [원문] testlog_26122223_뮤즈글리머15_1M_SD_탐색 §기동 실패와 해소
> - k2·k3 의 원인: 공유 페이지 크기를 첫 층의 백엔드로 계산한다. 0번 층은 슬라이딩(Triton)이고 Triton 은 NVFP4 묶음을 몰라 토큰당 288 B 대신 512 B 로 잡는다. `kvalign` 은 FlashInfer 로 계산하게 한다.

```hint-event
id: W5
kind: wall
증상: 1M 요청 한 건의 KV 필요량이 7.04 GiB 로 계산돼 기동 거부(k2 · k3 두 번)
서명: "(7.04 GiB KV cache is needed, which is larger than the available KV cache memory (3.91 GiB)"
원인: 공유 페이지 크기를 첫 층(슬라이딩 · Triton)의 백엔드로 계산해 전역 층 NVFP4 KV 를 토큰당 288 B 대신 512 B 로 잡는다
해소: 런타임 패치 kvalign — 페이지 크기 계산에 FLASHINFER 백엔드를 쓴다(vllm.platforms.interface · 자체 수정)
검증: 최종 서버 엔진 로그 GPU KV cache size 1,077,135 tokens · 1.03x (engine_final_len1048576-dflash2.log L122)
전이등급: arch-scaled
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §기동 실패와 해소, muse-glimmer-15-30b-len1048576-dflash2_patch.py, docs/simlog/26122223_뮤즈글리머15_1M_SD_탐색/engine/engine_x-k2.log, docs/simlog/26122223_뮤즈글리머15_1M_SD_탐색/engine/engine_final_len1048576-dflash2.log]
```

### W6 그래프 캡처의 더미 요청이 FA2 검사에 걸린다 (k4)
KV 배치를 통과한 뒤 CUDA graph 캡처에서 죽었다. 캡처는 KV 길이가 1 인 더미 요청을 넣는데, FA2 의 다중 토큰 디코드는 요청마다 KV 길이가 검증 행 수(K=15 이면 16) 이상일 것을 요구한다. 런타임 패치 `kvlen` 은 그보다 짧은 길이를 행 수로 올린다. 더미 출력은 버려지므로 결과에 영향이 없다고 판단했다. 최종 서버 로그에서 이 보정은 그래프 캡처의 더미(길이 1)에서만 찍혔다. 실제 요청에서도 짧은 길이가 들어오면 같은 줄이 찍히므로, 캡처 뒤에 이 로그가 보이면 조사해야 한다(경고는 같은 내용당 한 번만 찍힌다).

> [원문] docs/simlog/26122223_뮤즈글리머15_1M_SD_탐색/engine/engine_x-k4.log §L312-312
> ValueError: q_len_per_req=16 requires kv_len >= q_len_per_req for every request (the verified tokens must already be appended to the KV cache), but got a request with kv_len=1: its earlier rows would attend to an empty KV range.

```hint-event
id: W6
kind: wall
증상: KV 배치를 통과한 뒤 CUDA graph 캡처에서 ValueError 로 종료
서명: "ValueError: q_len_per_req=16 requires kv_len >= q_len_per_req for every request"
원인: 그래프 캡처의 더미 요청은 KV 길이가 1 인데 FA2 다중 토큰 디코드가 검증 행 수(16) 이상을 요구한다
해소: 런타임 패치 kvlen — 디코드 행 수보다 짧은 KV 길이를 행 수로 올린다(vllm.v1.attention.backends.flashinfer · 자체 수정)
검증: 최종 서버 엔진 로그 Graph capturing finished in 2 secs (engine_final_len1048576-dflash2.log L138) · testlog_26122223_뮤즈글리머15_1M_SD_탐색 §정확성·긴 입력
전이등급: arch-scaled
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §기동 실패와 해소, muse-glimmer-15-30b-len1048576-dflash2_patch.py, docs/simlog/26122223_뮤즈글리머15_1M_SD_탐색/engine/engine_x-k4.log, docs/simlog/26122223_뮤즈글리머15_1M_SD_탐색/engine/engine_final_len1048576-dflash2.log]
```

## 2.3 기각된 시도 · 반증된 축
> 이 절이 답하는 질문: 무엇을 시도했다가 버렸고, 어떤 축이 반증됐는가?

```hint-event
id: R1
kind: rejected
시도: greedy 드래프트 + 표준 검증(vLLM 기본 샘플 방식 · 케이스 k5)
기각사유: 같은 실제 프롬프트 12종 × 시드 3 에서 116.9 tok/s · 수락 길이 2.68 로 선정안(131.6 · 3.04)보다 느림 · 부트스트랩 95% 비 1.126(1.085~1.173)
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §실제 프롬프트 디코딩]
```

```hint-event
id: R2
kind: rejected
시도: 확률적 드래프트 + 표준 검증(케이스 ps)
기각사유: 129.4 tok/s 로 선정안(131.6)과 구분되지 않는다(비 1.017 · 95% 구간 0.973~1.063) · 평균이 높은 쪽을 골랐을 뿐 블록 검증의 추가 이득은 확인되지 않았다
재개조건: 블록 검증이 문제를 일으키면 이 설정으로 바꿔도 잃는 것이 확인되지 않았다
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §실제 프롬프트 디코딩]
```

```hint-event
id: R3
kind: rejected
시도: greedy 드래프트 + 블록 검증만(케이스 gb)
기각사유: 짧은 비교에서 105.0 tok/s 로 확률적 드래프트를 쓴 케이스(129.8)보다 느림 · 실제 프롬프트 12종 묶음으로는 재지 않았다
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §실제 프롬프트 디코딩]
```

```hint-event
id: R4
kind: rejected
시도: 드래프트 토큰 수 K=10 · K=7(선정안과 같은 샘플 방식)
기각사유: 짧은 비교에서 K=15 129.8 · K=10 126.1 · K=7 119.6 tok/s · 합성 full bench 동시 1·2 에서도 K=15 보다 낮다
재개조건: 동시 요청이 많은 용도(동시 4 의 K=10 은 K=15 와 차이가 작다)
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §실제 프롬프트 디코딩, testlog_26122223_뮤즈글리머15_1M_SD_탐색 §Full bench]
```

```hint-event
id: R5
kind: rejected
시도: 드래프트 점수 배율 1.3 런타임 패치
기각사유: 같은 시드 두 번 비교에서 수락 길이 1.0 은 3.128·3.125 · 1.3 은 3.122·3.092 로 이득 없음
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §버린 가지]
```

```hint-event
id: R6
kind: rejected
시도: 업스트림 커널 최적화 #70697 · #74216 · #72422 를 런타임 패치로 이식
기각사유: 프로파일에서 대상 커널이 스텝당 각 0.03 ms 이하라 만들지 않았다(이식 자체를 실행하지 않음)
재개조건: 스텝에서 이 커널들의 비중이 커지는 다른 모델 · 다른 카드
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §버린 가지]
```

```hint-event
id: R7
kind: rejected
시도: 스텝 사이 GPU 유휴 0.68 ms(약 3%) 제거 패치
기각사유: KV 길이를 상한으로 어림해야 해서 오류 없이 틀린 답이 나올 위험이 있다 · 만들지 않았다
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §버린 가지]
```

```hint-event
id: R8
kind: rejected
시도: 빌드 패치 · 포크 핀으로 커널 교체
기각사유: 스텝의 86% 가 Marlin 행렬곱이고 이론 대역폭의 약 90% 를 이미 쓴다 · 런타임 패치로 불가능한 병목이 측정으로 확인되지 않아 만들지 않았다
재개조건: Marlin NVFP4 경로보다 빠른 커널이 나올 때
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §버린 가지, plan_26122221_44_00_뮤즈글리머15_1M_SD_디코딩_탐색 §트리]
```

이 셀의 형상을 좁힌 것은 두 단계다. 먼저 1M + DFlash-2 가 기동하는 KV 배치를 하나 찾았고(W4~W6), 그 위에서는 어텐션·KV 설정을 고정한 채 투기 디코딩의 샘플 방식과 K 만 바꿔 골랐다(R1~R4). 프로파일이 스텝의 86% 를 Marlin 행렬곱으로 보여 준 뒤로는 커널을 줄이는 길(R6~R8)을 접고 수락 길이를 늘리는 길을 택했다. 이득의 대부분은 확률적 드래프트에서 왔다.

## 2.4 오진과 정정
> 이 절이 답하는 질문: 계보 중 무엇을 잘못 진단했고, 어떻게 정정됐으며, 지금 그 주장의 지위는 무엇인가?

```hint-event
id: M1
kind: misdiagnosis
증상: 탐색 초기에 투기 디코딩 한 스텝이 약 37 ms 라고 계산해 스텝 오버헤드가 크다고 보았다
서명: '처음에 적은 "SD 스텝 약 37 ms · 차이 약 19 ms"는 틀렸다.'
원인: 131 tok/s 를 다른 워크로드에서 잰 수락 길이 4.9 로 나눈 값이었다
해소: 프로파일 실측 스텝은 23.0 ms(GPU 22.2)이고 그중 86% 가 Marlin NVFP4 행렬곱이다 · 줄일 오버헤드가 작아 수락 길이로 방향을 바꿨다
검증: plan_26122221_44_00_뮤즈글리머15_1M_SD_디코딩_탐색 §근거 · testlog_26122223_뮤즈글리머15_1M_SD_탐색 §실제 프롬프트 디코딩 (스텝 23.04 ms)
전이등급: judgment
현재지위: 반증
출처: [plan_26122221_44_00_뮤즈글리머15_1M_SD_디코딩_탐색 §근거, testlog_26122223_뮤즈글리머15_1M_SD_탐색 §실제 프롬프트 디코딩]
```

> [원문] plan_26122221_44_00_뮤즈글리머15_1M_SD_디코딩_탐색 §근거
> - **정정(2026-12-22)**: 처음에 적은 "SD 스텝 약 37 ms · 차이 약 19 ms"는 틀렸다. 131 tok/s 를 다른 워크로드의 수락 길이 4.9 로 나눈 값이었다. 프로파일 실측은 스텝 23.0 ms(GPU 22.2)이고 그중 86% 가 Marlin NVFP4 행렬곱이다. SD 없는 스텝은 18.1 ms 다.

이 오진은 탐색 방향을 바꿀 뻔했다. 스텝당 토큰 수와 tok/s 는 **같은 워크로드**에서 잰 것끼리만 나눠야 한다.

```hint-event
id: M2
kind: misdiagnosis
증상: 399,328 · 1,038,453 토큰 입력에서 심어 둔 문장 5개를 하나도 찾지 못한 것으로 나왔다(0/5)
서명: "(첫 시도는 출력 한도 600 에 걸려 답 없음 → 6000 으로 재시험)"
원인: 추론 과정이 출력 한도 600 토큰을 다 써서 답이 나오기 전에 끊겼다(finish=length)
해소: 출력 한도를 6000 으로 올리자 두 길이 모두 5/5 · 4비트 KV 의 정확성 문제가 아니었다
검증: testlog_26122223_뮤즈글리머15_1M_SD_탐색 §정확성·긴 입력 (99,277 · 399,328 · 1,038,453 토큰 5/5)
전이등급: judgment
현재지위: 반증
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §정확성·긴 입력]
```

```hint-event
id: M3
kind: misdiagnosis
증상: 긴 컨텍스트 시험의 396K · 820K 행이 `cold` 로 표시돼 캐시 없는 첫 응답 시간처럼 보인다
서명: "`long_context.txt` 의 396K·820K `cold` TTFT 는 앞 시험과 접두가 같아 일부 캐시된 값이므로 쓰지 않는다."
원인: 길이를 늘려 가며 같은 접두의 입력을 써서 앞 시험의 KV 를 일부 재사용했다
해소: 캐시 없는 첫 응답으로 쓸 수 있는 값은 105,666 토큰 33.0 s 하나다 · 1,038,453 토큰은 600토큰 출력을 포함해 774.5 s
검증: testlog_26122223_뮤즈글리머15_1M_SD_탐색 §정확성·긴 입력
전이등급: judgment
현재지위: 반증
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §정확성·긴 입력]
```

```hint-event
id: M4
kind: misdiagnosis
증상: full bench 의 측정값이 루프라인의 토큰 상한(R_token)을 넘는다
서명: "측정값이 R_token(203)을 넘는 것은 수락 길이를 lite 구간에서 승계했기 때문이다."
원인: 루프라인이 쓰는 수락 길이는 lite 구간의 값이고 합성 프롬프트의 GuideLLM 구간은 수락이 더 잘 된다
해소: 이 셀의 R_token 을 GuideLLM 수치의 물리 상한으로 읽지 않는다 · explore 권한이라 판정 문턱에도 쓰이지 않았다
검증: testlog_26122223_뮤즈글리머15_1M_SD_탐색 §Full bench
전이등급: judgment
현재지위: 반증
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §Full bench]
```

M4 의 원문은 최종 이름으로 다시 재기 전의 스윕 6건을 두고 쓴 것이다(R_token 203). 최종 이름의 측정에서도 같은 일이 일어났고(03 §3.1), 원인은 엔진 로그가 뒷받침한다. 10초 창별 평균 수락 길이가 lite 구간에서는 3.57~4.16, GuideLLM 구간에서는 7.80~13.12 다(`docs/simlog/26122223_뮤즈글리머15_1M_SD_탐색/engine/engine_final_len1048576-dflash2.log` L325-L542). 항목 id 가 붙은 교정 묶음은 이 계보에 없다.

## 2.5 값의 이력
> 이 절이 답하는 질문: 이 셀의 핵심 값들은 어떻게 정해졌고, 그 값의 형상이 버티는 기전은 무엇이며, 어떤 값이 조정된 적 없이 승계됐는가?

**`kv-cache-memory-bytes`(V5)**: 처음 값은 4.4e9 B(k1)였고 4.2e9(k2) · 4.6e9(k3)를 거쳐 4.7e9(k4 부터)가 됐다. k2·k3 의 변경은 필요량이 잘못 계산된 상태(W5)에서 한 것이라 근거로 쓰지 않는다. `kvalign` 뒤의 4.7e9 B 를 엔진은 1,077,135 토큰, 1M 요청 기준 1.03배로 보고한다. 거의 딱 맞게 둔 값이라 1M 요청은 한 번에 하나만 들어간다. 이 값은 KV 외 사용량까지 합해 카드가 거의 꽉 차는 값이기도 하다. 기동 때 23,444 MiB, 긴 입력 뒤 24,050~24,052 MiB 였고 여유는 81 MiB 였다.

> [원문] docs/simlog/26122223_뮤즈글리머15_1M_SD_탐색/engine/engine_final_len1048576-dflash2.log §L122-122
> (EngineCore pid=203) INFO 12-22 13:51:38 [kv_cache_utils.py:1218] GPU KV cache size: 1,077,135 tokens, Maximum concurrency for 1,048,576 tokens per request: 1.03x

**KV dtype 과 백엔드 배치(V8 · V9 · V11)**: bf16 KV 로는 투기 디코딩 없이 512K 까지 기동을 확인했다(devlog_26122223_뮤즈글리머15_1M_SD_탐색 §경과). 1M 은 앞선 계획의 블록 산식으로 계산하면 이 카드에 들어가지 않아 4비트로 갔다(기동을 시도한 것은 아니다). 전역 13층만 nvfp4 이고 슬라이딩 39층은 bf16 이다. 모델이 그렇게 학습됐다는 모델 카드의 서술을 따랐다. 백엔드는 nvfp4 KV 를 읽을 수 있는 FlashInfer 를 전역 층에, Triton 을 슬라이딩 층에 두었다. 이 배치를 바꿔 가며 속도를 잰 기록은 없다.

**`block-size`(V10)**: 엔진 기본 64 에서 단언 실패(W4)로 256 이 됐다.

**투기 디코딩(V7)**: K=15 는 131K DFlash-2 셀에서 승계한 뒤 K=10·7 과 비교해 유지했다(R4). 샘플 방식은 기본(greedy 드래프트 · 표준 검증)에서 확률적 드래프트 + 블록 검증으로 바꿨다(R1~R3). 드래프터 KV dtype 과 백엔드를 명시한 것은 타깃의 4비트 KV dtype 이 드래프터로 새는 업스트림 문제를 피하려는 예방이며, 빼고 띄워 본 기록은 없다(plan_26122221_44_00_뮤즈글리머15_1M_SD_디코딩_탐색 §근거).

**`max-num-seqs`(V3)**: 131K DFlash-2 셀의 16 에서 4 로 줄였다. k2·k3 에서 1 로 낮췄다가 k4 에서 4 로 되돌렸다. 4 와 다른 값을 속도로 비교하지 않았다. **`max-num-batched-tokens` 2048**(V6) 도 바꿔 가며 잰 기록이 없고, 엔진은 이 값이 투기 디코딩에 최적이 아닐 수 있다고 경고한다(engine_final_len1048576-dflash2.log L51). **`gpu-memory-utilization` 0.95**(V1) 는 승계값이며, KV 를 절대 바이트로 주면 엔진이 이 설정을 KV 산정에 쓰지 않는다(같은 로그 L121).

**graph/eager**: `enforce-eager` 를 설정하지 않아 엔진 기본인 CUDA graph 다. 캡처는 2초 · 0.46 GiB 였다(같은 로그 L138). eager 와 비교하지 않았다.

**호스트 메모리 예산**: 앞선 계획의 산식은 가중치 16596 + 기동 여유 8192 + 밴드 4096 = 28884 MiB 이고(plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §9. 위험), 8192 는 여전히 가설값이다. 이 셀의 기동도 `--host-resident-mib 8192` 를 선언했다. VRAM 감시 예산은 23,540 MiB 로 선언했지만 실제 사용이 이를 넘는다. 감시기는 예산 + 1,024 MiB 에서만 움직여 사실상 보호하지 못한다(devlog_26122223_뮤즈글리머15_1M_SD_탐색 §상태).

**판정에 손으로 넣은 입력**: 루프라인의 수락 길이는 lite 구간에서 잰 값을 승계했다(M4 · 03 §3.1). 목표 속도나 외부 기준값은 넣지 않았다(explore).

**이 형상이 버티는 기전 대 다른 형상**
- 전역 nvfp4 KV + 슬라이딩 bf16 KV(이 셀) 대 전부 bf16 KV — kv-cache-dtype · skip-layers · block-size · attention-config 와 런타임 패치 2건이 다르다 — 컨텍스트에 비례해 커지는 것은 전역 13층의 KV 뿐이고 슬라이딩 층은 창 2048 에서 멈춘다. 그래서 전역 층만 4비트로 줄여도 1M 이 4.38 GiB 에 들어간다 — 확정(엔진 보고 1,077,135 토큰 · bf16 KV 로 1M 을 띄우려 한 기록은 없다) — plan_26122221_뮤즈글리머15_최대컨텍스트_서빙 §사실 · testlog_26122223_뮤즈글리머15_1M_SD_탐색 §최종 구성.
- 패치가 덜 들어간 k2 · k3 · k4 — k4 는 처음 기동한 k5 와 yaml 이 같고 `kvlen` 만 없다. k2·k3 은 `kvalign` 도 없고 동시 요청 수와 KV 바이트가 다르며, k2 는 기본 백엔드도 다르다(이 셀은 k5 에서 샘플 방식만 바꾼 것이다) — 앞은 KV 필요량을 크게 잡아서, 뒤는 그래프 캡처 더미가 FA2 검사에 걸려서 기동하지 못한다 — 확정(엔진 로그) — testlog_26122223_뮤즈글리머15_1M_SD_탐색 §기동 실패와 해소.
- 확률적 드래프트 대 greedy 드래프트 — `draft_sample_method`(선정안은 `rejection_sample_method` 도) — 스텝 시간은 23 ms 로 같고 수락 길이가 2.68 에서 3.04 로 늘어 빨라진다 — 확정(같은 프롬프트·시드 비교) · 측정은 권장 샘플링(T=1)에서만 했다 — testlog_26122223_뮤즈글리머15_1M_SD_탐색 §실제 프롬프트 디코딩.
- 컨텍스트가 길수록 느려지는 것(105,666 토큰 188.4 → 820,585 토큰 69.9 tok/s) — 같은 형상 · 입력 길이만 다르다 — 스텝이 26.1 에서 35.8 ms 로 늘고 수락 길이도 5.00 에서 2.52 로 줄었다 — 스텝 증가는 확정(관측) · 수락 길이가 준 이유는 미결(길이마다 한 건이라 내용 차이를 가르지 못한다) — testlog_26122223_뮤즈글리머15_1M_SD_탐색 §정확성·긴 입력.

## 2.6 되풀이하지 말 것
> 이 절이 답하는 질문: 다음 사람이 같은 비용을 치르지 않으려면 무엇을 하지 말아야 하는가?

- 런타임 패치 없이 1M + DFlash-2 를 띄우려 하지 말 것 — W5 · W6 — 엔진 로그에서 `applied:` 세 줄(embed · kvalign · kvlen)을 확인한다.
- KV 필요량 오류를 보고 KV 바이트만 키우지 말 것 — W5 — 전역 층 KV dtype 과 첫 층의 백엔드가 다른지부터 본다.
- `block-size` 를 빼지 말 것 — W4 — 섞인 KV dtype 에서는 256 으로 시작한다.
- 런타임 패치를 다른 vLLM 버전에 그대로 얹지 말 것 — W1 · `muse-glimmer-15-30b-len1048576-dflash2_patch.py` — 버전이 다르거나 원문이 정확히 한 번 나오지 않으면 import 에서 멈춘다. 목표 버전 소스에서 세 곳을 다시 확인한다.
- 한 워크로드의 tok/s 를 다른 워크로드의 수락 길이로 나누지 말 것 — M1 — 스텝 시간은 프로파일이나 같은 구간의 카운터로 잰다.
- 긴 입력 회수 시험에서 출력 한도를 짧게 두지 말 것 — M2 — 추론 모델이라 답 앞에 긴 추론이 나온다. `finish` 가 `length` 면 판정하지 않는다.
- 접두가 같은 입력으로 잰 값을 캐시 없는 첫 응답으로 쓰지 말 것 — M3 — 길이마다 다른 접두를 쓴다.
- 합성 프롬프트 full bench 의 속도를 실제 문장의 기대값으로 쓰지 말 것 — testlog_26122223_뮤즈글리머15_1M_SD_탐색 §최종 이름 full bench — 실제 프롬프트 표(전체 131.6 tok/s · 한국어 93.1)를 본다.
- 커널 최적화 PR 을 프로파일 없이 이식하지 말 것 — R6 — 스텝에서 차지하는 시간을 먼저 잰다.
- VRAM 이 이만큼 찬 상태에서 다른 GPU 작업을 함께 돌리지 말 것 — testlog_26122223_뮤즈글리머15_1M_SD_탐색 §정확성·긴 입력(여유 81 MiB) — 여유가 필요하면 `max-model-len` 과 KV 바이트를 함께 낮춰 다시 잰다.
- VRAM 감시기를 믿지 말 것 — devlog_26122223_뮤즈글리머15_1M_SD_탐색 §상태 — 이 셀의 선언 예산에서는 카드 전체를 넘어야 동작한다.

## 2.7 열린 물음
> 이 절이 답하는 질문: 아직 설명되지 않았거나 시도되지 않은 것은 무엇인가?

```hint-event
id: Q1
kind: open-question
물음: full bench 동시성 1 의 첫 회가 뒤의 두 회보다 훨씬 느린 이유
현재상태: 최종 이름 280.17 / 443.39 / 461.64 tok/s(밴드 45.93%) · 1회차는 prefix cache 적중 0% · 2·3회차는 87.15% · 엔진 로그의 10초 창별 수락 길이는 1회차 9.52~10.54, 2·3회차 9.88~11.75 로 범위가 겹친다 · 디코딩 속도 차이의 원인이 캐시뿐인지는 확인하지 않았다
다음관측: 10초 창이 아니라 회차 단위로 수락 길이와 스텝 시간을 기록하고 매 회 새 프롬프트로 다시 잰다
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §최종 이름 full bench]
```

```hint-event
id: Q2
kind: open-question
물음: 확률적 드래프트 위에 블록 검증을 더하면 정말 빨라지는가
현재상태: 비 1.017 · 95% 구간 0.973~1.063 으로 구분되지 않는다
다음관측: 같은 프롬프트 묶음의 시드를 늘려 짝비교
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §실제 프롬프트 디코딩]
```

```hint-event
id: Q3
kind: open-question
물음: 상위 vLLM 릴리스에서 세 런타임 패치가 불필요해지는가
현재상태: embed 는 업스트림 PR 75696 이 머지됐다(db427dc2) · kvalign·kvlen 은 자체 수정이고 업스트림에 같은 수정이 있는지는 기록이 없다
다음관측: 목표 릴리스의 vllm/platforms/interface.py 와 vllm/v1/attention/backends/flashinfer.py 에서 패치 대상 원문이 그대로인지 확인
출처: [plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §2. 확인한 사실, muse-glimmer-15-30b-len1048576-dflash2_patch.py]
```

```hint-event
id: Q4
kind: open-question
물음: 8비트 KV(fp8_per_token_head · Triton)로도 1M + DFlash-2 가 가능한가
현재상태: 계획의 트리(K2)에 올렸지만 판정 문서에 측정 결과가 없다
다음관측: 같은 카드에서 fp8 KV 의 1M 필요량과 남는 VRAM 확인
출처: [plan_26122221_44_00_뮤즈글리머15_1M_SD_디코딩_탐색 §트리]
```

```hint-event
id: Q5
kind: open-question
물음: 작은 커널을 합치는 업스트림 #76086 이식의 이득
현재상태: 대상 커널의 합이 스텝당 1 ms 이하로 추정되고 시험하지 않았다
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §버린 가지]
```

```hint-event
id: Q6
kind: open-question
물음: 1M 토큰 입력의 캐시 없는 첫 응답 시간
현재상태: 1,038,453 토큰 첫 요청이 600토큰 출력을 포함해 774.5 s · 첫 토큰까지의 시간은 따로 재지 않았다
다음관측: 새 접두의 1M 입력을 출력 1토큰으로 한 번 잰다
출처: [testlog_26122223_뮤즈글리머15_1M_SD_탐색 §정확성·긴 입력]
```

```hint-event
id: Q7
kind: open-question
물음: 호스트 상주 예산 8192 MiB 의 실제 필요량
현재상태: 앞 셀들에서 승계한 가설값이고 기동 피크를 재지 않았다
다음관측: 기동 피크 RSS 실측
출처: [testlog_26122216_뮤즈글리머15_B언락 §한계]
```

측정 등급은 03 §3.5 사실 블록을 따른다. 단일 노드라 멀티노드 ABI 축은 해당 없다.
