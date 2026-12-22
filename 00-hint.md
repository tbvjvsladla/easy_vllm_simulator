# 00 · 처음 읽는 hint 지도

<!-- FACT:header -->
| 항목 | 값 |
|---|---|
| 태그 | `hint/0.35.0/inkling-2-mini/gb10-1g1n-main-native/qnvfp4-len1048576-kvbf16-draftall-wide1` |
| 형식 | `hint-payload/v7` · 이름 문법 `v7` |
| 생성(UTC · 주입) | 2026-12-22T11:08:57Z |
| 캠페인 · 셀 · 노드 · 모드 | 캠페인 밖(`_bootstrap` · output/single/benchlog/sweep_261218_inkling-combo/sweep_index.json bench_knobs.campaign = null · campaign_pins_note '활성 캠페인 없음(_bootstrap)'(측정 시점 ACTIVE 해소 · repeat_axis)) · inkling-combo · main · publication-replay |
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
| 자격 근거 | `output/single/benchlog/sweep_261218_inkling-combo/level_01/post_health_inkling-combo.json` · `output/single/benchlog/sweep_261218_inkling-combo/level_01/guidellm_inkling-combo.json` |
| 증거 등급(task_class) | full_benchmark |
| 측정 등급(bench_mode) | full |
| 셀 등급(cell_grade) | `full` — 성능 판정 · 부하 곡선 · 데이터셋 출처는 `03-benchmark.md` |
| 성능 판정(measurement.verdict) | `PASS` — 출처 output/single/benchlog/sweep_261218_inkling-combo/verdict.json(output · verdict_rule 출력) verdict |
<!-- /FACT:grade -->

<!-- FACT:lite_summary -->
<!-- /FACT:lite_summary -->

## 0.1 요약
> 이 절이 답하는 질문: 이 셀은 무엇을 서빙했고, 무엇이 결정적이었으며, 수신자는 무엇을 가장 조심해야 하는가?

Inkling 2 Mini를 GB10 한 대에서 vLLM 빌드 입력 v0.35.0, 혼합 정밀도, 길이 1048576, BF16 KV와 DSpark로 서빙했으며 동시성 1의 decode는 40.6 t/s다.
첫 기동의 vision PTX JIT 오류 뒤 CUDA compat 경로와 eager 적재를 함께 적용해 재기동했다(W1); 두 변화의 효과는 분리되지 않았다.
KV 바이트(V4)는 현재 설정의 승계 후보이며 측정 당시 설정 파일의 바이트는 미확인이다. acceptance length는 판정점 직접 측정이 아니라 lite warm 승계값이다.

## 0.2 유효맥락
<!-- FACT:context -->
| 항목 | 값 | 출처 |
|---|---|---|
| 모델 | inkling-2-mini | sweep_index.meta(output/single/benchlog/sweep_261218_inkling-combo) |
| HF repo | 미관측 | 체크포인트 .git/config 부재(/app/models/Inkling-2-Mini → <manifest.custom_model_paths.Inkling-2-Mini>) — HF repo 미관측 |
| HF revision(체크포인트 git HEAD) | 미관측 | 체크포인트 .git/HEAD 부재(/app/models/Inkling-2-Mini → <manifest.custom_model_paths.Inkling-2-Mini>) — revision 미관측 |
| base_model | thinkingmachines/Inkling-2-Mini-Base | 체크포인트 README base_model(/app/models/Inkling-2-Mini → <manifest.custom_model_paths.Inkling-2-Mini>) |
| base 슬러그 | inkling-2-mini | model(inkling-2-mini) − vocab quant_suffixes(naming.base_slug) |
| 양자화 | nvfp4 | naming-axis(q) — 측정 identity quantization 미관측(sweep_index.meta(output/single/benchlog/sweep_261218_inkling-combo)) · q 축 = /app/models/Inkling-2-Mini → <manifest.custom_model_paths.Inkling-2-Mini>/config.json quantization_config quant_method=modelopt quant_algo=NVFP4 · vocab quant[nvfp4]←'modelopt:NVFP4' — 인증서 quantization 이 N/A 라 명명 축 q(체크포인트 config 파생)를 옮겼다 |
| GPU | NVIDIA GB10 | sweep_index.meta(output/single/benchlog/sweep_261218_inkling-combo) |
| 토폴로지 · TP | single · TP=1 | sweep_index.meta(output/single/benchlog/sweep_261218_inkling-combo) |
| 실행 평면 | docker | artifacts.plane_of |
| vLLM(측정 강식별 키 `vllm_version`) | 0.35.0 | sweep_index.meta(output/single/benchlog/sweep_261218_inkling-combo) |

