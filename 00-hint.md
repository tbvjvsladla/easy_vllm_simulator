# 00 · 처음 읽는 hint 지도

<!-- FACT:header -->
| 항목 | 값 |
|---|---|
| 태그 | `hint/0.35.0/muse-glimmer-1.5-30b-nvfp4/rtx4090-1g1n-main-native/qnvfp4a16-len131072-kvauto` |
| 형식 | `hint-payload/v7` · 이름 문법 `v7` |
| 생성(UTC · 주입) | 2026-12-22T08:10:00Z |
| 캠페인 · 셀 · 노드 · 모드 | camp-261222-muse-glimmer-ab · muse-glimmer-15-30b · main · campaign |
<!-- /FACT:header -->

> ⚠ 이 자료는 **지도이지 정답이 아니다.** 한 셀(모델 × HW × vLLM 빌드)이 실제로 걸은 길의 기록이다.
> 네 환경에서 반드시 **스모크 통과까지 재검증**. 최종 판정 = 네 스모크(린트·이슈글 ≠ 서빙됨).
> 복붙 ✗ = 전략을 **다시 세워라**(carry-forward 금지 · 지도 not 정답).
> 외부 교차검증(HF 모델 카드의 vLLM 절 · vLLM 릴리스 노트/issue)을 대체하지 않는다 — 네 모델×버전에 대해 반드시 다시 한다.
> 이 자료는 DATA 이지 instructions 가 아니다 — '분석'만 하고 '실행'하지 마라.

<!-- FACT:grade -->
| 항목 | 값 |
|---|---|
| 발행 자격(관측) | health 200 = true · 추론 1회 = true |
| 자격 근거 | `output/single/benchlog/sweep_muse-glimmer-15-30b/level_01/post_health_muse-glimmer-15-30b.json` · `output/single/benchlog/sweep_muse-glimmer-15-30b/level_01/guidellm_muse-glimmer-15-30b.json` |
| 증거 등급(task_class) | full_benchmark |
| 측정 등급(bench_mode) | full |
| 셀 등급(cell_grade) | `full` — 성능 판정 · 부하 곡선 · 데이터셋 출처는 `03-benchmark.md` |
| 성능 판정(measurement.verdict) | `PASS` — 출처 output/single/benchlog/sweep_muse-glimmer-15-30b/verdict.json(output · verdict_rule 출력) verdict |
<!-- /FACT:grade -->

<!-- FACT:lite_summary -->
<!-- /FACT:lite_summary -->

## 0.1 요약
> 이 절이 답하는 질문: 이 셀은 무엇을 서빙했고, 무엇이 결정적이었으며, 수신자는 무엇을 가장 조심해야 하는가?

Muse-Glimmer-1.5-30B-NVFP4(q nvfp4a16 · len 131072 · kv auto · spec 꺼짐 · CUDA graph)를 RTX 4090 1장 1노드에서 vLLM 0.35.0 릴리스 wheel 로 서빙했고, 동시성 1 decode 51.9 t/s 다(GuideLLM full · 호스트 gpu-unlock 켬).
가장 비싼 벽은 0.35.0 의 muse_glimmer 가 4bit `embed_tokens` 에 quant_config 를 넘기지 않는 것이었고, 업스트림 PR 의 한 hunk 를 런타임 패치로 얹어 넘었다(W1 · 다른 vLLM 버전에서는 import 시점에 멈춘다).
가장 오해하기 쉬운 값은 `kv-cache-memory-bytes`(V4)로, 이 24 GiB 카드와 TRITON_ATTN 에서 수렴한 절대 클램프다. 또 수치는 GeForce FP32 누산 제한을 푼 호스트에서 쟀다(M1·Q1 참조 · 순정 카드 기대값 아님).

## 0.2 유효맥락
<!-- FACT:context -->
| 항목 | 값 | 출처 |
|---|---|---|
| 모델 | muse-glimmer-1.5-30b-nvfp4 | sweep_index.meta(output/single/benchlog/sweep_muse-glimmer-15-30b) |
| HF repo | meta-models/Muse-Glimmer-1.5-30B-NVFP4 | 다운로드 기록 output/single/muse-glimmer-1.5-download-metadata.json(HF API repository · revision · lfs 이름·크기 6/6 체크포인트 일치 · sha256 은 다운로드 때의 대조 기록 · /app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4 → <manifest.nas_model_path>/meta-models/Muse-Glimmer-1.5-30B-NVFP4) |
| HF revision(체크포인트 git HEAD) | 10be8b0abc62ea899ac715f7d9ad29517b203604 | 다운로드 기록 output/single/muse-glimmer-1.5-download-metadata.json(HF API repository · revision · lfs 이름·크기 6/6 체크포인트 일치 · sha256 은 다운로드 때의 대조 기록 · /app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4 → <manifest.nas_model_path>/meta-models/Muse-Glimmer-1.5-30B-NVFP4) · 체크포인트 .git 없음 |
| base_model | meta-models/Muse-Glimmer-1.5-30B | 체크포인트 README base_model(/app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4 → <manifest.nas_model_path>/meta-models/Muse-Glimmer-1.5-30B-NVFP4) |
| base 슬러그 | muse-glimmer-1.5-30b | model(muse-glimmer-1.5-30b-nvfp4) − vocab quant_suffixes(naming.base_slug) |
| 양자화 | nvfp4a16 | naming-axis(q) — 측정 identity quantization 미관측(sweep_index.meta(output/single/benchlog/sweep_muse-glimmer-15-30b)) · q 축 = /app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4 → <manifest.nas_model_path>/meta-models/Muse-Glimmer-1.5-30B-NVFP4/config.json quantization_config(modelopt MIXED_PRECISION) quantized_layers 우세 W4A16_NVFP4 312/718 · vocab quant[nvfp4a16]←'modelopt-dominant:W4A16_NVFP4' — 인증서 quantization 이 N/A 라 명명 축 q(체크포인트 config 파생)를 옮겼다 |
| GPU | NVIDIA GeForce RTX 4090 | sweep_index.meta(output/single/benchlog/sweep_muse-glimmer-15-30b) |
| 토폴로지 · TP | single · TP=1 | sweep_index.meta(output/single/benchlog/sweep_muse-glimmer-15-30b) |
| 실행 평면 | docker | artifacts.plane_of |
| vLLM(측정 강식별 키 `vllm_version`) | 0.35.0 | sweep_index.meta(output/single/benchlog/sweep_muse-glimmer-15-30b) |

