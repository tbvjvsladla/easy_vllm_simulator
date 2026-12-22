# 00 · 처음 읽는 hint 지도

<!-- FACT:header -->
| 항목 | 값 |
|---|---|
| 태그 | `hint/0.35.0/muse-glimmer-1.5-30b-nvfp4/rtx4090-1g1n-main-native/qnvfp4a16-len1048576-kvnvfp4-dflash15` |
| 형식 | `hint-payload/v7` · 이름 문법 `v7` |
| 생성(UTC · 주입) | 2026-12-22T14:28:58Z |
| 캠페인 · 셀 · 노드 · 모드 | camp-261222-muse-glimmer-ab(output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/sweep_index.json bench_knobs.campaign(측정 시점 활성 캠페인 · bench_preset)(재생 전용 대체)) · muse-glimmer-15-30b-len1048576-dflash2 · main · publication-replay |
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
| 자격 근거 | `output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/level_01/post_health_muse-glimmer-15-30b-len1048576-dflash2.json` · `output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/level_01/guidellm_muse-glimmer-15-30b-len1048576-dflash2.json` |
| 증거 등급(task_class) | full_benchmark |
| 측정 등급(bench_mode) | full |
| 셀 등급(cell_grade) | `full` — 성능 판정 · 부하 곡선 · 데이터셋 출처는 `03-benchmark.md` |
| 성능 판정(measurement.verdict) | `PASS` — 출처 output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/verdict.json(output · verdict_rule 출력) verdict |
<!-- /FACT:grade -->

<!-- FACT:lite_summary -->
<!-- /FACT:lite_summary -->

## 0.1 요약
> 이 절이 답하는 질문: 이 셀은 무엇을 서빙했고, 무엇이 결정적이었으며, 수신자는 무엇을 가장 조심해야 하는가?

Muse-Glimmer-1.5-30B-NVFP4(q nvfp4a16 · len 1048576 · 전역 13층 KV nvfp4 · DFlash-2 K=15 · CUDA graph)를 RTX 4090 1장 1노드에서 vLLM 0.35.0 릴리스 wheel 로 서빙했고, 합성 프롬프트 동시성 1 decode 는 280.17 t/s 다(GuideLLM full · 호스트 gpu-unlock 켬 · 실제 문장은 이보다 훨씬 느리다, 03 §3.5).
가장 비싼 벽은 4비트 KV 의 페이지 크기를 엉뚱한 백엔드로 계산해 1M 기동을 거부하는 것(W5)과 그래프 캡처의 더미 요청이 FA2 검사에 걸리는 것(W6)이었고, 둘 다 자체 런타임 패치로 넘었다(vLLM 0.35.0 전용 · 다른 버전에서는 import 에서 멈춘다).
가장 오해하기 쉬운 값은 `kv-cache-memory-bytes`(V5)다. 24 GiB 카드에서 1M 요청 하나가 간신히 들어가도록 맞춘 값이라 VRAM 여유가 거의 없고, 최솟값이나 최적값으로 확인된 것이 아니다.

## 0.2 유효맥락
<!-- FACT:context -->
| 항목 | 값 | 출처 |
|---|---|---|
| 모델 | muse-glimmer-1.5-30b-nvfp4 | sweep_index.meta(output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2) |
| HF repo | meta-models/Muse-Glimmer-1.5-30B-NVFP4 | 다운로드 기록 output/single/muse-glimmer-1.5-download-metadata.json(HF API repository · revision · lfs 이름·크기 6/6 체크포인트 일치 · sha256 은 다운로드 때의 대조 기록 · /app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4 → <manifest.nas_model_path>/meta-models/Muse-Glimmer-1.5-30B-NVFP4) |
| HF revision(체크포인트 git HEAD) | 10be8b0abc62ea899ac715f7d9ad29517b203604 | 다운로드 기록 output/single/muse-glimmer-1.5-download-metadata.json(HF API repository · revision · lfs 이름·크기 6/6 체크포인트 일치 · sha256 은 다운로드 때의 대조 기록 · /app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4 → <manifest.nas_model_path>/meta-models/Muse-Glimmer-1.5-30B-NVFP4) · 체크포인트 .git 없음 |
| base_model | meta-models/Muse-Glimmer-1.5-30B | 체크포인트 README base_model(/app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4 → <manifest.nas_model_path>/meta-models/Muse-Glimmer-1.5-30B-NVFP4) |
| base 슬러그 | muse-glimmer-1.5-30b | model(muse-glimmer-1.5-30b-nvfp4) − vocab quant_suffixes(naming.base_slug) |
| 양자화 | nvfp4a16 | naming-axis(q) — 측정 identity quantization 미관측(sweep_index.meta(output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2)) · q 축 = /app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4 → <manifest.nas_model_path>/meta-models/Muse-Glimmer-1.5-30B-NVFP4/config.json quantization_config(modelopt MIXED_PRECISION) quantized_layers 우세 W4A16_NVFP4 312/718 · vocab quant[nvfp4a16]←'modelopt-dominant:W4A16_NVFP4' — 인증서 quantization 이 N/A 라 명명 축 q(체크포인트 config 파생)를 옮겼다 |
| GPU | NVIDIA GeForce RTX 4090 | sweep_index.meta(output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2) |
| 토폴로지 · TP | single · TP=1 | sweep_index.meta(output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2) |
| 실행 평면 | docker | artifacts.plane_of |
| vLLM(측정 강식별 키 `vllm_version`) | 0.35.0 | sweep_index.meta(output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2) |

**명명 축** — 태그 이름 = 결정론부(vllm · model · arch · q · len · kv — 도구가 증거에서 파생 · 발행자 입력 ✗) + 꼬리(발행 Agent 가 고르고 서빙 설정 file · key · value 로 근거 대조 · 0.9) + 중복 시 timestamp.