**명명 축** — 태그 이름 = 결정론부(vllm · model · arch · q · len · kv — 도구가 증거에서 파생 · 발행자 입력 ✗) + 꼬리(발행 Agent 가 고르고 서빙 설정 file · key · value 로 근거 대조 · 0.9) + 중복 시 timestamp.

| 축 | 값 | 출처 |
|---|---|---|
| 세그먼트 `vllm` | 0.35.0 | track=선택자 Dockerfile.source-build(docker history build-arg 관측) · ref=docker history build-arg VLLM_REF · version=VLLM_VERSION 미관측 · repo=docker history build-arg VLLM_REPO · sha=빌드 원장(docker-image(main-local):sha256:0b2c656c76b461782bb1cb50d89fdbb4b8f6bc57a46409432efe22a018f265ef:/opt/easy-vllm/build_ledger.json · 빌드 시 원장(후속 이미지 층은 별도 관측) · measured(build-time, in-image)) vllm.git_sha(resolved.json 미바인딩 또는 to_sha 없음) · exact_tag=미관측 · VLLM_REF=v0.35.0(업스트림 릴리스 태그 · v 제거) |
| 세그먼트 `model` | inkling-2-mini | 서빙 yaml model(output/single/configs/inkling-combo.yaml) · model_path basename(Inkling-2-Mini) 소문자 = 인증서 model 키 규칙 |
| 세그먼트 `arch` | gb10-1g1n-main-native | derived(hw·gpus_per_node·nodes·role·target·plane) |
| 세그먼트 `recipe` | qnvfp4-len1048576-kvbf16-draftall-wide1 | derived(q·len·kv) + tail(agent · naming.tail[] 근거) |
| 축 `hw` | gb10 | output/single/manifest.yaml(manifest_contract 로더) gpu_model·gpus_per_node·nodes[] · 발행 노드 축(발행 인자 --node) · sweep meta gpu_model 일치 · target: output/single/benchlog/sweep_261218_inkling-combo/roofline.json gpu_model — 루브릭 계산 HW(측정 호스트 manifest) · 캠페인 밖 측정(측정 시점 ACTIVE=_bootstrap · 이 측정의 캠페인 인스턴스 없음) 로 타겟 선언 미관측(재생 전용 대체 · 선언 아님) · vocab hw[gb10]←'NVIDIA GB10' |
| 축 `gpus_per_node` | 1 | output/single/manifest.yaml(manifest_contract 로더) gpu_model·gpus_per_node·nodes[] · 발행 노드 축(발행 인자 --node) · sweep meta gpu_model 일치 · target: output/single/benchlog/sweep_261218_inkling-combo/roofline.json gpu_model — 루브릭 계산 HW(측정 호스트 manifest) · 캠페인 밖 측정(측정 시점 ACTIVE=_bootstrap · 이 측정의 캠페인 인스턴스 없음) 로 타겟 선언 미관측(재생 전용 대체 · 선언 아님) |
| 축 `nodes` | 1 | output/single/manifest.yaml(manifest_contract 로더) gpu_model·gpus_per_node·nodes[] · 발행 노드 축(발행 인자 --node) · sweep meta gpu_model 일치 · target: output/single/benchlog/sweep_261218_inkling-combo/roofline.json gpu_model — 루브릭 계산 HW(측정 호스트 manifest) · 캠페인 밖 측정(측정 시점 ACTIVE=_bootstrap · 이 측정의 캠페인 인스턴스 없음) 로 타겟 선언 미관측(재생 전용 대체 · 선언 아님) |
| 축 `role` | main | output/single/manifest.yaml(manifest_contract 로더) gpu_model·gpus_per_node·nodes[] · 발행 노드 축(발행 인자 --node) · sweep meta gpu_model 일치 · target: output/single/benchlog/sweep_261218_inkling-combo/roofline.json gpu_model — 루브릭 계산 HW(측정 호스트 manifest) · 캠페인 밖 측정(측정 시점 ACTIVE=_bootstrap · 이 측정의 캠페인 인스턴스 없음) 로 타겟 선언 미관측(재생 전용 대체 · 선언 아님) |
| 축 `target` | native | output/single/manifest.yaml(manifest_contract 로더) gpu_model·gpus_per_node·nodes[] · 발행 노드 축(발행 인자 --node) · sweep meta gpu_model 일치 · target: output/single/benchlog/sweep_261218_inkling-combo/roofline.json gpu_model — 루브릭 계산 HW(측정 호스트 manifest) · 캠페인 밖 측정(측정 시점 ACTIVE=_bootstrap · 이 측정의 캠페인 인스턴스 없음) 로 타겟 선언 미관측(재생 전용 대체 · 선언 아님) · target_gpu 'NVIDIA GB10' = 호스트 hw → native |
| 축 `plane` | docker | artifacts.plane_of → cell-env(IMAGE_TAG\|BUILD_DOCKERFILE) · vocab plane[docker]→'' |
| 축 `q` | nvfp4 | /app/models/Inkling-2-Mini → <manifest.custom_model_paths.Inkling-2-Mini>/config.json quantization_config quant_method=modelopt quant_algo=NVFP4 · vocab quant[nvfp4]←'modelopt:NVFP4' |
| 축 `len` | 1048576 | 서빙 yaml max-model-len(output/single/configs/inkling-combo.yaml) |
| 축 `kv` | bf16 | 서빙 yaml kv-cache-dtype(output/single/configs/inkling-combo.yaml) · vocab kv[bf16]←'bfloat16' |
| 꼬리 `draftall` | 초안 투영의 INT8 사본 all 설정 | `output/single/envs/.env.inkling-combo` · 키 `INK_GB10_DRAFT` = `all` |
| 꼬리 `wide1` | SM121 wide 타일 선택 활성화 | `output/single/envs/.env.inkling-combo` · 키 `INK_GB10_WIDE` = `1` |
<!-- /FACT:context -->