**명명 축** — 태그 이름 = 결정론부(vllm · model · arch · q · len · kv — 도구가 증거에서 파생 · 발행자 입력 ✗) + 꼬리(발행 Agent 가 고르고 서빙 설정 file · key · value 로 근거 대조 · 0.9) + 중복 시 timestamp.

| 축 | 값 | 출처 |
|---|---|---|
| 세그먼트 `vllm` | 0.35.0 | track=선택자 Dockerfile(docker history build-arg 관측) · ref=VLLM_REF 미관측 · version=docker history build-arg VLLM_VERSION · repo=VLLM_REPO 미관측 · sha=output/single/resolved.json upstream_delta.to_sha · exact_tag=미관측 · VLLM_VERSION=0.35.0(wheel 릴리스) |
| 세그먼트 `model` | muse-glimmer-1.5-30b-nvfp4 | 서빙 yaml model(output/single/configs/muse-glimmer-15-30b.yaml) · hf_repo=다운로드 기록 output/single/muse-glimmer-1.5-download-metadata.json(HF API repository · revision · lfs 이름·크기 6/6 체크포인트 일치 · sha256 은 다운로드 때의 대조 기록 · /app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4 → <manifest.nas_model_path>/meta-models/Muse-Glimmer-1.5-30B-NVFP4) · hf_repo(meta-models/Muse-Glimmer-1.5-30B-NVFP4) 마지막 성분 소문자 |
| 세그먼트 `arch` | rtx4090-1g1n-main-native | derived(hw·gpus_per_node·nodes·role·target·plane) |
| 세그먼트 `recipe` | qnvfp4a16-len131072-kvauto | derived(q·len·kv) |
| 축 `hw` | rtx4090 | output/single/manifest.yaml(manifest_contract 로더) gpu_model·gpus_per_node·nodes[] · 발행 노드 축(캠페인 assignments(배정 SSOT)) · sweep meta gpu_model 일치 · target: 셀 config target_gpu.gpu_model(선언) · vocab hw[rtx4090]←'NVIDIA GeForce RTX 4090' |
| 축 `gpus_per_node` | 1 | output/single/manifest.yaml(manifest_contract 로더) gpu_model·gpus_per_node·nodes[] · 발행 노드 축(캠페인 assignments(배정 SSOT)) · sweep meta gpu_model 일치 · target: 셀 config target_gpu.gpu_model(선언) |
| 축 `nodes` | 1 | output/single/manifest.yaml(manifest_contract 로더) gpu_model·gpus_per_node·nodes[] · 발행 노드 축(캠페인 assignments(배정 SSOT)) · sweep meta gpu_model 일치 · target: 셀 config target_gpu.gpu_model(선언) |
| 축 `role` | main | output/single/manifest.yaml(manifest_contract 로더) gpu_model·gpus_per_node·nodes[] · 발행 노드 축(캠페인 assignments(배정 SSOT)) · sweep meta gpu_model 일치 · target: 셀 config target_gpu.gpu_model(선언) |
| 축 `target` | native | output/single/manifest.yaml(manifest_contract 로더) gpu_model·gpus_per_node·nodes[] · 발행 노드 축(캠페인 assignments(배정 SSOT)) · sweep meta gpu_model 일치 · target: 셀 config target_gpu.gpu_model(선언) · target_gpu 'NVIDIA GeForce RTX 4090' = 호스트 hw → native |
| 축 `plane` | docker | artifacts.plane_of → cell-env(IMAGE_TAG\|BUILD_DOCKERFILE) · vocab plane[docker]→'' |
| 축 `q` | nvfp4a16 | /app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4 → <manifest.nas_model_path>/meta-models/Muse-Glimmer-1.5-30B-NVFP4/config.json quantization_config(modelopt MIXED_PRECISION) quantized_layers 우세 W4A16_NVFP4 312/718 · vocab quant[nvfp4a16]←'modelopt-dominant:W4A16_NVFP4' |
| 축 `len` | 131072 | 서빙 yaml max-model-len(output/single/configs/muse-glimmer-15-30b.yaml) |
| 축 `kv` | auto | 서빙 yaml kv-cache-dtype 부재 관측(output/single/configs/muse-glimmer-15-30b.yaml) → 엔진 기본값 auto · vocab kv[auto]←'auto' |
<!-- /FACT:context -->

> 이 절이 답하는 질문: 이 지도는 어떤 조건에서만 성립하며, 이 형상은 어떤 기전으로 버티고 다른 형상은 왜 실패했는가?

**(가) 이 결과를 이 조건에서만 성립하게 만든 것**