| 축 | 값 | 출처 |
|---|---|---|
| 세그먼트 `vllm` | 0.35.0 | track=선택자 Dockerfile(docker history build-arg 관측) · ref=VLLM_REF 미관측 · version=docker history build-arg VLLM_VERSION · repo=VLLM_REPO 미관측 · sha=output/single/resolved.json upstream_delta.to_sha · exact_tag=미관측 · VLLM_VERSION=0.35.0(wheel 릴리스) |
| 세그먼트 `model` | muse-glimmer-1.5-30b-nvfp4 | 서빙 yaml model(output/single/configs/muse-glimmer-15-30b-len1048576-dflash2.yaml) · hf_repo=다운로드 기록 output/single/muse-glimmer-1.5-download-metadata.json(HF API repository · revision · lfs 이름·크기 6/6 체크포인트 일치 · sha256 은 다운로드 때의 대조 기록 · /app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4 → <manifest.nas_model_path>/meta-models/Muse-Glimmer-1.5-30B-NVFP4) · hf_repo(meta-models/Muse-Glimmer-1.5-30B-NVFP4) 마지막 성분 소문자 |
| 세그먼트 `arch` | rtx4090-1g1n-main-native | derived(hw·gpus_per_node·nodes·role·target·plane) |
| 세그먼트 `recipe` | qnvfp4a16-len1048576-kvnvfp4-dflash15 | derived(q·len·kv) + tail(agent · naming.tail[] 근거) |
| 축 `hw` | rtx4090 | output/single/manifest.yaml(manifest_contract 로더) gpu_model·gpus_per_node·nodes[] · 발행 노드 축(발행 인자 --node) · sweep meta gpu_model 일치 · target: output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/roofline.json gpu_model — 루브릭 계산 HW(측정 호스트 manifest) · 캠페인 camp-261222-muse-glimmer-ab 보존 · 이 셀은 그 캠페인에 미등록 로 타겟 선언 미관측(재생 전용 대체 · 선언 아님) · vocab hw[rtx4090]←'NVIDIA GeForce RTX 4090' |
| 축 `gpus_per_node` | 1 | output/single/manifest.yaml(manifest_contract 로더) gpu_model·gpus_per_node·nodes[] · 발행 노드 축(발행 인자 --node) · sweep meta gpu_model 일치 · target: output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/roofline.json gpu_model — 루브릭 계산 HW(측정 호스트 manifest) · 캠페인 camp-261222-muse-glimmer-ab 보존 · 이 셀은 그 캠페인에 미등록 로 타겟 선언 미관측(재생 전용 대체 · 선언 아님) |
| 축 `nodes` | 1 | output/single/manifest.yaml(manifest_contract 로더) gpu_model·gpus_per_node·nodes[] · 발행 노드 축(발행 인자 --node) · sweep meta gpu_model 일치 · target: output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/roofline.json gpu_model — 루브릭 계산 HW(측정 호스트 manifest) · 캠페인 camp-261222-muse-glimmer-ab 보존 · 이 셀은 그 캠페인에 미등록 로 타겟 선언 미관측(재생 전용 대체 · 선언 아님) |
| 축 `role` | main | output/single/manifest.yaml(manifest_contract 로더) gpu_model·gpus_per_node·nodes[] · 발행 노드 축(발행 인자 --node) · sweep meta gpu_model 일치 · target: output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/roofline.json gpu_model — 루브릭 계산 HW(측정 호스트 manifest) · 캠페인 camp-261222-muse-glimmer-ab 보존 · 이 셀은 그 캠페인에 미등록 로 타겟 선언 미관측(재생 전용 대체 · 선언 아님) |
| 축 `target` | native | output/single/manifest.yaml(manifest_contract 로더) gpu_model·gpus_per_node·nodes[] · 발행 노드 축(발행 인자 --node) · sweep meta gpu_model 일치 · target: output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/roofline.json gpu_model — 루브릭 계산 HW(측정 호스트 manifest) · 캠페인 camp-261222-muse-glimmer-ab 보존 · 이 셀은 그 캠페인에 미등록 로 타겟 선언 미관측(재생 전용 대체 · 선언 아님) · target_gpu 'NVIDIA GeForce RTX 4090' = 호스트 hw → native |
| 축 `plane` | docker | artifacts.plane_of → cell-env(IMAGE_TAG\|BUILD_DOCKERFILE) · vocab plane[docker]→'' |
| 축 `q` | nvfp4a16 | /app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4 → <manifest.nas_model_path>/meta-models/Muse-Glimmer-1.5-30B-NVFP4/config.json quantization_config(modelopt MIXED_PRECISION) quantized_layers 우세 W4A16_NVFP4 312/718 · vocab quant[nvfp4a16]←'modelopt-dominant:W4A16_NVFP4' |
| 축 `len` | 1048576 | 서빙 yaml max-model-len(output/single/configs/muse-glimmer-15-30b-len1048576-dflash2.yaml) |
| 축 `kv` | nvfp4 | 서빙 yaml kv-cache-dtype(output/single/configs/muse-glimmer-15-30b-len1048576-dflash2.yaml) · vocab kv[nvfp4]←'nvfp4' |
| 꼬리 `dflash15` | DFlash-2 투기 디코딩 · 드래프트 토큰 수 15 (투기 디코딩 없음 · 다른 K 와 가른다) | `output/single/configs/muse-glimmer-15-30b-len1048576-dflash2.yaml` · 키 `speculative-config.num_speculative_tokens` = `15` |
<!-- /FACT:context -->

> 이 절이 답하는 질문: 이 지도는 어떤 조건에서만 성립하며, 이 형상은 어떤 기전으로 버티고 다른 형상은 왜 실패했는가?

**(가) 이 결과를 이 조건에서만 성립하게 만든 것**