> 이 절이 답하는 질문: 이 지도는 어떤 조건에서만 성립하며, 이 형상은 어떤 기전으로 버티고 다른 형상은 왜 실패했는가?

이 결과는 위의 단일 GB10, 체크포인트 및 이미지 구성에서 관측됐다. 첫 기동의 PTX JIT 오류 이후 CUDA compat 경로와 eager 적재를 함께 변경했으므로 각각의 효과는 분리되지 않았다. 다른 환경에서는 이 기전을 확정 처방으로 옮기지 말고 다시 확인한다.

## 0.3 벽 지도 요약
> 02-narrative.md §2.2 의 `kind: wall` 블록(과 §2.4 의 `kind: misdiagnosis` 블록)에서 기계가 생성한 표다(손저작 ✗ · 순서 = 넘은 순서). 원인·해소의 전문과 원문 발췌는 02 에 있다.

<!-- FACT:wall_map -->
| 순서 | id | 증상 | 해소 | 전이등급 | 검증 |
|---|---|---|---|---|---|
| 1 | W1 | 첫 기동 vision FlashAttention PTX JIT 오류 | CUDA compat 경로 시험과 eager 적재를 함께 적용 | arch-scaled | testlog_26121817_Inkling_단일노드_검증 §Inkling 2 Mini 검증 |
<!-- /FACT:wall_map -->