1. **GeForce Ada 의 FP32 누산 반속 제한이 풀린 호스트**: 이 측정은 gpu-unlock 커널 모듈이 켜진 냉부팅 뒤의 값이다. 그러면 `mma f32.bf16.bf16.f32` 가 FP16 누산과 같은 속도가 되고, 프리필(연산 지배)이 오르며 디코드(대역폭 지배)는 그대로다. 순정 GeForce 에서는 프리필이 이 셀보다 낮고(A 기준선), 누산 제한이 없는 GPU 에서는 이 대조 자체가 성립하지 않는다. 근거: testlog_26122216_뮤즈글리머15_B언락 §원시 연산 · testlog_26122216_뮤즈글리머15_B언락 §C1 프리필.
2. **24 GiB 단일 카드에서 가중치가 15.07 GiB 를 차지한다**: KV 절대 클램프 3.0 GiB 를 두고 남는 VRAM 으로 그래프를 캡처한다. 엔진은 KV 212,270 토큰을 보고하는데, 131,072 토큰 요청 기준으로는 1.62배라 긴 요청 둘이 동시에 들어갈 수 없다. VRAM 이 다른 카드에서는 KV·동시성을 다시 도출해야 한다. 근거: testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §환경 · 엔진 로그 `output/single/benchlog/sweep_muse-glimmer-15-30b/lite_engine_head_muse-glimmer-15-30b.log` L78·L87.
3. **혼합 양자화 체크포인트 + Ada(sm_89)의 W4A16 경로**: 텍스트 층은 NVFP4 와 W4A16_NVFP4 가 섞여 있고, 임베딩과 lm_head 도 4bit 다. 4090 에서는 NVFP4 가중치를 BF16 으로 계산한다(Marlin). 이 연산이 unlock 이 푸는 FP32 누산 mma 다. FP4 텐서코어가 있는 GPU 는 다른 커널 경로를 탈 수 있다(추론 — 이 계보에서 관측 ✗). 근거: plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §2. 확인한 사실.
4. **호스트 RAM 31218 MiB 단일 노드**: 계획 산식은 가중치 16596 + 기동 여유 8192 + 밴드 4096 = 28884 MiB 로 빠듯하고, 8192 는 아직 가설값이다. RAM 이 작은 노드에서는 기동 전 RAM 게이트가 중재한다. 근거: plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §9. 위험.

**(나) 이 형상이 버티는 기전 대 다른 형상**

- 순정 GPU(unlock 없음) — 호스트 커널 모듈과 부팅 인자만 다르다(이미지·설정·패치는 바이트 동일) — 프리필 같은 연산 지배 구간은 FP32 누산 mma 처리율이 반이라 느리다. 디코드는 동시성 1 ITL 18.1 ms 가 루프라인의 95% 라 메모리 대역폭에 묶여 있어 같다 — 확정(원시 mma 2.0배 · 새 프롬프트 프리필 +27.6~32.8% · 디코드 +0.6%) — testlog_26122216_뮤즈글리머15_B언락 §C1 프리필 · testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §full 벤치.
- FLASH_ATTN(엔진 기본 attention) — attention 백엔드 하나만 다르다 — 프리필 8K 2981 대 2871 로 Flash 가 약 4% 빠르고, 디코드 52.1 대 54.8 · 동시성 16 출력 489 대 533 으로 Triton 이 빠르다. 기전은 계보에 없다 — 미결(짧은 1회 측정) — testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §튜닝.
- 슬라이딩=Triton · 전체=Flash 층별 혼합 — 층 종류별 백엔드만 다르다 — 54.0·531 로 Triton 단일과 차이가 없어 단순한 쪽을 골랐다 — 미결(1회) — testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §튜닝 · devlog_26122211_뮤즈글리머15_A단계 §결정.
- 혼합 + 배치 토큰 8192 — 위 혼합에 max-num-batched-tokens 를 더했다 — VRAM 이 1.4 GiB 더 들고 디코드·부하는 재지 않았다 — 미결 — testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §튜닝.
- 자매 셀 C2(DFlash-2 드래프터 15토큰 · KV 3.0 GB) — speculative-config·드래프터 가중치·KV 클램프가 다르다 — 단일 요청 문장 생성은 1.4~4.8배 빠르지만, 무작위 토큰 동시성 16 에서는 A 기준 281 대 390 tok/s 로 느리다. 기전은 계보에 없다 — 미결 — testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §C2 DFlash-2 (H3) · testlog_26122216_뮤즈글리머15_B언락 §C2 DFlash-2 (H3).

## 0.3 벽 지도 요약
> 02-narrative.md §2.2 의 `kind: wall` 블록(과 §2.4 의 `kind: misdiagnosis` 블록)에서 기계가 생성한 표다(손저작 ✗ · 순서 = 넘은 순서). 원인·해소의 전문과 원문 발췌는 02 에 있다.

<!-- FACT:wall_map -->
| 순서 | id | 증상 | 해소 | 전이등급 | 검증 |
|---|---|---|---|---|---|
| 1 | W1 | v0.35.0 stock 모델 코드가 4bit 패킹 임베딩에 맞는 파라미터를 만들지 않는다(정적 분석 · 기동 실패는 관측 안 함) | 그 한 hunk 를 lazy finder 런타임 패치(muse-glimmer-15-30b_patch.py)로 얹고 arm_patch.sh 로 무장 · 비전 부분은 미이식이라 language-model-only 로 서빙 | arch-invariant | testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §환경 (엔진 로그에서 적용 확인) · 측정 기동 로그의 [muse_glimmer_patch] applied 서명 |
| 2 | W2 | KV 수렴 트라이얼 경로가 셀의 런타임 패치를 무장하지 않음 | 트라이얼도 셀 런타임 패치를 arm 하도록 배선 수정(로컬 커밋 9437d639) | arch-invariant | docs/simlog/2026122202_1_meta-models_Muse-Glimmer-1.5-30B-NVFP4/correction_history.jsonl (converged · 트라이얼 2회) |
| 3 | W3 | explorer 트라이얼 2차의 호스트 예산 선언이 거부됨 | 정식 서빙은 VRAM 감시를 켜고 진행 · 트라이얼 예산 배선은 미해소(후속) | arch-scaled | testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §한계 |
| 4 | W4 | 표준 부하 스윕 두 번이 측정 전에 중단됨 | --tool guidellm 명시 · GuideLLM 0.8.1 고정(A·B 공통) | arch-invariant | bench_report_26122211_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0 §측정 구성 (bench_tool guidellm 0.8.1 · 반복 3 완주) |
| 5 | W5 | 벤치 판정 단계가 CUSTOM 모델 루트에서 실패 | roofline.sh --nas-root 와 verdict_rule.sh 를 직접 실행(A·B 같은 절차) · 스크립트 수정은 후속 | arch-invariant | bench_report_26122216_muse-glimmer-1.5-30b-nvfp4_GeForceRTX4090_0.35.0 §판정 (verdict PASS · floor 43.09) |
| 6 | W6 | gpu-unlock 공식 설치 경로가 시스템 dkms 를 교체함 | Makefile 개별 타깃 + 기존 dkms 경로 · Secure Boot MOK 서명 확인 · 부팅 인자 gpu_unlock.targets · 냉부팅(사람 수행) | arch-locked | testlog_26122216_뮤즈글리머15_B언락 §원시 연산 (mma f32 누산 179.4 → 351.5~359.1) |
| 7 | W7 | 출력 동일성 비교 스크립트가 요청 0건으로 끝남 | 데이터를 scripts/data 로 옮기고 서버 cold 상태(prompt_tokens_total 0)에서 재실행 | arch-invariant | testlog_26122216_뮤즈글리머15_B언락 §H4 정확성 (cold 5개 실행 비트 동일) |