1. **24 GiB 단일 카드에 1M 의 KV 를 넣는다**: 가중치(드래프터 포함)가 16.88 GiB 를 쓰므로 KV 에 남는 자리가 작고, 전역 층 KV 를 4비트로 줄여야 1M 이 들어간다. 그 결과 1M 요청은 한 번에 하나이고 긴 입력 뒤 VRAM 여유는 81 MiB 다. VRAM 이 더 큰 카드라면 KV 를 bf16 으로 두어 4비트 경로와 패치 두 건(`kvalign` · `kvlen`)을 피할 수 있는지부터 본다(추론 · 시험하지 않았다). 근거: testlog_26122223_뮤즈글리머15_1M_SD_탐색 §정확성·긴 입력 · 엔진 로그 `output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/lite_engine_head_muse-glimmer-15-30b-len1048576-dflash2.log` L104 · L122.
2. **전체 어텐션은 13층뿐이고 KV 헤드가 2개다**: 컨텍스트에 비례해 커지는 KV 가 작아서 24 GiB 에서도 1M 이 성립한다. 전체 어텐션 층이 많은 모델에는 이 계산이 옮겨지지 않는다. 근거: plan_26122221_뮤즈글리머15_최대컨텍스트_서빙 §사실.
3. **FP4 네이티브 연산이 없는 카드(sm_89)이고 FP32 누산 제한이 풀려 있다**: 선형층은 Marlin 의 weight-only 경로로 돌고, 스텝의 86% 가 이 행렬곱이다. 호스트의 gpu-unlock 은 이 연산의 처리율을 2배로 만든다(W3). 순정 GeForce 에서 이 셀을 잰 기록은 없다. FP4 네이티브 GPU 에서는 커널 경로가 달라 속도와 병목을 다시 재야 한다. 근거: plan_26122221_44_00_뮤즈글리머15_1M_SD_디코딩_탐색 §근거 · testlog_26122216_뮤즈글리머15_B언락 §원시 연산.

**(나) 이 형상이 버티는 기전 대 다른 형상**

- 전부 bf16 KV — `kv-cache-dtype` · skip-layers · `block-size` · `attention-config` 와 패치 두 건이 다르다 — 전역 13층의 KV 만 컨텍스트에 비례해 커지므로 그 층만 4비트로 줄이면 1M 이 4.38 GiB 에 들어간다. bf16 으로는 투기 디코딩 없이 512K 까지 띄웠고 1M 은 계산으로만 배제했다 — 지위: 4비트 쪽은 확정(엔진 보고), bf16 1M 불가는 미결(기동 시도 없음) — plan_26122221_뮤즈글리머15_최대컨텍스트_서빙 §사실 · devlog_26122223_뮤즈글리머15_1M_SD_탐색 §경과
- block-size 미지정(k1) — `block-size` 가 64 이고 KV 바이트, 기본 백엔드 표기, 투기 디코딩의 샘플 방식, 패치 두 건도 다르다 — 섞인 dtype 의 층이 공유 페이지에 맞지 않아 단언에서 죽는다 — 단언 실패는 확정(엔진 로그), 층별 크기 해석은 가설 — testlog_26122223_뮤즈글리머15_1M_SD_탐색 §기동 실패와 해소
- `kvalign` 없음(k2 · k3) — 패치 두 건과 동시 요청 수, KV 바이트, 투기 디코딩의 샘플 방식이 다르고 k2 는 기본 백엔드 표기도 다르다 — 페이지 크기를 0번 층(Triton) 기준으로 계산해 필요량을 7.04 GiB 로 잡고 기동을 거부한다 — 확정(엔진 로그와 소스) — testlog_26122223_뮤즈글리머15_1M_SD_탐색 §기동 실패와 해소
- `kvlen` 없음(k4) — `kvlen` 과 투기 디코딩의 샘플 방식이 다르다 — 그래프 캡처의 더미 요청(KV 길이 1)이 FA2 의 검증 행 수 검사에 걸린다 — 확정(엔진 로그) — testlog_26122223_뮤즈글리머15_1M_SD_탐색 §기동 실패와 해소
- greedy 드래프트 + 표준 검증(k5) — 투기 디코딩의 샘플 방식만 다르다 — 기동은 하지만 수락 길이가 짧아(2.68 대 3.04) 느리다. 스텝 시간은 같다 — 확정(같은 프롬프트·시드 비교) — testlog_26122223_뮤즈글리머15_1M_SD_탐색 §실제 프롬프트 디코딩

## 0.3 벽 지도 요약
> 02-narrative.md §2.2 의 `kind: wall` 블록(과 §2.4 의 `kind: misdiagnosis` 블록)에서 기계가 생성한 표다(손저작 ✗ · 순서 = 넘은 순서). 원인·해소의 전문과 원문 발췌는 02 에 있다.