## 0.4 결정론 해소값
<!-- FACT:resolved -->
| 항목 | 값 | 출처 |
|---|---|---|
| vLLM 빌드 입력(종류) | release | naming.vllm_build_input |
| vLLM 빌드 입력(ref) | v0.35.0 | docker history build-arg VLLM_REF |
| vLLM 빌드 계보 SHA(40자) | 4cc0dd4cb95e7cbe783e2532778520cfda95b914 | 빌드 원장(docker-image(main-local):sha256:0b2c656c76b461782bb1cb50d89fdbb4b8f6bc57a46409432efe22a018f265ef:/opt/easy-vllm/build_ledger.json · 빌드 시 원장(후속 이미지 층은 별도 관측) · measured(build-time, in-image)) vllm.git_sha(resolved.json 미바인딩 또는 to_sha 없음) |
| 직전 릴리스(prev_release) | 해당 없음 — 릴리스 태그 빌드(이름 = 릴리스 자체 · `<직전 릴리스>-g<sha>` 는 커밋 핀에만) · 관측: 빌드 원장 describe `v0.35.0` | 빌드 원장(docker-image(main-local):sha256:0b2c656c76b461782bb1cb50d89fdbb4b8f6bc57a46409432efe22a018f265ef:/opt/easy-vllm/build_ledger.json · 빌드 시 원장(후속 이미지 층은 별도 관측) · measured(build-time, in-image)) vllm.describe(git describe --tags · 빌드 시점) |
| vLLM 엔진 자기보고(엔진 로그 기동 배너) | 0.35.0 | output/single/benchlog/sweep_261218_inkling-combo/lite_engine_head_inkling-combo.log:73 · 기동 2026-12-18T04:59:55Z(컨테이너 시계 UTC 가정) · docs/logs/main/sessions/serve-inkling-combo-20261218T045932Z.json — 측정 창을 포함한 현재 serve 세션 안·첫 측정 이전 기동 배너 · 같은 값의 다른 로그 3건 · 지위 `this-measurement` |
| 인증서 `vllm_version`(강한 일치 키) | 미관측 | 생산자 `absent` · 인증서 vllm_version 없음 |
| vLLM 설치 distribution 메타(출처별 관측 · 다운로드 wheel 증명 아님) | 0.35.0+cu134 | 빌드 원장(docker-image(main-local):sha256:0b2c656c76b461782bb1cb50d89fdbb4b8f6bc57a46409432efe22a018f265ef:/opt/easy-vllm/build_ledger.json · 빌드 시 원장(후속 이미지 층은 별도 관측) · measured(build-time, in-image)) vllm.dist_version(빌드 시점 measured · 이미지 안 배포 메타) |
| 체크포인트 revision(HF · git HEAD) | 미관측 | 미관측 |
| 빌드 트랙 | source-build | artifacts 선택자(build-ledger.dockerfile) |
| Dockerfile(선택자) | Dockerfile.source-build | build-ledger.dockerfile |
| vLLM 저장소 | https://github.com/vllm-project/vllm.git | docker history build-arg VLLM_REPO |
| 이미지 태그 | easy-vllm:0.35.0-cu134-aarch64-source-ink-sm121 | 셀 env(output/single/envs/.env.inkling-combo) IMAGE_TAG |
| 이미지 digest | sha256:0b2c656c76b461782bb1cb50d89fdbb4b8f6bc57a46409432efe22a018f265ef | sweep_index.meta.image_digest(measured(docker inspect .Image)) |
| torch | 2.14.0a0+b2c75dd | docker image inspect Config.Env PYTORCH_VERSION |
| CUDA | 13.4.1.012 | docker image inspect Config.Env CUDA_VERSION |
| NGC 베이스 | 26.09 | docker image inspect Config.Env NVIDIA_PYTORCH_VERSION |
| CPU arch | arm64 | docker image inspect Architecture |
| 드라이버 | 580.178.04 | sweep_index.meta.driver_version(output/single/benchlog/sweep_261218_inkling-combo · 측정 시 조립 — sweep_bench.sh 가 manifest 에서 읽는다) (manifest 선언 옮김) |
| 드라이버(노드별 관측) | 이 측정에 결속된 노드별 입력 미관측 | 이 측정에 결속된 노드별 구조화 관측 입력 없음(다른 시점 관측의 부재를 뜻하지 않음) |
| ⚠ 드라이버 관측 ≠ 선언 | 대조 불가 — 선언 580.178.04 · 이 측정에 결속된 관측 입력 없음 | 선언: sweep_index.meta.driver_version(output/single/benchlog/sweep_261218_inkling-combo · 측정 시 조립 — sweep_bench.sh 가 manifest 에서 읽는다) (manifest 선언 옮김) |
| 호스트 OS | 미관측 | 미관측 |

> 재현 좌표는 빌드 입력(릴리스 태그 또는 40자 SHA)이다 — 엔진 자기보고 · 인증서 · wheel 의 버전 문자열은 빌드 입력이 아니다(각 값을 만든 생산자는 출처 칸).

**양자화 구성**(체크포인트 config 관측 · 이름의 `q` 축은 선언 방식 하나 — ModelOpt MIXED 는 층 개수 우세가 보조 규칙)