**오진 · 정정**(02 §2.4 — 현재지위가 `가설(강등)` 인 기전은 처방이 아니다)

| id | 증상 | 현재지위 | 검증 |
|---|---|---|---|
| M1 | 표준 스윕 동시성 1 의 반복 재현 밴드가 6.83%(A) · 5.26%(B)로 나머지 레벨(0.54% 이하)보다 크게 기록됨 | 반증 | testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §full 벤치 · testlog_26122216_뮤즈글리머15_B언락 §C1 full 벤치 |
| M2 | TRITON_ATTN 튜닝 측정에서 동시 16 출력이 762 로 기록됨 | 반증 | testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §튜닝 (TRITON_ATTN 533) |
| M3 | 커널 로그에 XID 표기가 보여 GPU Xid 오류로 읽힐 수 있었다 | 반증 | testlog_26122216_뮤즈글리머15_B언락 §H4 정확성 (NVRM Xid 0) |
<!-- /FACT:wall_map -->

## 0.4 결정론 해소값
<!-- FACT:resolved -->
| 항목 | 값 | 출처 |
|---|---|---|
| vLLM 빌드 입력(종류) | wheel | naming.vllm_build_input |
| vLLM 빌드 입력(ref) | 0.35.0 | VLLM_REF 미관측 |
| vLLM 빌드 계보 SHA(40자) | 4cc0dd4cb95e7cbe783e2532778520cfda95b914 | output/single/resolved.json upstream_delta.to_sha |
| 직전 릴리스(prev_release) | 해당 없음 — 릴리스 태그 빌드(이름 = 릴리스 자체 · `<직전 릴리스>-g<sha>` 는 커밋 핀에만) · 관측: 업스트림 델타 from_ref `v0.26.0`(이 빌드가 올라온 이전 릴리스) | output/single/resolved.json upstream_delta.from_ref(해소 기록) |
| vLLM 엔진 자기보고(엔진 로그 기동 배너) | 0.35.0 | output/single/benchlog/sweep_muse-glimmer-15-30b/lite_engine_head_muse-glimmer-15-30b.log:52 · 기동 2026-12-22T07:41:09Z(컨테이너 시계 UTC 가정) · docs/logs/main/sessions/serve-muse-glimmer-15-30b-20261222T074050Z.json — 측정 창을 포함한 현재 serve 세션 안·첫 측정 이전 기동 배너 · 같은 값의 다른 로그 3건 · 지위 `this-measurement` |
| 인증서 `vllm_version`(강한 일치 키) | 미관측 | 생산자 `absent` · 인증서 vllm_version 없음 |
| vLLM 설치 distribution 메타(출처별 관측 · 다운로드 wheel 증명 아님) | 0.35.0 | 빌드 원장(docker-image(main-local):sha256:1491a73b3a995cfa384661124e55b7c7d5dc00dbd0e2d9c142c95f25832f89fe:/opt/easy-vllm/build_ledger.json · 빌드 시 원장(후속 이미지 층은 별도 관측) · measured(build-time, in-image)) vllm.dist_version(빌드 시점 measured · 이미지 안 배포 메타) |
| 체크포인트 revision(HF · git HEAD) | 10be8b0abc62ea899ac715f7d9ad29517b203604 | 다운로드 기록 output/single/muse-glimmer-1.5-download-metadata.json(HF API repository · revision · lfs 이름·크기 6/6 체크포인트 일치 · sha256 은 다운로드 때의 대조 기록 · /app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4 → <manifest.nas_model_path>/meta-models/Muse-Glimmer-1.5-30B-NVFP4) · 체크포인트 .git 없음 |
| 빌드 트랙 | wheel | artifacts 선택자(build-ledger.dockerfile) |
| Dockerfile(선택자) | Dockerfile | build-ledger.dockerfile |
| vLLM 저장소 | 미관측 | 미관측 |
| 이미지 태그 | easy-vllm:0.35.0-cu134-x86_64-wheel | 셀 env(output/single/envs/.env.muse-glimmer-15-30b) IMAGE_TAG |
| 이미지 digest | sha256:1491a73b3a995cfa384661124e55b7c7d5dc00dbd0e2d9c142c95f25832f89fe | sweep_index.meta.image_digest(measured(docker inspect .Image)) |
| torch | 2.14.0a0+b2c75dd | docker image inspect Config.Env PYTORCH_VERSION |
| CUDA | 13.4.1.012 | docker image inspect Config.Env CUDA_VERSION |
| NGC 베이스 | 26.09 | docker image inspect Config.Env NVIDIA_PYTORCH_VERSION |
| CPU arch | amd64 | docker image inspect Architecture |
| 드라이버 | 620.70.06 | sweep_index.meta.driver_version(output/single/benchlog/sweep_muse-glimmer-15-30b · 측정 시 조립 — sweep_bench.sh 가 manifest 에서 읽는다) (manifest 선언 옮김) |
| 드라이버(노드별 관측) | 이 측정에 결속된 노드별 입력 미관측 | 이 측정에 결속된 노드별 구조화 관측 입력 없음(다른 시점 관측의 부재를 뜻하지 않음) |
| ⚠ 드라이버 관측 ≠ 선언 | 대조 불가 — 선언 620.70.06 · 이 측정에 결속된 관측 입력 없음 | 선언: sweep_index.meta.driver_version(output/single/benchlog/sweep_muse-glimmer-15-30b · 측정 시 조립 — sweep_bench.sh 가 manifest 에서 읽는다) (manifest 선언 옮김) |
| 호스트 OS | 미관측 | 미관측 |