<!-- FACT:wall_map -->
| 순서 | id | 증상 | 해소 | 전이등급 | 검증 |
|---|---|---|---|---|---|
| 1 | W1 | v0.35.0 stock 모델 코드가 4bit 패킹 임베딩에 맞는 파라미터를 만들지 않는다(정적 분석 · 기동 실패는 관측 안 함) | 그 한 hunk 를 lazy finder 런타임 패치로 얹고 arm_patch.sh 로 무장 · 비전 부분은 미이식이라 language-model-only 로 서빙 | arch-invariant | 최종 서버 엔진 로그의 [muse_glimmer_patch] applied 서명(engine_final_len1048576-dflash2.log L44) |
| 2 | W2 | 벤치 판정 단계가 CUSTOM 모델 루트에서 실패(rc 2) | roofline.sh --nas-root 와 verdict_rule.sh --authority explore 를 직접 실행 · 스크립트 수정은 후속 | arch-invariant | testlog_26122223_뮤즈글리머15_1M_SD_탐색 §Full bench (직접 실행한 6건 PASS) |
| 3 | W3 | GeForce RTX 4090 의 FP32 누산 BF16 mma 처리율이 FP16 누산의 절반 | 호스트 gpu-unlock 커널 모듈 + 부팅 인자 + 냉부팅(사람 수행) | arch-locked | testlog_26122216_뮤즈글리머15_B언락 §원시 연산 (mma f32 누산 179.4 → 351.5~359.1) |
| 4 | W4 | 1M + 전역 nvfp4 KV + 슬라이딩 bf16 KV 기동이 KV 배치 단계의 단언에서 종료 | block-size 256 | arch-scaled | testlog_26122223_뮤즈글리머15_1M_SD_탐색 §기동 실패와 해소 (k2 부터 이 단언이 나오지 않음) |
| 5 | W5 | 1M 요청 한 건의 KV 필요량이 7.04 GiB 로 계산돼 기동 거부(k2 · k3 두 번) | 런타임 패치 kvalign — 페이지 크기 계산에 FLASHINFER 백엔드를 쓴다(vllm.platforms.interface · 자체 수정) | arch-scaled | 최종 서버 엔진 로그 GPU KV cache size 1,077,135 tokens · 1.03x (engine_final_len1048576-dflash2.log L122) |
| 6 | W6 | KV 배치를 통과한 뒤 CUDA graph 캡처에서 ValueError 로 종료 | 런타임 패치 kvlen — 디코드 행 수보다 짧은 KV 길이를 행 수로 올린다(vllm.v1.attention.backends.flashinfer · 자체 수정) | arch-scaled | 최종 서버 엔진 로그 Graph capturing finished in 2 secs (engine_final_len1048576-dflash2.log L138) · testlog_26122223_뮤즈글리머15_1M_SD_탐색 §정확성·긴 입력 |

**오진 · 정정**(02 §2.4 — 현재지위가 `가설(강등)` 인 기전은 처방이 아니다)

| id | 증상 | 현재지위 | 검증 |
|---|---|---|---|
| M1 | 탐색 초기에 투기 디코딩 한 스텝이 약 37 ms 라고 계산해 스텝 오버헤드가 크다고 보았다 | 반증 | plan_26122221_44_00_뮤즈글리머15_1M_SD_디코딩_탐색 §근거 · testlog_26122223_뮤즈글리머15_1M_SD_탐색 §실제 프롬프트 디코딩 (스텝 23.04 ms) |
| M2 | 399,328 · 1,038,453 토큰 입력에서 심어 둔 문장 5개를 하나도 찾지 못한 것으로 나왔다(0/5) | 반증 | testlog_26122223_뮤즈글리머15_1M_SD_탐색 §정확성·긴 입력 (99,277 · 399,328 · 1,038,453 토큰 5/5) |
| M3 | 긴 컨텍스트 시험의 396K · 820K 행이 `cold` 로 표시돼 캐시 없는 첫 응답 시간처럼 보인다 | 반증 | testlog_26122223_뮤즈글리머15_1M_SD_탐색 §정확성·긴 입력 |
| M4 | full bench 의 측정값이 루프라인의 토큰 상한(R_token)을 넘는다 | 반증 | testlog_26122223_뮤즈글리머15_1M_SD_탐색 §Full bench |
<!-- /FACT:wall_map -->

## 0.4 결정론 해소값
<!-- FACT:resolved -->
| 항목 | 값 | 출처 |
|---|---|---|
| vLLM 빌드 입력(종류) | wheel | naming.vllm_build_input |
| vLLM 빌드 입력(ref) | 0.35.0 | VLLM_REF 미관측 |
| vLLM 빌드 계보 SHA(40자) | 4cc0dd4cb95e7cbe783e2532778520cfda95b914 | output/single/resolved.json upstream_delta.to_sha |
| 직전 릴리스(prev_release) | 해당 없음 — 릴리스 태그 빌드(이름 = 릴리스 자체 · `<직전 릴리스>-g<sha>` 는 커밋 핀에만) · 관측: 업스트림 델타 from_ref `v0.26.0`(이 빌드가 올라온 이전 릴리스) | output/single/resolved.json upstream_delta.from_ref(해소 기록) |
| vLLM 엔진 자기보고(엔진 로그 기동 배너) | 0.35.0 | output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/lite_engine_head_muse-glimmer-15-30b-len1048576-dflash2.log:37 — 측정 캡처에 기록된 값 · 현재 serve 세션 경계 미관측 — 누적 로그의 기동 epoch 귀속 미검증 · 같은 값의 다른 로그 3건 · 지위 `measurement-capture-unbound` |
| 인증서 `vllm_version`(강한 일치 키) | 미관측 | 생산자 `absent` · 인증서 vllm_version 없음 |
| vLLM 설치 distribution 메타(출처별 관측 · 다운로드 wheel 증명 아님) | 0.35.0 | 빌드 원장(docker-image(main-local):sha256:1491a73b3a995cfa384661124e55b7c7d5dc00dbd0e2d9c142c95f25832f89fe:/opt/easy-vllm/build_ledger.json · 빌드 시 원장(후속 이미지 층은 별도 관측) · measured(build-time, in-image)) vllm.dist_version(빌드 시점 measured · 이미지 안 배포 메타) |
| 체크포인트 revision(HF · git HEAD) | 10be8b0abc62ea899ac715f7d9ad29517b203604 | 다운로드 기록 output/single/muse-glimmer-1.5-download-metadata.json(HF API repository · revision · lfs 이름·크기 6/6 체크포인트 일치 · sha256 은 다운로드 때의 대조 기록 · /app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4 → <manifest.nas_model_path>/meta-models/Muse-Glimmer-1.5-30B-NVFP4) · 체크포인트 .git 없음 |
| 빌드 트랙 | wheel | artifacts 선택자(build-ledger.dockerfile) |
| Dockerfile(선택자) | Dockerfile | build-ledger.dockerfile |
| vLLM 저장소 | 미관측 | 미관측 |
| 이미지 태그 | easy-vllm:0.35.0-cu134-x86_64-wheel | 셀 env(output/single/envs/.env.muse-glimmer-15-30b-len1048576-dflash2) IMAGE_TAG |
| 이미지 digest | sha256:1491a73b3a995cfa384661124e55b7c7d5dc00dbd0e2d9c142c95f25832f89fe | sweep_index.meta.image_digest(measured(docker inspect .Image)) |
| torch | 2.14.0a0+b2c75dd | docker image inspect Config.Env PYTORCH_VERSION |
| CUDA | 13.4.1.012 | docker image inspect Config.Env CUDA_VERSION |
| NGC 베이스 | 26.09 | docker image inspect Config.Env NVIDIA_PYTORCH_VERSION |
| CPU arch | amd64 | docker image inspect Architecture |
| 드라이버 | 620.70.06 | sweep_index.meta.driver_version(output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2 · 측정 시 조립 — sweep_bench.sh 가 manifest 에서 읽는다) (manifest 선언 옮김) |
| 드라이버(노드별 관측) | 이 측정에 결속된 노드별 입력 미관측 | 이 측정에 결속된 노드별 구조화 관측 입력 없음(다른 시점 관측의 부재를 뜻하지 않음) |
| ⚠ 드라이버 관측 ≠ 선언 | 대조 불가 — 선언 620.70.06 · 이 측정에 결속된 관측 입력 없음 | 선언: sweep_index.meta.driver_version(output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2 · 측정 시 조립 — sweep_bench.sh 가 manifest 에서 읽는다) (manifest 선언 옮김) |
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