| 범위 | dtype | 출처 |
|---|---|---|
| quantization_config 선언 형식(세부 대상은 아래 parameter_groups) | `modelopt:NVFP4` | /app/models/Inkling-2-Mini → <manifest.custom_model_paths.Inkling-2-Mini>/config.json quantization_config quant_method·quant_algo |
| model.parameter_groups[0] 선언 텐서 | `compute_dtype=float32; weight_transform=cast` | /app/models/Inkling-2-Mini → <manifest.custom_model_paths.Inkling-2-Mini>/hf_quant_config.json model.parameter_groups[0] compute_dtype·weight_transform·tensors |
| model.parameter_groups[1] 선언 텐서 | `compute_dtype=bfloat16; weight_transform=cast` | /app/models/Inkling-2-Mini → <manifest.custom_model_paths.Inkling-2-Mini>/hf_quant_config.json model.parameter_groups[1] compute_dtype·weight_transform·tensors |
| model.parameter_groups[2] 선언 텐서 | `compute_dtype=nvfp4; weight_transform=nvfp4_nearest` | /app/models/Inkling-2-Mini → <manifest.custom_model_paths.Inkling-2-Mini>/hf_quant_config.json model.parameter_groups[2] compute_dtype·weight_transform·tensors |
| model.parameter_groups[3] 선언 텐서 | `compute_dtype=mxfp8; weight_transform=mxfp8_nearest` | /app/models/Inkling-2-Mini → <manifest.custom_model_paths.Inkling-2-Mini>/hf_quant_config.json model.parameter_groups[3] compute_dtype·weight_transform·tensors |
| model.parameter_groups[4] 선언 텐서 | `compute_dtype=bfloat16; weight_transform=cast` | /app/models/Inkling-2-Mini → <manifest.custom_model_paths.Inkling-2-Mini>/hf_quant_config.json model.parameter_groups[4] compute_dtype·weight_transform·tensors |
| mtp.parameter_groups[0] 선언 텐서 | `compute_dtype=bfloat16; weight_transform=cast` | /app/models/Inkling-2-Mini → <manifest.custom_model_paths.Inkling-2-Mini>/hf_quant_config.json mtp.parameter_groups[0] compute_dtype·weight_transform·tensors |
| 기본 dtype(비양자화 가중치·계산) | `bfloat16` | /app/models/Inkling-2-Mini → <manifest.custom_model_paths.Inkling-2-Mini>/config.json text_config torch_dtype |

**빌드 패치 슬롯**: pre·post 슬롯에 실린 파일 없음(또는 파일 기록 미관측 — 01 §1.1). build_recipe에는 파생 레이어·고지 사본 5개가 별도로 실려 있다. 이 개수는 실행·필요 여부를 뜻하지 않는다(01 §1.1).
<!-- /FACT:resolved -->

> 이 절이 답하는 질문: 위 값들 중 무엇을 그대로 참조하고 무엇을 네 환경에서 다시 도출해야 하며, 이 빌드 트랙은 왜 골랐는가?

위 사실 블록의 이미지와 버전은 당시 관측·선언 출처를 따라 참조한다. 수신자의 하드웨어, 드라이버, 모델 경로와 체크포인트는 현지 환경에서 다시 확인한다. 후보 파생 Dockerfile은 실제 원본이 확인된 파일이 아니며 이미지 안 파일과의 바이트 대조도 실행 증명이 아니다.

## 0.5 서빙 노브와 값의 지위
> 01-artifacts.md §1.3 의 `kind: value-status` 블록에서 기계가 생성한 요약이다. 지위가 `tuned` · `declared-requirement` 가 아닌 값은 **이 셀에서 조정됐거나 빼면 깨지는 필요조건임이 확인되지 않았다**. 필요조건으로 복사하지 마라. `declared-requirement` 는 빼거나 바꾸면 실패가 관측된 값이다(근거의 W id · artifacts 헤더를 보고 네 환경에서도 그 실패 조건이 성립하는지 판단한다).

<!-- FACT:knob_status -->
노브 10개 — `tuned` 1 · `inherited` 9.