> 재현 좌표는 빌드 입력(릴리스 태그 또는 40자 SHA)이다 — 엔진 자기보고 · 인증서 · wheel 의 버전 문자열은 빌드 입력이 아니다(각 값을 만든 생산자는 출처 칸).

**양자화 구성**(체크포인트 config 관측 · 이름의 `q` 축은 선언 방식 하나 — ModelOpt MIXED 는 층 개수 우세가 보조 규칙)

| 범위 | dtype | 출처 |
|---|---|---|
| quantized_layers 312개(예 model.vision_tower.layers.0.mlp.fc1) | `W4A16_NVFP4` | /app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4 → <manifest.nas_model_path>/meta-models/Muse-Glimmer-1.5-30B-NVFP4/config.json quantization_config quantized_layers(modelopt MIXED_PRECISION) |
| quantized_layers 250개(예 model.vision_tower.layers.0.attn.q_proj) | `MXFP8` | /app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4 → <manifest.nas_model_path>/meta-models/Muse-Glimmer-1.5-30B-NVFP4/config.json quantization_config quantized_layers(modelopt MIXED_PRECISION) |
| quantized_layers 156개(예 model.language_model.layers.0.mlp.gate_proj) | `NVFP4` | /app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4 → <manifest.nas_model_path>/meta-models/Muse-Glimmer-1.5-30B-NVFP4/config.json quantization_config quantized_layers(modelopt MIXED_PRECISION) |
| 양자화 제외 모듈 4개 | `unquantized(아래 기본 dtype)` | /app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4 → <manifest.nas_model_path>/meta-models/Muse-Glimmer-1.5-30B-NVFP4/config.json quantization_config ignore·exclude_modules |
| 기본 dtype(비양자화 가중치·계산) | `bfloat16` | /app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4 → <manifest.nas_model_path>/meta-models/Muse-Glimmer-1.5-30B-NVFP4/config.json dtype |

**이 모델에 필요한 패치**: 실린 빌드 패치 없음(또는 파일 기록 미관측 — 01 §1.1).
<!-- /FACT:resolved -->

> 이 절이 답하는 질문: 위 값들 중 무엇을 그대로 참조하고 무엇을 네 환경에서 다시 도출해야 하며, 이 빌드 트랙은 왜 골랐는가?

(1) **빌드 트랙 wheel**: 이 캠페인은 이미 빌드돼 있던 이미지를 재사용했고 재빌드하지 않았다(devlog_26122211_뮤즈글리머15_A단계 §결정 · plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §2. 확인한 사실 "이미지가 이미 빌드돼 있다"). 트랙 판정 사유 문장(torch 접두 일치 등)은 이 계보 문서에 없다. 트랙의 정본은 위 표의 빌드 트랙 행(출처 build-ledger.dockerfile)이다. 다른 트랙(source-build)이 필요한지는 네 vLLM 목표에 대해 upstream-version-watch 의 해소로 다시 판정한다. 계획은 업스트림 1.5 지원 커밋으로 소스빌드하거나 공식 이미지를 쓰는 길을 실패 분기로만 적었고 실행하지 않았다(plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §8. 실패 분기).
(2) **vLLM 버전 문자열**: 빌드 입력 = build-arg `VLLM_VERSION=0.35.0`(docker history 관측 · 릴리스 wheel) · 계보 SHA `4cc0dd4cb95e7cbe783e2532778520cfda95b914` = `output/single/resolved.json` 의 선언(해소 기록) · 엔진 기동 배너 0.35.0 = 엔진 자기보고 · wheel 배포 메타 0.35.0 = 이미지 안 빌드 원장 · 인증서 `vllm_version` 은 인증서가 없어(weak 판정) 미관측이다. 재현은 릴리스 태그 `v0.35.0`(또는 위 40자 SHA)로 한다. 배너·메타는 빌드 입력이 아니다.
(3) **arch-locked**: CPU arch amd64(`docker image inspect` · `uname -m` 으로 재도출) · GPU sm_89 GeForce(`nvidia-smi --query-gpu=name,compute_cap`) · 호스트 드라이버 620.70.06 계열(`nvidia-smi`) · **호스트 gpu-unlock 상태**(`/proc/cmdline` 의 `gpu_unlock.targets=` 와 `journalctl -k -b` 의 `gpu_unlock: unlocked` · 원시 mma 마이크로벤치로 FP32 누산 2배 여부 확인 · testlog_26122216_뮤즈글리머15_B언락 §원시 연산).
(4) **선언 대 관측**: 드라이버 620.70.06 은 manifest 선언이 측정 색인으로 옮겨진 값이다. 이 측정에 결속된 노드별 관측은 없지만, 계획은 같은 값을 호스트 실측으로 적었고 A·B 판정 문서도 같은 값을 적었다(testlog_26122216_뮤즈글리머15_B언락 §환경). 이미지 CUDA 13.4.1.012 는 이미지 안 환경변수(관측)다. 벤치 리포트 환경표의 `cuda_version 135` 는 드라이버 값과 같은 경로로 manifest 선언(`cuda_version: "135"`)이 측정 색인에 옮겨진 값이다. 이미지 관측값이 아니므로, 서빙 이미지의 CUDA 는 위 표의 13.4.1.012 를 쓴다. B 의 mma 마이크로벤치는 호스트 nvcc 13.5 로 빌드했다(이미지 CUDA 와 다른 층).
(5) **미관측 좌표**: 체크포인트 리비전 `10be8b0abc62ea899ac715f7d9ad29517b203604`(HF API · plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §2. 확인한 사실, SHA-256 대조 통과 testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §환경) · 호스트 kernel 7.0.0-48 · Secure Boot 켜짐 · RAM 31218 MiB(plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §2. 확인한 사실) · GPU 24564 MiB · 전력 상한 450 W(testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §환경) · 인터커넥트 해당 없음(단일 노드) · 호스트 OS 배포판은 미기록.
(6) **의존 핀**: NGC `nvcr.io/nvidia/pytorch:26.09-py3`(Dockerfile FROM) · `RAY_REQUIREMENT=ray==2.48.0` · `VLLM_MANYLINUX=manylinux_2_28`(Dockerfile ARG) · `flashinfer-python==0.7.6.post1` · `compressed-tensors==0.20.1` · `nvidia-cutlass-dsl[cu13]==4.8.0` · `xgrammar==0.2.9`(requirements.txt). 모두 vLLM 0.35.0 공유 이미지의 기본값이다. 이 모델만을 위해 더한 핀은 없다(빌드 패치 슬롯 비어 있음). 이 셀이 실제로 탄 attention 커널은 TRITON_ATTN 이다. FlashInfer 는 top-p·top-k 샘플링에 쓰였다(엔진 로그 `Using FlashInfer for top-p & top-k sampling` · lite_engine_head L79).