(1) **빌드 트랙 wheel**: 이 탐색은 131K 셀과 같은 기존 이미지를 재사용했고 재빌드하지 않았다. wheel 로 정한 사유는 해소 기록 `output/single/resolved.json` 의 `build_track.rationale` 에 있다: torch 2.14.0 이 NGC 빌드 버전 `2.14.0a0+b2c75dd` 와 접두어가 맞고, x86_64 용 wheel `vllm-0.35.0-cp38-abi3-manylinux_2_28_x86_64.whl` 이 실재한다(`--no-deps` 설치 · 최종 중재는 스모크). 다른 트랙이 필요한지는 네 vLLM 목표에 대해 upstream-version-watch 의 해소로 다시 판정한다. 커널 교체를 위한 소스빌드·포크 핀은 측정 근거가 없어 시도하지 않았다(R8).
(2) **vLLM 버전 문자열**: 빌드 입력 = build-arg `VLLM_VERSION=0.35.0`(docker history 관측 · 릴리스 wheel) · 계보 SHA `4cc0dd4cb95e7cbe783e2532778520cfda95b914` = `output/single/resolved.json` 의 선언(해소 기록) · 엔진 기동 배너 0.35.0 = 엔진 자기보고 · 배포 메타 0.35.0 = 이미지 안 빌드 원장 · 인증서 `vllm_version` 은 인증서가 없어(explore 판정) 미관측이다. 재현은 릴리스 태그 `v0.35.0`(또는 위 40자 SHA)로 한다.
(3) **arch-locked**: CPU arch amd64(`uname -m`) · GPU sm_89 GeForce(`nvidia-smi --query-gpu=name,compute_cap`) · 호스트 드라이버 620.70.06 계열(`nvidia-smi`) · 호스트 gpu-unlock 상태(`journalctl -k -b` 의 `gpu_unlock: unlocked` · 원시 mma 로 FP32 누산 2배 확인 · testlog_26122216_뮤즈글리머15_B언락 §원시 연산). FlashInfer 의 4비트 KV 읽기 경로도 카드 세대에 묶인다(엔진 로그 `arch=sm89`).
(4) **선언 대 관측**: 드라이버 620.70.06 은 manifest 선언이 측정 색인으로 옮겨진 값이고 이 측정에 결속된 관측은 없다. 앞선 계획은 같은 값을 확인한 사실로 적었다(plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §2. 확인한 사실). 이미지 CUDA 13.4.1.012 는 이미지 환경변수의 관측이다. 벤치 리포트 환경표의 `cuda_version 135` 는 이미지 값이 아니므로 서빙 이미지의 CUDA 는 위 표를 쓴다.
(5) **표가 미관측으로 둔 좌표**: 호스트 kernel 7.0.0-48 · RAM 31218 MiB(plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §2. 확인한 사실) · GPU 24564 MiB · 전력 상한 450 W(testlog_26122211_뮤즈글리머15_vLLM0.35.0_A기준선 §환경) · 드래프터 리비전 `29586efd3008f8df8f0c6fd573ec283e3cd85e43`(같은 절) · 인터커넥트 해당 없음(단일 노드) · 호스트 OS 는 Ubuntu 26.04.1(`docs/request/request_26122212_gpu_unlock_설치와_B단계_부팅.md` 의 대상 줄 · 이 계보 목록 밖의 문서다). gpu-unlock 설치는 이 배포판의 dracut 문제와 얽힌다(plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §9. 위험).
(6) **의존 핀**: NGC `nvcr.io/nvidia/pytorch:26.09-py3`(Dockerfile FROM) · `RAY_REQUIREMENT=ray==2.48.0` · `VLLM_MANYLINUX=manylinux_2_28`(Dockerfile ARG) · `flashinfer-python==0.7.6.post1` · `compressed-tensors==0.20.1` · `nvidia-cutlass-dsl[cu13]==4.8.0` · `xgrammar==0.2.9`(requirements.txt). 모두 vLLM 0.35.0 공유 이미지의 기본값이고 이 모델을 위해 더한 핀은 없다. 다만 이 셀은 FlashInfer 의 4비트 KV 디코드 경로를 실제로 타므로, FlashInfer 버전이 바뀌면 `kvalign` · `kvlen` 이 여전히 필요한지와 정확성을 다시 본다.