| 노브 | 값 | 지위 | 근거 | id |
|---|---|---|---|---|
| `gpu-memory-utilization` | 0.85 | inherited | 현재 YAML 주석에 gmu_source=hand로 기재됐다. 당시 사용 바이트와 독립 조정 이력은 확인되지 않았다. | V1 |
| `max-model-len` | 1048576 | inherited | 계획에서 1M을 시도했고 현재 기준·최적화 설정이 같은 값을 보인다. 당시 파일 바이트는 미확인이다. | V2 |
| `max-num-seqs` | 1 | inherited | 계획에서 동시 요청 1을 기준으로 정했고 현재 기준·최적화 설정도 같은 값을 보인다. 필요조건인지는 확인하지 못했다. | V3 |
| `kv-cache-memory-bytes` | 64424509440 | inherited | 현재 기준·최적화 설정이 같은 KV 바이트를 보인다. 측정 당시 파일 바이트와 값별 조정 이력은 미확인이다. | V4 |
| `dtype` | bfloat16 | inherited | 현재 기준·최적화 설정이 같은 dtype을 보인다. 체크포인트의 혼합 정밀도와 계산 dtype을 구분하며 당시 파일 바이트는 미확인이다. | V5 |
| `kv-cache-dtype` | bfloat16 | inherited | 계획에서 BF16 KV를 기준으로 정했고 현재 기준·최적화 설정도 같은 값을 보인다. 당시 파일 바이트는 미확인이다. | V6 |
| `max-num-batched-tokens` | 4096 | inherited | 현재 기준·최적화 설정이 같은 배치 토큰 값을 보인다. 측정 당시 파일 바이트와 값별 조정 이력은 미확인이다. | V7 |
| `speculative-config` | {"method":"dspark","num_speculative_tokens":7,"draft_sample_method":"probabilistic","kv_cache_dtype":"bfloat16"} | inherited | 계획은 DSpark 제안 7개를 기준으로 삼았고 현재 기준·최적화 설정도 이를 보인다. 당시 설정 파일 전체 바이트는 미확인이다. | V8 |
| `safetensors-load-strategy` | eager | inherited | 기동 오류 뒤 eager 적재와 compat 경로를 함께 사용했다는 기록이 있다(W1). 단독 효과는 분리되지 않았고 현재 설정 파일의 당시 바이트는 미확인이다. | V9 |
| `moe-backend` | humming | tuned | 기준 설정과 Humming 선택을 분리 평가한 기록이 있다. | V10 |
<!-- /FACT:knob_status -->

> 이 절이 답하는 질문: 이 레시피를 다른 환경으로 옮길 때 어떤 노브를 먼저 다시 재야 하고, 어떤 노브는 빼면 깨지는가?

KV 용량과 최대 길이는 같은 통합 메모리를 공유하는 환경에서 먼저 재산정한다. 이 셀의 선언값은 측정 형상의 기록이며 타 환경의 필수 최소값이라는 증거는 없다. 이식할 때는 01의 지위표와 실제 기동 결과를 함께 확인한다.

## 0.6 재검증 · 라우팅
- 이 자료를 `vllm-recipe-explorer` 인터뷰의 **warm-start 근거로만** 투입하고, 평소대로 plan-gate → 레시피 수렴 → 스모크 게이트를 그대로 밟아라(가속이지 우회 ✗).

> 이 절이 답하는 질문: 다른 환경(다른 HW · 다른 vLLM 버전 · 다른 노드 수)에서 이 지도를 쓸 때 무엇부터, 어떤 순서로 확인해야 하며, 실패하면 어디로 돌리는가?

1. 모델과 체크포인트 정밀도, 이미지 및 호스트 조건을 대조한다.
2. 서빙 설정과 메모리 예산을 현지에서 다시 계산한 뒤 health와 추론을 확인한다.
3. 기능 검증 뒤 같은 도구와 부하 조건으로 성능을 재측정한다.

## 0.7 메타
<!-- FACT:meta -->
| 항목 | 값 |
|---|---|
| 태그 | `hint/0.35.0/inkling-2-mini/gb10-1g1n-main-native/qnvfp4-len1048576-kvbf16-draftall-wide1` |
| 형식 | `hint-payload/v7` |
| 앵커 | `PROVENANCE.json` — 봉인 때 hint 브랜치 페이로드 커밋에 묶인다 |
| 캠페인 · 셀 · 노드 | 캠페인 밖(`_bootstrap` · output/single/benchlog/sweep_261218_inkling-combo/sweep_index.json bench_knobs.campaign = null · campaign_pins_note '활성 캠페인 없음(_bootstrap)'(측정 시점 ACTIVE 해소 · repeat_axis)) · inkling-combo · main |
| 발행 모드 | publication-replay |
| 발행 토픽 | inkling_combo_261218_v2 |
| work-manifest | docs/_evidence/inkling_combo_261218_v2.work-manifest.json |
| 증거 등급(task_class) | full_benchmark |
| 승인 출처 | cli:--approved-by |
| 승인 시각(UTC) | 2026-12-22T14:16:06Z |
| 승인 발화(전사) | 사용자: hint태그 hint publish 스킬을 통해서 발행하는 태그는 푸시까지 진행해줘 |
| 현행 full 정의 충족(측정 등급) | 예 · 이 측정의 반복 3 · 정의 출처 `.claude/rules/docs.md:42`(03 §3.5) |
| 독립 사실 검증(발행 전) | 통과 — 검증자 `독립 사실검증 에이전트`(저작자 `Inkling 초안 저작 에이전트` 아님) · 주장 432건 · 지적 11건 중 고침 11건 · 열림 0 · 2026-12-22T12:48:12Z |
<!-- /FACT:meta -->