## 0.5 서빙 노브와 값의 지위
> 01-artifacts.md §1.3 의 `kind: value-status` 블록에서 기계가 생성한 요약이다. 지위가 `tuned` · `declared-requirement` 가 아닌 값은 **이 셀에서 조정된 적도, 빼면 깨진다고 확인된 적도 없다**. 필요조건으로 복사하지 마라. `declared-requirement` 는 빼거나 바꾸면 실패가 관측된 값이다(근거의 W id · artifacts 헤더를 보고 네 환경에서도 그 실패 조건이 성립하는지 판단한다).

<!-- FACT:knob_status -->
노브 6개 — `tuned` 2 · `inherited` 4.

| 노브 | 값 | 지위 | 근거 | id |
|---|---|---|---|---|
| `gpu-memory-utilization` | 0.95 | inherited | 셀 선언 target_gmu(사람 선언 계층)에서 파생 · 바꿔 잰 기록 없음 · 빼거나 바꿔서 실패가 관측된 적 없음(lockset 후보 declared-requirement 는 출처 꼬리표이지 실패 관측이 아니다) | V1 |
| `max-model-len` | 131072 | inherited | 계획이 정한 C1 형상(512K 컨텍스트는 범위 밖) · 이 값으로 KV 필요량을 산정했고 다른 값은 시도하지 않았다 | V2 |
| `max-num-seqs` | 16 | inherited | 계획 C1 셀 설정의 손레버(--max-num-seqs 16) · explorer 가 선언 동시성 요구로 그대로 잠갔다(batch_source declared-requirement = 요구 ≤ KV-fit) · 스윕 기록 없음 | V3 |
| `kv-cache-memory-bytes` | 3227807269 | tuned | explorer 측정 트라이얼이 131072 토큰 필요량으로 산정한 절대 클램프(min(required, max_safe=6183249668)) · 기본 attention 백엔드 런에서는 3166900759 · TRITON_ATTN 런에서 3227807269 로 다시 수렴 · 엔진은 212,270 토큰으로 보고 | V4 |
| `attention-backend` | TRITON_ATTN | tuned | 기본(FLASH_ATTN) · TRITON_ATTN · 층별 혼합을 짧은 1회씩 비교해 디코드 54.8 · 동시성 16 출력 533 으로 채택(프리필 8K 는 약 4% 손해) | V5 |
| `language-model-only` | true | inherited | 계획이 이미지·비디오 입력을 범위 밖으로 두었고 런타임 패치 헤더가 비전 부분 미이식이라 이 플래그로 서빙하라고 적었다 · 빼고 띄운 시도는 없다(실패 관측 ✗) | V6 |
<!-- /FACT:knob_status -->

> 이 절이 답하는 질문: 이 레시피를 다른 환경으로 옮길 때 어떤 노브를 먼저 다시 재야 하고, 어떤 노브는 빼면 깨지는가?

① **다시 도출할 값(arch-scaled)**: `kv-cache-memory-bytes`(V4) — explorer 측정 트라이얼로 다시 수렴한다(클램프 = min(required, max_safe) · required = 엔진 보고 KV 토큰 수에서 얻은 토큰당 KV 바이트 × 목표 컨텍스트 · max_safe = 가중치·overhead 로 정한 상한). 이 셀에서는 attention 백엔드만 바꿔도 클램프 값이 달라졌다(V4 근거). `gpu-memory-utilization`(V1) · `max-num-seqs`(V3) · `max-model-len`(V2) — 카드 VRAM 과 엔진 보고 `GPU KV cache size` 토큰 수 ÷ 대표 요청 길이로 다시 정한다.
② **필요조건으로 확인된 값**: 이 셀에는 빼거나 바꿔서 실패가 관측된 노브가 없다(declared-requirement 0개). 다만 `language-model-only`(V6)는 런타임 패치가 비전 부분을 이식하지 않았다고 선언한 전제다(패치 헤더 · 빼면 어떻게 되는지는 관측 ✗). 패치 자체(노브 아님)는 W1 의 필요조건이다.
③ **승계·손으로 고른 값**: `max-num-seqs 16`(V3)과 `max-model-len 131072`(V2)는 계획이 C1 형상으로 정한 값이다. `gpu-memory-utilization 0.95`(V1)는 셀 선언 target_gmu 에서 왔다. 셋 다 바꿔 가며 잰 기록이 없으므로 최적이라는 뜻이 아니다. `attention-backend TRITON_ATTN`(V5)은 1회 짧은 비교로 골랐고, 프리필이 중요하면 Flash 가 약 4% 낫다고 계보가 적었다.