## 0.5 서빙 노브와 값의 지위
> 01-artifacts.md §1.3 의 `kind: value-status` 블록에서 기계가 생성한 요약이다. 지위가 `tuned` · `declared-requirement` 가 아닌 값은 **이 셀에서 조정된 적도, 빼면 깨진다고 확인된 적도 없다**. 필요조건으로 복사하지 마라. `declared-requirement` 는 빼거나 바꾸면 실패가 관측된 값이다(근거의 W id · artifacts 헤더를 보고 네 환경에서도 그 실패 조건이 성립하는지 판단한다).

<!-- FACT:knob_status -->
노브 11개 — `tuned` 2 · `inherited` 8 · `declared-requirement` 1.

| 노브 | 값 | 지위 | 근거 | id |
|---|---|---|---|---|
| `gpu-memory-utilization` | 0.95 | inherited | 131K 셀에서 승계 · 바꿔 잰 기록 없음 · KV 를 절대 바이트로 주면 엔진이 이 설정을 KV 산정에 쓰지 않는다(엔진 로그 L121) | V1 |
| `max-model-len` | 1048576 | inherited | 모델 한도(max_position_embeddings)이자 사람이 정한 목표 · 손레버 · 1M 형상에서 다른 길이는 비교하지 않았다 | V2 |
| `max-num-seqs` | 4 | inherited | 손레버 · k2·k3 에서 1 로 낮췄다가 k4 부터 4 로 되돌렸다 · 속도나 메모리로 비교해 고른 값이 아니다 | V3 |
| `language-model-only` | true | inherited | 131K 셀에서 승계 · 런타임 패치가 텍스트 경로만 다룬다(비전 hunk 미이식) · 빼고 띄운 시도는 없다 | V4 |
| `kv-cache-memory-bytes` | 4700000000 | tuned | 기동 시도마다 4.4e9 · 4.2e9 · 4.6e9 · 4.7e9 로 바꿨고 이 값에서 엔진이 1,077,135 토큰(1M 요청 1.03배)을 보고 · kvalign 이 들어간 뒤 더 작은 값은 시험하지 않았으므로 최솟값이라는 뜻이 아니다 | V5 |
| `max-num-batched-tokens` | 2048 | inherited | 손레버 · k1 부터 같은 값이고 바꿔 잰 기록 없음 · 엔진은 투기 디코딩에 최적이 아닐 수 있다고 경고한다(엔진 로그 L51) | V6 |
| `speculative-config` | {"method":"dflash","model":"/app/models/meta-models/Muse-Glimmer-1.5-30B-NVFP4-assistant","num_speculative_tokens":15,"attention_backend":"TRITON_ATTN","kv_cache_dtype":"bfloat16","draft_sample_method":"probabilistic","rejection_sample_method":"block"} | tuned | 토큰 수 15·10·7 과 샘플 방식 넷을 비교해 골랐다(R1~R4) · 블록 검증의 추가 이득은 구분되지 않는다(R2) · attention_backend 와 kv_cache_dtype 은 비교 없이 예방으로 명시했다 | V7 |
| `kv-cache-dtype` | nvfp4 | inherited | 1M 을 24 GiB 카드에 담기 위해 계획에서 정한 값(모델 카드의 전역 층 KV 학습 형식) · 1M 에서 다른 dtype 으로 띄워 본 기록은 없다(Q4) | V8 |
| `kv-cache-dtype-skip-layers` | ["sliding_window"] | inherited | 모델 카드가 로컬 39층 KV 를 BF16 으로 학습했다고 적어 슬라이딩 층을 4비트에서 뺐다 · 빼지 않고 띄운 기록은 없다 | V9 |
| `block-size` | 256 | declared-requirement | 지정하지 않으면(64) KV 배치 단언에서 죽는다(W4) · 256 보다 작은 다른 값은 시험하지 않았다 | V10 |
| `attention-config` | {"backend":"FLASHINFER","backend_per_kind":{"sliding_window":"TRITON_ATTN"}} | inherited | nvfp4 KV 를 읽는 FlashInfer 를 전역 층에, FA2 가 느리다는 보고(vllm#75819) 때문에 Triton 을 슬라이딩 층에 둔 계획값 · k3 에서 기본 백엔드 표기를 바꿨지만 결과는 같았다 · 배치별 속도 비교 없음 | V11 |
<!-- /FACT:knob_status -->

> 이 절이 답하는 질문: 이 레시피를 다른 환경으로 옮길 때 어떤 노브를 먼저 다시 재야 하고, 어떤 노브는 빼면 깨지는가?

① **다시 도출할 값(arch-scaled)**: `kv-cache-memory-bytes`(V5) — 엔진 로그의 `GPU KV cache size` 토큰 수가 목표 컨텍스트를 넘는 바이트를 찾고, 긴 입력을 실제로 넣은 뒤의 VRAM 여유까지 확인한다(이 셀은 기동 직후보다 긴 입력 뒤가 더 찼다). `max-model-len`(V2) · `max-num-seqs`(V3) · `gpu-memory-utilization`(V1)은 카드 VRAM 과 대표 요청 길이로 다시 정한다.
② **빼면 깨지는 값**: `block-size`(V10) — 지정하지 않으면 KV 배치 단언에서 죽는다(W4). 노브는 아니지만 런타임 패치 `kvalign`(W5)과 `kvlen`(W6)도 빼면 기동하지 않는다. `kv-cache-dtype`(V8) · skip-layers(V9) · `attention-config`(V11)는 빼서 실패를 본 값이 아니지만 이 패치들의 전제이므로 한 묶음으로 옮긴다.
③ **승계·손으로 고른 값**: `max-num-seqs`(V3) · `max-num-batched-tokens`(V6) · `gpu-memory-utilization`(V1) · `language-model-only`(V4) 는 비교해 고른 값이 아니다. 최적이라는 뜻이 아니며, `max-num-batched-tokens` 는 엔진이 투기 디코딩에 최적이 아닐 수 있다고 경고했다. `speculative-config`(V7)는 비교해 골랐지만 블록 검증의 추가 이득은 확인되지 않았다(Q2).

## 0.6 재검증 · 라우팅
- 이 자료를 `vllm-recipe-explorer` 인터뷰의 **warm-start 근거로만** 투입하고, 평소대로 plan-gate → 레시피 수렴 → 스모크 게이트를 그대로 밟아라(가속이지 우회 ✗).

> 이 절이 답하는 질문: 다른 환경(다른 HW · 다른 vLLM 버전 · 다른 노드 수)에서 이 지도를 쓸 때 무엇부터, 어떤 순서로 확인해야 하며, 실패하면 어디로 돌리는가?

1. **vLLM 버전 — 세 패치가 아직 필요한가**: 목표 버전 소스에서 세 곳을 본다. `vllm/model_executor/models/muse_glimmer.py` 의 `embed_tokens = VocabParallelEmbedding(` 이 `quant_config=` 를 넘기는가 · `vllm/platforms/interface.py` 가 여전히 `_align_heterogeneous_kv_block_size(vllm_config, backend_classes[0])` 를 부르는가 · `vllm/v1/attention/backends/flashinfer.py` 의 다중 토큰 디코드가 짧은 KV 길이를 거부하는가. → 고쳐졌으면 그 hunk 를 뺀다 / 그대로면 그 버전 원문에 맞춰 다시 쓴다(이 파일은 다른 버전에서 `ImportError` 로 멈춘다) / 코드 모양이 바뀌었으면 해당 벽(W1 · W5 · W6)은 폐기하고 다시 진단한다.
2. **기동 성공 판정**: `curl -s -o /dev/null -w '%{http_code}' http://<node:main>:<SERVING_PORT>/health` = 200 과 `/v1/chat/completions` 1회 응답, 그리고 엔진 로그의 `[arm_patch] runtime patch armed` 한 줄과 `[muse_glimmer_patch] applied:` 세 줄(kvalign · embed_tokens · kvlen). → 모두 있으면 다음으로 / 서명이 없으면 무장 경로(`arm_patch.sh` · `CONFIG_FILE`)를 확인한다 / 기동 중 죽으면 02 §2.2 의 서명과 대조한다.
3. **KV 와 VRAM**: 엔진 로그의 `GPU KV cache size` 가 목표 컨텍스트 이상인지 보고, 목표에 가까운 길이의 입력을 실제로 넣은 뒤 `nvidia-smi` 로 여유를 확인한다. → 여유가 있으면 진행 / 모자라면 `max-model-len` 과 KV 바이트를 함께 낮춘다. 필요량이 예상보다 크게 나오면 KV 를 늘리기 전에 W5 를 의심한다.
4. **정확성**: 긴 입력에 심은 문장 회수와 짧은 정답 시험을 돌린다. 출력 한도는 추론 길이를 감안해 넉넉히 둔다(M2 · 이 셀은 6000). → 회수가 되면 채택 / 안 되면 `finish` 가 `length` 인지부터 보고, 아니면 4비트 KV 를 쓰지 않는 형상으로 돌아간다. 그래프 캡처가 끝난 뒤 `kvlen: raised KV lengths` 가 새로 찍히면 조사한다(W6).
5. **호스트 메모리 안전 예산**: 노드 MemTotal 과 산식(가중치 + 기동 여유 + 밴드 · plan_26122201_Muse_Glimmer_1.5_gpu_unlock_AB_캠페인 §9. 위험)을 대조한 뒤 선언하고 기동한다. 이 셀의 원장 선언은 floor 23026 MiB · overhead 8192 MiB 였다(01 §1.4). → 여유가 있으면 기동 / 없으면 기동하지 않는다.
6. **속도**: 실제로 쓸 문장으로 잰다. 투기 디코딩의 속도는 내용과 샘플링에 따라 크게 달라 합성 프롬프트 수치로 예측할 수 없다(03 §3.5). → 기대에 못 미치면 수락 길이와 스텝 시간을 나눠 본다.

실패 신호별 행선지:
- 빌드·버전 핀 문제(패치 대상 원문 부재 · wheel 해소) → `upstream-version-watch`
- 서빙 설정·KV·노브 문제 → `vllm-recipe-explorer`
- 성능 기대 이하 → `adversarial-benchmark`
- 노드·호스트 상태(드라이버 · 커널 모듈 · RAM 예산) 문제 → `terraforming_node`

## 0.7 메타
<!-- FACT:meta -->
| 항목 | 값 |
|---|---|
| 태그 | `hint/0.35.0/muse-glimmer-1.5-30b-nvfp4/rtx4090-1g1n-main-native/qnvfp4a16-len1048576-kvnvfp4-dflash15` |
| 형식 | `hint-payload/v7` |
| 앵커 | `PROVENANCE.json` — 봉인 때 hint 브랜치 페이로드 커밋에 묶인다 |
| 캠페인 · 셀 · 노드 | camp-261222-muse-glimmer-ab(output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/sweep_index.json bench_knobs.campaign(측정 시점 활성 캠페인 · bench_preset)(재생 전용 대체)) · muse-glimmer-15-30b-len1048576-dflash2 · main |
| 발행 모드 | publication-replay |
| 발행 토픽 | muse_glimmer_15_30b_len1048576_dflash2 |
| work-manifest | docs/_evidence/muse_glimmer_15_30b_len1048576_dflash2.work-manifest.json |
| 증거 등급(task_class) | full_benchmark |
| 승인 출처 | cli:--approved-by |
| 승인 시각(UTC) | 2026-12-22T14:57:56Z |
| 승인 발화(전사) | 운영자: 브랜치는 로컬 커밋만, hint 태그는 push 진행 지시 |
| 현행 full 정의 충족(측정 등급) | 예 · 이 측정의 반복 3 · 정의 출처 `.claude/rules/docs.md:42`(03 §3.5) |
| 독립 사실 검증(발행 전) | 통과 — 검증자 `독립 사실 검증 Agent`(저작자 `발행 Agent(저작)` 아님) · 주장 214건 · 지적 6건 중 고침 6건 · 열림 0 · 2026-12-22T15:55:48Z |
<!-- /FACT:meta -->

<!-- FACT:missing -->
**결손** — 발행을 막지 않고 기재한다(부재와 실패는 다른 사실이다 · 차단은 양성 검출만).

| 코드 | 뜻 | 이 셀의 사유 |
|---|---|---|
| `HINT_MISSING_CAMPAIGN_INSTANCE` | 캠페인 인스턴스를 읽지 않았다(발행 기록 재생 — purge · 캠페인 밖 측정 · 보존됐으나 재생 모드라 읽지 않음 중 어느 쪽인지는 이 셀의 사유) — 셀 lockset·config·cell.status·journey·grounding 이 이 페이로드에 없다. 값의 지위와 여정 한 줄은 문서(testlog·devlog) 서사에서만 복원된다. | 측정 시점 활성 캠페인 camp-261222-muse-glimmer-ab 은 campaigns/ 에 보존돼 있으나 이 셀은 그 캠페인에 등록돼 있지 않다 — 셀 인스턴스 부재(output/single/benchlog/sweep_muse-glimmer-15-30b-len1048576-dflash2/sweep_index.json bench_knobs.campaign(측정 시점 활성 캠페인 · bench_preset)) |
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

- (사실) 이 셀은 캠페인에 등록하지 않고 탐색으로 잰 것이라 발행 기록 재생 방식으로 발행했다. 같은 모델의 131K 셀(투기 디코딩 없음)은 따로 발행된 태그가 있다.
- (사실) 탐색은 `x-pb` 라는 이름으로 했고, 발행 전에 최종 이름으로 떠 있는 서버에서 full bench 를 다시 쟀다. 실제 문장 비교와 정확성 시험은 `x-pb` 와 최종 서버에서 나눠 했다. 두 yaml 은 머리 주석만 다르고 패치는 같다.
- (사실) GSM8K 200문항은 greedy 로 196개를 맞혔고 131K 기준은 195개다. 긴 입력에 심은 문장 5개는 99,277 · 399,328 · 1,038,453 토큰에서 모두 찾았다. 길이마다 한 건씩이라 회수율 통계가 아니다(testlog_26122223_뮤즈글리머15_1M_SD_탐색 §정확성·긴 입력).
- (사실) VRAM 감시기가 있어도 이 셀에서는 보호하지 못한다. 선언 예산에 여유를 더한 발동선이 카드 전체와 같다(devlog_26122223_뮤즈글리머15_1M_SD_탐색 §상태).
- (의견) 1M 이 꼭 필요하지 않으면 컨텍스트를 줄여 VRAM 여유를 확보하는 편이 안전하다.

## 0.9 이름 꼬리
> 태그 이름의 결정론부(`<vllm>/<model>/<arch>/q·len·kv`)는 도구가 정한다. 꼬리는 이 셀을 **같은 q·len·kv 의 다른 셀과 가르는 노브**를 발행 Agent 가 골라 근거와 함께 적는 자리다(plan_26092908 §4.1 U5). 아래 표는 publish 때 기계가 낸 **후보**이고(강제 ✗), `continue` 가 draft `inputs/tail.json` 을 근거 대조한 뒤 확정 꼬리로 바꾼다. 같은 이름이 이미 있으면 끝에 발행 시각 `-t<YYMMDDHHMM>`(KST)이 붙는다.

<!-- FACT:name_tail -->
**확정 이름** `hint/0.35.0/muse-glimmer-1.5-30b-nvfp4/rtx4090-1g1n-main-native/qnvfp4a16-len1048576-kvnvfp4-dflash15` — 꼬리 1토큰.

| 토큰 | 뜻 | 근거(서빙 설정) |
|---|---|---|
| `dflash15` | DFlash-2 투기 디코딩 · 드래프트 토큰 수 15 (투기 디코딩 없음 · 다른 K 와 가른다) | `output/single/configs/muse-glimmer-15-30b-len1048576-dflash2.yaml` · 키 `speculative-config.num_speculative_tokens` = `15` |
<!-- /FACT:name_tail -->

> 이 절이 답하는 질문: 이 셀을 같은 q·len·kv 의 다른 셀과 가르는 노브는 무엇이며 그것을 이름 꼬리로 어떻게 적는가, 가르는 노브가 없으면 왜 빈 꼬리인가?

꼬리는 `dflash15` 하나다. 같은 q·len·kv 로 투기 디코딩을 끄거나 드래프트 토큰 수를 바꾼 셀(K=10 · K=7)과 가르는 노브이고, 근거는 서빙 yaml 의 `speculative-config.num_speculative_tokens` 다. 드래프트 샘플 방식도 형제 후보를 가르지만 이름에는 넣지 않고 01 §1.3(V7)에 적었다. `plenone`(이 모델에 PLE 키가 없음)과 `graph`(엔진 기본값)는 이 셀을 다른 셀과 가르지 않아 쓰지 않았다.