<!-- FACT:missing -->
**결손** — 발행을 막지 않고 기재한다(부재와 실패는 다른 사실이다 · 차단은 양성 검출만).

| 코드 | 뜻 | 이 셀의 사유 |
|---|---|---|
| `HINT_MISSING_CAMPAIGN_INSTANCE` | 캠페인 인스턴스를 읽지 않았다(발행 기록 재생 — purge · 캠페인 밖 측정 · 보존됐으나 재생 모드라 읽지 않음 중 어느 쪽인지는 이 셀의 사유) — 셀 lockset·config·cell.status·journey·grounding 이 이 페이로드에 없다. 값의 지위와 여정 한 줄은 문서(testlog·devlog) 서사에서만 복원된다. | 캠페인 밖 측정 — purge 된 인스턴스가 아니라 이 측정의 인스턴스는 애초에 없다(output/single/benchlog/sweep_261218_inkling-combo/sweep_index.json bench_knobs.campaign = null · campaign_pins_note '활성 캠페인 없음(_bootstrap)'(측정 시점 ACTIVE 해소 · repeat_axis)) |
| `HINT_MISSING_RESOLVE` | `output/<t>/resolved.json` 을 이 빌드에 묶지 못했다(부재 또는 다른 vLLM 버전의 해소값) — torch·NGC·CUDA 는 이미지 관측값만 싣는다. | — |
| `HINT_MISSING_SWEEP_LEVELS` | 부하 레벨이 1개 이하 — 부하 거동을 알 수 없다(경량 리포트는 동시성 곡선을 재지 않는다). | — |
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

## 0.9 이름 꼬리
> 태그 이름의 결정론부(`<vllm>/<model>/<arch>/q·len·kv`)는 도구가 정한다. 꼬리는 이 셀을 **같은 q·len·kv 의 다른 셀과 가르는 노브**를 발행 Agent 가 골라 근거와 함께 적는 자리다(plan_26092908 §4.1 U5). 아래 표는 publish 때 기계가 낸 **후보**이고(강제 ✗), `continue` 가 draft `inputs/tail.json` 을 근거 대조한 뒤 확정 꼬리로 바꾼다. 같은 이름이 이미 있으면 끝에 발행 시각 `-t<YYMMDDHHMM>`(KST)이 붙는다.

<!-- FACT:name_tail -->
**확정 이름** `hint/0.35.0/inkling-2-mini/gb10-1g1n-main-native/qnvfp4-len1048576-kvbf16-draftall-wide1` — 꼬리 2토큰.

| 토큰 | 뜻 | 근거(서빙 설정) |
|---|---|---|
| `draftall` | 초안 투영의 INT8 사본 all 설정 | `output/single/envs/.env.inkling-combo` · 키 `INK_GB10_DRAFT` = `all` |
| `wide1` | SM121 wide 타일 선택 활성화 | `output/single/envs/.env.inkling-combo` · 키 `INK_GB10_WIDE` = `1` |
<!-- /FACT:name_tail -->

> 이 절이 답하는 질문: 이 셀을 같은 q·len·kv 의 다른 셀과 가르는 노브는 무엇이며 그것을 이름 꼬리로 어떻게 적는가, 가르는 노브가 없으면 왜 빈 꼬리인가?

기준 셀과 구별하기 위해 초안 연산의 INT8 사본과 wide 타일 선택을 꼬리로 기록했다. PLE와 graph 후보는 이 대조에서 구분 근거로 쓰지 않았다.