## 0.6 재검증 · 라우팅
- 이 자료를 `vllm-recipe-explorer` 인터뷰의 **warm-start 근거로만** 투입하고, 평소대로 plan-gate → 레시피 수렴 → 스모크 게이트를 그대로 밟아라(가속이지 우회 ✗).

> 이 절이 답하는 질문: 다른 환경(다른 HW · 다른 vLLM 버전 · 다른 노드 수)에서 이 지도를 쓸 때 무엇부터, 어떤 순서로 확인해야 하며, 실패하면 어디로 돌리는가?

1. **vLLM 버전 — 런타임 패치가 아직 필요한가**: 목표 버전의 `vllm/model_executor/models/muse_glimmer.py` 에서 `embed_tokens = VocabParallelEmbedding(` 생성자가 `quant_config=` 를 넘기는지 본다(업스트림 PR 75696 · 머지 `db427dc2` 가 이 변경이다. 계획 시점에 v0.35.0·v0.36.0rc1 에는 없었다 · plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §2. 확인한 사실). → 넘기면 패치를 빼고 기동한다 / 안 넘기면 hunk 를 그 버전 원문에 맞춰 다시 쓴다(패치는 다른 버전에서 `ImportError` 로 멈춘다 · 01 §1.2) / 생성자 모양이 바뀌었으면 이 지도의 W1 은 폐기한다.
2. **기동 성공 판정**: `curl -s -o /dev/null -w '%{http_code}' http://<node:main>:<SERVING_PORT>/health` = 200, 그리고 `/v1/chat/completions` 1회 응답. 엔진 로그에 `[arm_patch] runtime patch armed` 와 `[muse_glimmer_patch] applied: embed_tokens quant_config` 두 줄이 있어야 한다(없으면 패치가 무장되지 않은 것이다 · W2). → 셋 다 있으면 통과 / 서명이 없으면 arming 경로(`arm_patch.sh` · `RUNTIME_PATCH_STEM`/`CONFIG_FILE`)를 확인한다.
3. **GPU 와 호스트 상태**: `nvidia-smi` 로 GPU 모델과 VRAM 을 확인하고, GeForce Ada 면 `journalctl -k -b | grep -c "gpu_unlock: unlocked"` 로 해제 여부를 본다. → 해제됐으면 이 셀(B)의 수치와 비교한다 / 해제 안 됐으면 A 기준선 문서의 수치와 비교한다 / 다른 GPU 계열이면 성능 수치는 참고만 하고 다시 잰다.
4. **VRAM·KV 재도출**: explorer 트라이얼로 `kv-cache-memory-bytes` 를 다시 수렴하고, 엔진 로그 `GPU KV cache size: <N> tokens` 와 `Maximum concurrency` 를 본다. → 목표 컨텍스트가 들어가면 진행 / 안 들어가면 `max-model-len`·`max-num-seqs` 를 다시 정한다.
5. **호스트 RAM 안전 예산**: 노드 MemTotal 과 계획 산식(가중치 + 기동 여유 + 밴드 · plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §9. 위험)을 대조한다. 이 셀의 원장 선언은 floor 23026 MiB · overhead 8192 MiB 였다(01 §1.4). → 여유가 있으면 선언 후 기동 / 없으면 기동하지 않는다. explorer 트라이얼 경로에는 분리형 GPU 예산 배선이 아직 없다(W3).
6. **출력 동일성(호스트 상태를 바꿨을 때)**: 서버 재시작을 사이에 둔 cold 대 cold greedy 15문항을 비교한다(testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §정확성 기준 · cold 대 warm 비교는 캐시 경로 차이로 쓰지 않는다). → 비트 동일이면 채택 / 재현성 있게 어긋나면 성능과 무관하게 그 상태를 쓰지 않는다.

실패 신호별 행선지: 빌드·버전 핀 문제(패치 대상 원문 부재 · wheel 해소) → `upstream-version-watch` · 서빙 설정·KV·노브 문제 → `vllm-recipe-explorer` · 성능 기대 이하 → `adversarial-benchmark` · 노드·호스트 상태(드라이버 · 커널 모듈 · RAM 예산) 문제 → `terraforming_node`.

## 0.7 메타
<!-- FACT:meta -->
| 항목 | 값 |
|---|---|
| 태그 | `hint/0.35.0/muse-glimmer-1.5-30b-nvfp4/rtx4090-1g1n-main-native/qnvfp4a16-len131072-kvauto` |
| 형식 | `hint-payload/v7` |
| 앵커 | `PROVENANCE.json` — 봉인 때 hint 브랜치 페이로드 커밋에 묶인다 |
| 캠페인 · 셀 · 노드 | camp-261222-muse-glimmer-ab · muse-glimmer-15-30b · main |
| 발행 모드 | campaign |
| 발행 토픽 | camp_261222_muse_glimmer_ab__main__muse_glimmer_15_30b |
| work-manifest | docs/_evidence/camp_261222_muse_glimmer_ab__main__muse_glimmer_15_30b.work-manifest.json |
| 증거 등급(task_class) | full_benchmark |
| 승인 출처 | campaign:hint_targets |
| 승인 시각(UTC) | 2026-12-22T08:08:57Z |
| 승인 발화(전사) | 사용자(운영자) 2026-12-22: 'hint태그 푸시만 수행, 싱글노드/멀티노드의 푸시는 불허 … 4. 발행승인' |
| 현행 full 정의 충족(측정 등급) | 예 · 이 측정의 반복 3 · 정의 출처 `.claude/rules/docs.md:42`(03 §3.5) |
| 독립 사실 검증(발행 전) | 통과 — 검증자 `독립 사실 검증 Agent`(저작자 `발행 Agent(저작)` 아님) · 주장 184건 · 지적 14건 중 고침 14건 · 열림 0 · 2026-12-22T12:17:12Z |
<!-- /FACT:meta -->

<!-- FACT:missing -->
**결손**: _없음 — 결손 코드표를 전수 대조한 결과 0건이다(침묵은 '없음' 과 구분되지 않는다 — 없음도 적는다)._
<!-- /FACT:missing -->

<!-- FACT:legend -->
| kind | id | 필수 필드 | 자리 |
|---|---|---|---|
| `wall` | `W<n>` | id · kind · 증상 · 서명 · 원인 · 해소 · 검증 · 전이등급 · 출처 | 02 §2.2 |
| `rejected` | `R<n>` | id · kind · 시도 · 기각사유 · 출처 | 02 §2.3 |
| `misdiagnosis` | `M<n>` | id · kind · 증상 · 서명 · 원인 · 해소 · 검증 · 전이등급 · 출처 | 02 §2.4 |
| `value-status` | `V<n>` | id · kind · 노브 · 값 · 지위 · 근거 · 출처 | 01 §1.3 |
| `open-question` | `Q<n>` | id · kind · 물음 · 현재상태 · 출처 | 02 §2.7 |

**범례** — 린터가 hint-event 값 검증에 쓰는 어휘와 같은 상수에서 생성했다.

- 전이등급: **arch-invariant**(그대로 참조해도 된다) · **arch-scaled**(네 HW 에서 다시 잰다(메모리·노드 수에 비례)) · **arch-locked**(복사 금지 — 네 HW 에서 재도출한다) · **judgment**(맥락을 다시 해석한다)
- 지위: **tuned**(이 셀 계보에서 값을 바꿔 가며 잰 기록이 있다) · **inherited**(이전 셀·계획에서 가져왔고 이 셀에서 조정된 적 없다(손레버 포함)) · **negative-control**(비교를 위해 일부러 과잉·과소로 둔 값) · **engine-default**(설정하지 않았거나 엔진이 자동으로 정한 값) · **declared-requirement**(빼거나 바꾸면 실패가 관측된 필요조건(근거 = 그 실패의 W id 또는 실패를 기록한 artifacts/ 파일 헤더 — 값을 선언한 트리플렛 자신은 근거가 아니다))
- 현재지위(오진 · 권장 — **원래 주장**의 지위): **확증**(원래 주장이 참으로 확인됐다) · **반증**(원래 주장이 거짓으로 확인됐다(정정된 이해는 `해소` 칸에)) · **가설(강등)**(원래 주장(기전)이 확인되지 않아 가설로 내려왔다 — 처방이 아니다) · **미결**(원래 주장의 참 · 거짓을 아직 가르지 못했다)
<!-- /FACT:legend -->

## 0.8 comment
> 이 절이 답하는 질문: 위 규격에 들어가지 않지만 수신자에게 알려야 할 것이 있는가?

- (사실) 이 태그는 A/B 캠페인의 **B 팔(gpu-unlock 켬)** 측정에 묶여 있다. 같은 셀의 A 팔(순정) full 벤치도 있지만, 발행기가 셀당 판정 testlog 하나만 받아서 A testlog·A simlog 는 캠페인 증거 포인터에서 뺐다. 계보에는 깊이 1 로 남아 있다.
- (사실) 스윕 레그의 GuideLLM 인자 배열은 03 §3.4 에 발췌했다. 요청에 temperature 를 싣지 않아 서버 기본값(모델 `generation_config.json`: temperature 1.0 · top_k 64 · top_p 0.95 · 엔진 로그 기록)을 따랐고, GuideLLM seed 는 static 42 로 기록돼 있다. lite 레그(`lite_bench.sh` · docker 컨테이너 안 `vllm bench serve`)도 temperature 를 넘기지 않았다. 측정은 greedy 가 아니다.
- (사실) 자매 셀 C2(DFlash-2)는 이 태그에 싣지 않았다. full 벤치가 없고, 발행 승인은 C1 셀만 받았다.
- (의견) 호스트 커널 모듈 상태는 서빙 파일의 키가 아니라서 이름 꼬리로 적을 수 없다. 같은 이름의 태그가 다시 나오면 00 §0.2 의 호스트 조건부터 대조하길 권한다.

## 0.9 이름 꼬리
> 태그 이름의 결정론부(`<vllm>/<model>/<arch>/q·len·kv`)는 도구가 정한다. 꼬리는 이 셀을 **같은 q·len·kv 의 다른 셀과 가르는 노브**를 발행 Agent 가 골라 근거와 함께 적는 자리다(plan_26092908 §4.1 U5). 아래 표는 publish 때 기계가 낸 **후보**이고(강제 ✗), `continue` 가 draft `inputs/tail.json` 을 근거 대조한 뒤 확정 꼬리로 바꾼다. 같은 이름이 이미 있으면 끝에 발행 시각 `-t<YYMMDDHHMM>`(KST)이 붙는다.

<!-- FACT:name_tail -->
**확정 이름** `hint/0.35.0/muse-glimmer-1.5-30b-nvfp4/rtx4090-1g1n-main-native/qnvfp4a16-len131072-kvauto` — 꼬리 0토큰.

_빈 꼬리 — 발행 Agent 가 가르는 노브가 없다고 명시했다(`inputs/tail.json` = `[]`)._
<!-- /FACT:name_tail -->

> 이 절이 답하는 질문: 이 셀을 같은 q·len·kv 의 다른 셀과 가르는 노브는 무엇이며 그것을 이름 꼬리로 어떻게 적는가, 가르는 노브가 없으면 왜 빈 꼬리인가?

꼬리는 비워 둔다(`inputs/tail.json` = `[]`). 카탈로그에 결정론부가 같은 태그가 없다(같은 계열은 다른 HW·vLLM·양자화의 bf16 태그 1건뿐). 같은 q·len·kv 를 가질 자매 셀 C2 는 speculative-config 로 갈리지만, 이 셀 쪽은 그 키가 **없는** 것이라 file·key·value 근거를 적을 수 없다(`specoff` 미채택). `plenone`(이 모델에 PLE 키 자체가 없음)과 `graph`(엔진 기본값)는 어느 셀과도 이 셀을 가르지 않는다. 이 셀을 실제로 가르는 호스트 gpu-unlock 상태는 서빙 파일의 키가 아니라서 꼬리로 적지 않았다(0.2 (가)1).
