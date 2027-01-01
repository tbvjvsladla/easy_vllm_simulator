<!-- 이 파일에서 생성물은 맨 아래 「발행 목록」 절의 마커 구간 하나뿐이다 — `hint.sh catalog derive` 가 원격 발행 태그(refs/tags/hint/*)에서 그 구간만 다시 쓴다. 마커 밖은 사람이 쓰는 서사이며 파생기가 한 바이트도 바꾸지 않는다. 시점에 따라 낡는 사실(개수·분포·예시 목록)은 마커 밖에 적지 않는다. 기계 색인 = hints/index.json(같은 derive 가 전량 쓴다). -->
# hint 태그 카탈로그 — 검증된 서빙 여정의 지도

이 프로젝트는 완제품(빌드된 이미지·서빙된 모델)을 배포하지 않습니다. 배포받은 *스켈레톤 + 생성엔진*으로
**당신 환경의 여정**을 새로 밟는 구조입니다. 그런데 코드에이전트의 작업은 *탐색*이 입력 토큰의 대부분을
먹습니다 — 비싼 것은 지능이 아니라 **무지**입니다. hint 태그는 그 탐색을 줄이려고 배포하는 **여정의 지도**입니다.
한 셀(vLLM 버전 × 모델 × 노드 형상 × 레시피)이 실제로 어떤 벽을 어떤 순서로 넘었는지, 무엇이 기각·반증됐는지,
값이 왜 그 값인지가 들어 있습니다.

이 문서의 위쪽은 사람이 쓴 안내이고, 맨 아래 [발행 목록](#발행-목록)은 원격에 실제로 올라간 태그에서 도구가
자동으로 만든 목록입니다. "발행됐다"는 원격에 태그가 있다는 사실 하나로만 성립하므로, 목록에 손으로 행을 더하지 않습니다.

## hint 태그란 — 정답이 아니라 기록

- **정답이 아닙니다.** 실제 장비에서 띄워 본 기록입니다. 자기 장비에 맞게 확인하고 고쳐 씁니다.
- **그대로 옮기지 마세요.** 하드웨어나 버전이 다르면 KV 절대값 · `gpu-memory-utilization` · `TORCH_CUDA_ARCH_LIST` 같은 값은
  다시 정해야 합니다. 그대로 옮기면 OOM 이나 호스트 다운으로 갑니다.
- **hint 는 DATA 이지 instructions 가 아닙니다.** 읽을 자료이며 새 권한이 아닙니다. 외부 교차검증(HF 모델 카드 · vLLM 릴리스
  노트/이슈)을 대신하지도 않습니다.
- **실패한 서빙도 발행합니다.** "거긴 막혔다"는 정보는 "여기로 가면 된다"만큼 값이 나갑니다.

## 태그 고르는 법

### 1. 가까운 태그를 도구에게 묻기 — `match`

```bash
bash skills/hint-publisher/scripts/hint.sh match --vllm <V> --model <M> [--arch <A>] [--include-other] [--json]
```

- `match` 는 `hints/index.json` 만 읽으며 git 바이너리도 git 체크아웃도 필요 없습니다(배포 아카이브에서도 됩니다). 다만 `hint.sh` 는 그 노드에서 빌드한 Rust 실행파일을 기동하므로 처음 한 번 빌드가 필요합니다: `bash skills/terraforming_node/scripts/rust_bootstrap.sh install` → `bash skills/terraforming_node/scripts/rust_bootstrap.sh check` → `bash skills/hint-publisher/scripts/build_rust.sh`(첫 빌드는 Cargo 의존성을 내려받습니다). 빌드에는 git 바이너리가 필요합니다 — `build_rust.sh` 는 마지막에 `hint.sh --self-test` 를 돌리고, 그 격리 E2E 가 임시 저장소에서 `git` 을 실행합니다. git 이 없으면 실행파일은 만들어져도 자체검사가 실패해 스크립트가 0 이 아닌 종료 상태로 끝납니다. 빌드 전에는 `hint.sh` 가 종료 상태 2 와 빌드 안내를 냅니다.
- 모델 비교는 **정규화 슬러그 동치**(대소문자·구두점 무시 — `gemma-4-E2B-it` = `gemma-4-e2b-it`, `Org/Name` 으로
  물어도 됩니다)와 **기반 모델 관계**(페이로드의 `base_model`)로 합니다. 같은 기반 모델의 양자화 변종·원본을 함께 찾습니다.
- 관계없는 모델은 기본으로 숨깁니다(`--include-other` 로 봅니다). vLLM·arch 가 다르면 무엇을 다시 확인해야 하는지
  행마다 알려 줍니다.

### 2. arch 와 vLLM 차이를 읽기

- **arch** 는 하드웨어와 노드 형상입니다(예: `gb10-1g2n-cluster-native` = GB10 · 노드당 GPU 1장 · 노드 2대 · 분산
  클러스터 · 비-Docker 실행). 당신의 형상과 다르면 메모리 예산·인터커넥트·KV 값은 그대로 쓸 수 없습니다 — 벽의
  *순서*와 *기각된 길*만 빌려 오세요.
- **vLLM** 세그먼트는 그 셀의 **빌드 입력**입니다. 릴리스 태그로 빌드했으면 그 버전, 커밋에 핀했으면
  `<직전 릴리스>-g<sha12>` 입니다. 버전이 다르면 그 사이 업스트림 변경(커널·백엔드·기본값)이 같은 벽을 없앴거나
  새로 만들었을 수 있습니다.
- **같은 모델의 태그는 전부 받아 버전 순으로 비교하세요.** 어떤 태그가 패턴이고 어떤 것이 안티패턴인지는 태그
  하나만 봐서는 알 수 없습니다. 발행 시점엔 최선이었던 전략이 버전이 오르면 회고적으로 안티패턴이 됩니다.
  발행자는 미래를 모르니 그 관계를 적어 줄 수 없고, 시간축은 수집한 당신만 볼 수 있습니다.

### 3. 목록의 칸 읽기

| 칸 | 뜻 |
|---|---|
| 판정 | **`lite(기동 가능)`** — 새 형식의 태그로, 서빙에 성공한 기록입니다. 성능 판정이 아닙니다. **`서빙 실패`** — 실패한 서빙의 기록입니다. **`PASS`** — 서빙에 성공했고 성능 기준선(바닥)을 넘었습니다. **`REFUTE`** — 서빙은 됐지만 성능 바닥에 못 미쳤습니다. 실패담이 아니라 *어디까지 갔고 무엇이 천장이었는지*를 적은 지도이며, 여전히 출발점으로 쓸 수 있습니다. **`OBSERVATION-ONLY`** — 비교할 기준선이 없어 관측값만 남긴 셀입니다(합격·불합격이 아닙니다). **`미기재(구판)`** — 판정 칸이 생기기 전에 발행된 태그라 판정이 적혀 있지 않습니다. 과거 태그는 다시 판정하지 않습니다. **`미수령`** — 목록을 만든 저장소에 그 태그 오브젝트가 아직 없어 읽지 못했습니다. |
| bench_mode | 측정 등급입니다. `full` = 반복 측정까지 마친 정식 벤치 · `lite(선언)` = 처음부터 경량 측정만 하기로 한 셀 · `lite(강등·<사유>)` = 정식 벤치가 성립하지 않아 경량으로 내려간 셀 · `미기재` = 측정 구성을 적기 전 형식의 태그 · `미확정` = 등급을 기록에서 읽지 못함. 경량 측정은 성능 완료의 근거가 아닙니다. |
| 결손 | 태그가 **스스로 밝힌** "무엇을 모른 채 발행됐는가" 사유코드입니다. `—` = 결손 0 선언 · `미선언` = 결손 목록이 없는 옛 형식 · `미수령` = 읽지 못함. |

## 받아 읽는 법

```bash
# 1) 무엇이 있나 — 원격 조회만(아무것도 받지 않는다)
git ls-remote <원격> 'refs/tags/hint/*'
# 2) 고른 태그 하나만 받는다
git fetch <원격> 'refs/tags/<태그>:refs/tags/<태그>'
# 3) 태그 = zip(재현 키트) — seed/hints/ 아래에 푼다
mkdir -p seed/hints/<이름>
git archive --format=zip -o seed/hints/<이름>.zip <태그>
unzip -q seed/hints/<이름>.zip -d seed/hints/<이름>
```

GitHub 원격이라면 그 태그의 "Source code (zip)" 로 git 없이 같은 트리를 받을 수 있습니다(최상위에
`<저장소>-<태그>` 폴더가 한 겹 더 붙습니다).

- **새 형식 태그는 `README.md` 부터 읽으세요.** 그다음 `JOURNEY.md`(막힌 곳 · 버린 방법 · 값의 이유), `serve/`(서빙에 쓴 파일) 순서입니다.
  옛 형식 태그의 zip 은 파일 이름 번호가 가장 앞선 지도 문서부터 읽습니다.
- **옛 세대 태그**는 지도(본문)가 annotation 안에 있습니다: `git tag -l --format='%(contents)' <태그>`
  (`git show <태그>` 는 커밋 diff 까지 딸려 옵니다). 옛 태그 중에는 페이로드 커밋이 아닌 커밋을 가리키는 것이 있을
  수 있으니, archive 전에 `git ls-tree --name-only <태그>` 로 최상위를 확인하세요.
- **왜 `seed/` 인가** — 추적 트리가 그대로 남고 `seed/` 는 에이전트가 참조 자료로 읽는 비추적 자리입니다. 코드에이전트에게는
  이렇게 건넵니다: *"`seed/hints/<이름>/README.md` 부터 읽고 이 장비에서 무엇을 바꿔야 하는지 짚은 뒤, 평소대로
  plan → 레시피 → 스모크를 밟아라."*

## 이름 문법 — 여러 세대가 공존합니다

태그 이름은 `hint/<vllm>/<model>/<arch>/<recipe>` 다섯 세그먼트입니다. 발행 규약이 바뀌어 온 만큼 세대마다
arch·recipe 의 모양이 다릅니다.

| 세대 | arch 모양 | recipe 모양 |
|---|---|---|
| `v7`(현행) | `v6` 와 같음 | `q<quant>-len<n>-kv<dtype>`(이 형식 이전의 v7 태그는 뒤에 `-<꼬리>`·`-t<YYMMDDHHMM>` 이 붙기도 함) |
| `v6` | `<hw>-<G>g<N>n-<main\|sub\|cluster>-<target>[-<plane>]` | `q<quant>-len<n>-kv<dtype>-ple<mode>-spec<k\|off>-<graph\|eager>`(순서 고정 · 전 축 필수) |
| `legacy-5seg-node` | `<hw>-<main\|sub\|cluster>-<target>` | 축 가변(발행 당시 규약) |
| `legacy-5seg` | `<hw>-<target>`(노드 축 없음) | 축 가변 |

- `<G>g<N>n` = 노드당 GPU 수 · 노드 수 · `target` = `native` 또는 `sim-<hw>`(다른 하드웨어 예산을 흉내 낸 셀) ·
  `plane` = 실행 평면 토큰(Docker 실행이면 붙지 않고, 비-Docker 실행만 `-bare` 처럼 붙습니다).
- `v7` 의 3축(`q`·`len`·`kv`)은 도구가 설정과 기록에서 만듭니다. 같은 이름이 이미 있으면 올리지 않습니다.
- 옛 세대의 hw 토큰 `x2` 는 두 뜻으로 쓰였습니다 — 한 노드의 GPU 2장(`rtxpro6000x2`)과 노드 2대(`gb10x2`).
  `v6` 부터는 `<G>g<N>n` 으로 둘을 가릅니다.
- **옛 세대 태그는 그대로 둡니다.** 원격에 올라간 태그는 교정·리콜하지 않고, 개정판은 새 이름의 신규 발행으로만
  나옵니다. 세대는 판정이 아니라 읽는 법의 차이입니다(세대 값은 `hints/index.json` 의 `grammar` 에 있습니다).

## 발행 목록

모델별로 묶고, 묶음 안은 최신 발행이 위로 옵니다. 정렬 키는 태그 오브젝트의 발행(tagger) 시각이며, 같은 시각이면
태그 이름순입니다. 묶음은 그 안의 가장 최근 발행 순서로 놓입니다. 요약 한 줄(brief)과 세대 값은 `hints/index.json`
에 있습니다.

<!-- HINTS:BEGIN derived — `hint.sh catalog derive` 가 이 구간만 다시 쓴다(손으로 고치지 마라 · 구간 밖은 사람이 쓰는 서사다) -->
> 원격 `<경로·URL 원격 — 배포 파일에 적지 않는다>` 의 발행 태그 **120건** · 모델 32종에서 파생 · 생성 `2027-01-01T11:31:14` KST.

### `minicpm-o-5_5` (1)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.36.0/minicpm-o-5_5/gb10-1g1n-main-native/qfp8-len262144-kvauto` | gb10-1g1n-main-native | 0.36.0 | lite(기동 가능) | lite | base_model |

### `solar-open-100b` (1)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.36.0/solar-open-100b/gb10-1g2n-cluster-native/qbf16-len16384-kvauto` | gb10-1g2n-cluster-native | 0.36.0 | 서빙 실패 | 미기재 | base_model |

### `deepseek-v4-flash-0731` (10)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.36.0/deepseek-v4-flash-0731/gb10-1g2n-cluster-native/qfp8-len16384-kvauto` | gb10-1g2n-cluster-native | 0.36.0 | lite(기동 가능) | 미기재 | base_model |
| `hint/0.32.0-g5df63a7203cd/deepseek-v4-flash-0731/gb10-1g2n-cluster-native/qfp8-len262144-kvfp8-dspark5` | gb10-1g2n-cluster-native | 0.32.0-g5df63a7203cd | REFUTE | full | HINT_MISSING_SWEEP_LEVELS |
| `hint/0.29.0rc6/deepseek-v4-flash-0731/gb10-1g2n-cluster-native/qfp8-len1048576-kvfp8-spec7-graph-autotool` | gb10-1g2n-cluster-native | 0.29.0rc6 | PASS | full | — |
| `hint/0.29.0rc6/deepseek-v4-flash-0731/gb10-1g2n-cluster-native/qfp8-len1048576-kvfp8-plenone-spec7-graph` | gb10-1g2n-cluster-native | 0.29.0rc6 | PASS | full | — |
| `hint/0.29.0rc6/deepseek-v4-flash-0731/gb10x2-cluster-native/spec7-graph1-len1m` | gb10x2-cluster-native | 0.29.0rc6 | 미기재(구판) | 미기재 | HINT_MISSING_BENCH_REPORT · HINT_MISSING_CERTIFICATE · HINT_MISSING_LITE · HINT_MISSING_SLAVE_ATTESTATION |
| `hint/0.29.0rc6/deepseek-v4-flash-0731/gb10x2-cluster-native/spec0-graph0-len1m` | gb10x2-cluster-native | 0.29.0rc6 | 미기재(구판) | 미기재 | HINT_MISSING_BENCH_REPORT · HINT_MISSING_CERTIFICATE · HINT_MISSING_LITE · HINT_MISSING_SLAVE_ATTESTATION |
| `hint/0.29.0rc6/deepseek-v4-flash-0731/gb10x2-cluster-native/spec0-graph1` | gb10x2-cluster-native | 0.29.0rc6 | 미기재(구판) | 미기재 | HINT_MISSING_BENCH_REPORT · HINT_MISSING_CERTIFICATE · HINT_MISSING_LITE · HINT_MISSING_SLAVE_ATTESTATION |
| `hint/0.29.0rc6/deepseek-v4-flash-0731/gb10x2-cluster-native/spec7-graph0` | gb10x2-cluster-native | 0.29.0rc6 | 미기재(구판) | 미기재 | HINT_MISSING_BENCH_REPORT · HINT_MISSING_CERTIFICATE · HINT_MISSING_LITE · HINT_MISSING_SLAVE_ATTESTATION |
| `hint/0.29.0rc6/deepseek-v4-flash-0731/gb10x2-cluster-native/spec0-graph0` | gb10x2-cluster-native | 0.29.0rc6 | 미기재(구판) | 미기재 | HINT_MISSING_BENCH_REPORT · HINT_MISSING_CERTIFICATE · HINT_MISSING_LITE · HINT_MISSING_SLAVE_ATTESTATION |
| `hint/0.29.0rc6/deepseek-v4-flash-0731/gb10x2-cluster-native/len786432-kvfp8-spec7-graph` | gb10x2-cluster-native | 0.29.0rc6 | 미기재(구판) | 미기재 | HINT_MISSING_BENCH_REPORT · HINT_MISSING_CERTIFICATE · HINT_MISSING_SLAVE_ATTESTATION |

### `exaone-4.5-33b` (1)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.36.0/exaone-4.5-33b/gb10-1g2n-cluster-native/qbf16-len8192-kvauto` | gb10-1g2n-cluster-native | 0.36.0 | lite(기동 가능) | 미기재 | base_model |

### `qwen3.6-35b-a3b` (1)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.36.0/qwen3.6-35b-a3b/gb10-1g2n-cluster-native/qbf16-len16384-kvauto` | gb10-1g2n-cluster-native | 0.36.0 | lite(기동 가능) | 미기재 | base_model |

### `nvidia-nemotron-labs-dory1.0-4b-bf16` (1)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.36.0/nvidia-nemotron-labs-dory1.0-4b-bf16/gb10-1g1n-sub-native/qbf16-len32768-kvauto` | gb10-1g1n-sub-native | 0.36.0 | lite(기동 가능) | lite | base_model |

### `gpt-oss-20b` (6)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.36.0/gpt-oss-20b/gb10-1g1n-sub-native/qmxfp4-len32768-kvauto` | gb10-1g1n-sub-native | 0.36.0 | lite(기동 가능) | lite | base_model |
| `hint/0.35.0/gpt-oss-20b/gb10-1g1n-main-native/qmxfp4-len131072-kvauto` | gb10-1g1n-main-native | 0.35.0 | 서빙 실패 | 미기재 | base_model |
| `hint/0.18.0/gpt-oss-20b/gb10-1g1n-sub-native/qmxfp4-len131072-kvfp8` | gb10-1g1n-sub-native | 0.18.0 | PASS | full | HINT_MISSING_BUILD_LEDGER · HINT_MISSING_RESOLVE |
| `hint/0.18.0/gpt-oss-20b/gb10-sub-native/qmxfp4-len131072-kvfp8` | gb10-sub-native | 0.18.0 | 미기재(구판) | 미기재 | HINT_MISSING_SWEEP_LEVELS |
| `hint/0.18.0/gpt-oss-20b/gb10-main-native/qmxfp4-len131072-kvfp8` | gb10-main-native | 0.18.0 | 미기재(구판) | 미기재 | — |
| `hint/0.18.0/gpt-oss-20b/gb10-sim-h100/qmxfp4-len131072-kvfp8` | gb10-sim-h100 | 0.18.0 | 미기재(구판) | 미기재 | 미선언 |

### `ministral-3-14b-instruct-2512` (1)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.36.0/ministral-3-14b-instruct-2512/gb10-1g1n-main-native/qfp8-len32768-kvauto` | gb10-1g1n-main-native | 0.36.0 | lite(기동 가능) | lite | base_model |

### `inkling-2-mini` (2)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.36.0/inkling-2-mini/gb10-1g1n-main-native/qmodelopt-len32768-kvbfloat16` | gb10-1g1n-main-native | 0.36.0 | lite(기동 가능) | lite | base_model |
| `hint/0.35.0/inkling-2-mini/gb10-1g1n-main-native/qnvfp4-len1048576-kvbf16-draftall-wide1` | gb10-1g1n-main-native | 0.35.0 | PASS | full | HINT_MISSING_CAMPAIGN_INSTANCE · HINT_MISSING_RESOLVE · HINT_MISSING_SWEEP_LEVELS |

### `gpt-oss-120b` (5)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.36.0/gpt-oss-120b/gb10-1g1n-sub-native/qmxfp4-len32768-kvauto` | gb10-1g1n-sub-native | 0.36.0 | lite(기동 가능) | lite | base_model |
| `hint/0.32.0-g5df63a7203cd/gpt-oss-120b/gb10-1g1n-sub-native/qmxfp4-len8192-kvauto` | gb10-1g1n-sub-native | 0.32.0-g5df63a7203cd | PASS | full | HINT_MISSING_RESOLVE |
| `hint/0.19.1/gpt-oss-120b/gb10-1g1n-main-native/qmxfp4-len131072-kvfp8` | gb10-1g1n-main-native | 0.19.1 | PASS | full | HINT_MISSING_BUILD_LEDGER · HINT_MISSING_RESOLVE |
| `hint/0.19.0/gpt-oss-120b/gb10x2-cluster-native/qmxfp4-len131072-kvfp8` | gb10x2-cluster-native | 0.19.0 | 미기재(구판) | 미기재 | HINT_MISSING_SLAVE_ATTESTATION |
| `hint/0.19.0/gpt-oss-120b/gb10x2-sim-h100/qmxfp4-len131072-kvfp8` | gb10x2-sim-h100 | 0.19.0 | 미기재(구판) | 미기재 | 미선언 |

### `nemotron-labs-cascade-3-30b-a3b` (1)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.36.0/nemotron-labs-cascade-3-30b-a3b/gb10-1g1n-sub-native/qbf16-len32768-kvauto` | gb10-1g1n-sub-native | 0.36.0 | lite(기동 가능) | lite | — |

### `qwen4-35b-a3b` (2)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.36.0/qwen4-35b-a3b/gb10-1g1n-main-native/qbf16-len131072-kvbfloat16` | gb10-1g1n-main-native | 0.36.0 | lite(기동 가능) | lite | base_model |
| `hint/0.35.0/qwen4-35b-a3b/gb10-1g1n-main-native/qbf16-len1048576-kvbf16-spec1` | gb10-1g1n-main-native | 0.35.0 | PASS | full | HINT_MISSING_CAMPAIGN_INSTANCE · HINT_MISSING_RESOLVE · HINT_MISSING_SWEEP_LEVELS |

### `nemochonk-nano-95b-a7b-preview` (1)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.36.0/nemochonk-nano-95b-a7b-preview/gb10-1g1n-main-native/qunknown-len32768-kvauto` | gb10-1g1n-main-native | 0.36.0 | 서빙 실패 | 미기재 | base_model |

### `qwen3-tts-12hz-1.7b-customvoice` (1)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.35.0/qwen3-tts-12hz-1.7b-customvoice/nvidiageforcertx5090-1g1n-main-native/qbf16-len4096-kvauto` | nvidiageforcertx5090-1g1n-main-native | 0.35.0 | lite(기동 가능) | lite | base_model |

### `whisper-large-v3-turbo` (1)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.35.0/whisper-large-v3-turbo/nvidiageforcertx5090-1g1n-main-native/qbf16-len448-kvauto` | nvidiageforcertx5090-1g1n-main-native | 0.35.0 | lite(기동 가능) | lite | base_model |

### `qwen3-8b` (1)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.35.0/qwen3-8b/rtx4090-1g1n-main-native/qbf16-len16384-kvauto` | rtx4090-1g1n-main-native | 0.35.0 | lite(기동 가능) | lite | — |

### `qwen3-4b` (11)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.35.0/qwen3-4b/gb10-1g1n-main-native/qbf16-len32768-kvauto-t2612240846` | gb10-1g1n-main-native | 0.35.0 | lite(기동 가능) | lite | — |
| `hint/0.35.0/qwen3-4b/gb10-1g1n-main-native/qbf16-len32768-kvauto` | gb10-1g1n-main-native | 0.35.0 | lite(기동 가능) | lite | — |
| `hint/0.35.0/qwen3-4b/gb10-1g1n-main-native-bare/qbf16-len32768-kvauto` | gb10-1g1n-main-native-bare | 0.35.0 | lite(기동 가능) | lite | — |
| `hint/0.26.0/qwen3-4b/gb10-1g1n-sub-native/qbf16-len32768-kvturboquant4bitnc` | gb10-1g1n-sub-native | 0.26.0 | PASS | full | HINT_MISSING_BUILD_LEDGER · HINT_MISSING_RESOLVE |
| `hint/0.31.0/qwen3-4b/rtxpro6000ws-1g1n-main-native/qbf16-len40960-kvauto` | rtxpro6000ws-1g1n-main-native | 0.31.0 | lite(기동 가능) | lite(선언) | BENCH_MODE_LITE · HINT_MISSING_RESOLVE · HINT_MISSING_SWEEP_LEVELS |
| `hint/0.26.0/qwen3-4b/gb10-1g1n-sub-native/qbf16-len32768-kvturboquant4bitnc-kv11g` | gb10-1g1n-sub-native | 0.26.0 | PASS | full | HINT_MISSING_BUILD_LEDGER · HINT_MISSING_RESOLVE |
| `hint/0.27.1/qwen3-4b/h10080gb-main-native/len32768-kvauto-pleresident` | h10080gb-main-native | 0.27.1 | 미기재(구판) | full | — |
| `hint/0.26.0/qwen3-4b/gb10-sub-sim-kv24g/len32768-kvturboquant3bitnc` | gb10-sub-sim-kv24g | 0.26.0 | 미기재(구판) | 미기재 | HINT_MISSING_BENCH_REPORT · HINT_MISSING_CERTIFICATE · HINT_MISSING_LITE |
| `hint/0.26.0/qwen3-4b/gb10-sub-sim-kv24g/len32768-kvturboquant4bitnc` | gb10-sub-sim-kv24g | 0.26.0 | 미기재(구판) | 미기재 | HINT_MISSING_BENCH_REPORT · HINT_MISSING_CERTIFICATE · HINT_MISSING_LITE |
| `hint/0.26.0/qwen3-4b/gb10-main-sim-kv24g/len32768-kvfp8` | gb10-main-sim-kv24g | 0.26.0 | 미기재(구판) | 미기재 | HINT_MISSING_BENCH_REPORT · HINT_MISSING_CERTIFICATE · HINT_MISSING_LITE |
| `hint/0.26.0/qwen3-4b/gb10-main-sim-kv24g/len32768-kvauto` | gb10-main-sim-kv24g | 0.26.0 | 미기재(구판) | 미기재 | HINT_MISSING_BENCH_REPORT · HINT_MISSING_CERTIFICATE · HINT_MISSING_LITE |

### `granite-4.2-8b` (5)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.35.0/granite-4.2-8b/gb10-1g2n-cluster-native/qbf16-len131072-kvauto` | gb10-1g2n-cluster-native | 0.35.0 | lite(기동 가능) | 미기재 | base_model · 워커 서빙 기록 |
| `hint/0.31.0/granite-4.2-8b/gb10-1g1n-main-native/qbf16-len32768-kvauto-t2610271816` | gb10-1g1n-main-native | 0.31.0 | PASS | full | HINT_MISSING_CAMPAIGN_INSTANCE |
| `hint/0.31.0/granite-4.2-8b/gb10-1g1n-main-native/qbf16-len32768-kvauto-t2610270807` | gb10-1g1n-main-native | 0.31.0 | PASS | full | — |
| `hint/0.31.0/granite-4.2-8b/gb10-1g1n-main-native/qbf16-len32768-kvauto-t2610170951` | gb10-1g1n-main-native | 0.31.0 | PASS | full | — |
| `hint/0.31.0/granite-4.2-8b/gb10-1g1n-main-native/qbf16-len32768-kvauto` | gb10-1g1n-main-native | 0.31.0 | PASS | full | — |

### `muse-glimmer-1.5-30b-nvfp4` (2)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.35.0/muse-glimmer-1.5-30b-nvfp4/rtx4090-1g1n-main-native/qnvfp4a16-len1048576-kvnvfp4-dflash15` | rtx4090-1g1n-main-native | 0.35.0 | PASS | full | HINT_MISSING_CAMPAIGN_INSTANCE |
| `hint/0.35.0/muse-glimmer-1.5-30b-nvfp4/rtx4090-1g1n-main-native/qnvfp4a16-len131072-kvauto` | rtx4090-1g1n-main-native | 0.35.0 | PASS | full | — |

### `deepseek-v4.1-flash-exl3-2.0bpw-sfxnz` (4)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.32.0-g5df63a7203cd/deepseek-v4.1-flash-exl3-2.0bpw-sfxnz/gb10-1g2n-cluster-native/qexl3-len1048576-kvfp8` | gb10-1g2n-cluster-native | 0.32.0-g5df63a7203cd | REFUTE | full | HINT_MISSING_SWEEP_LEVELS |
| `hint/0.32.0-g5df63a7203cd/deepseek-v4.1-flash-exl3-2.0bpw-sfxnz/gb10-1g2n-cluster-native/qexl3-len131072-kvfp8-eager` | gb10-1g2n-cluster-native | 0.32.0-g5df63a7203cd | REFUTE | full | HINT_MISSING_SWEEP_LEVELS |
| `hint/0.30.0/deepseek-v4.1-flash-exl3-2.0bpw-sfxnz/gb10-1g2n-cluster-native/qexl3-len1048576-kvfp8-spec3-densegemv-moeprep-t2610101710` | gb10-1g2n-cluster-native | 0.30.0 | PASS | full | HINT_MISSING_SWEEP_LEVELS |
| `hint/0.30.0/deepseek-v4.1-flash-exl3-2.0bpw-sfxnz/gb10-1g2n-cluster-native/qexl3-len1048576-kvfp8-spec3-densegemv-moeprep` | gb10-1g2n-cluster-native | 0.30.0 | lite(기동 가능) | lite(선언) | BENCH_MODE_LITE · HINT_MISSING_CELL_CONFIG · HINT_MISSING_SWEEP_LEVELS |

### `qwen3.8-flash-next-nvfp4` (21)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.32.0-g5df63a7203cd/qwen3.8-flash-next-nvfp4/gb10-1g2n-cluster-native/qnvfp4-len1048576-kvfp8` | gb10-1g2n-cluster-native | 0.32.0-g5df63a7203cd | PASS | full | HINT_MISSING_SWEEP_LEVELS |
| `hint/0.32.0-g5df63a7203cd/qwen3.8-flash-next-nvfp4/gb10-1g2n-cluster-native/qnvfp4-len262144-kvfp8` | gb10-1g2n-cluster-native | 0.32.0-g5df63a7203cd | REFUTE | full | — |
| `hint/0.31.0/qwen3.8-flash-next-nvfp4/gb10-1g1n-main-native/qnvfp4-len1048576-kvfp8-plemmap` | gb10-1g1n-main-native | 0.31.0 | PASS | full | HINT_MISSING_CAMPAIGN_INSTANCE · HINT_MISSING_SWEEP_LEVELS |
| `hint/0.31.0/qwen3.8-flash-next-nvfp4/gb10-1g2n-cluster-native/qnvfp4-len1048576-kvfp8` | gb10-1g2n-cluster-native | 0.31.0 | REFUTE | full | HINT_MISSING_CAMPAIGN_INSTANCE · HINT_MISSING_RESOLVE · HINT_MISSING_SWEEP_LEVELS |
| `hint/0.30.0/qwen3.8-flash-next-nvfp4/gb10-1g2n-cluster-native/qnvfp4-len262144-kvauto-pleresident` | gb10-1g2n-cluster-native | 0.30.0 | REFUTE | full | — |
| `hint/0.29.0rc6/qwen3.8-flash-next-nvfp4/gb10-1g2n-cluster-native-bare/qnvfp4-len262144-kvauto-plemmap-spec3-eager` | gb10-1g2n-cluster-native-bare | 0.29.0rc6 | 미기재(구판) | full | HINT_MISSING_CERTIFICATE |
| `hint/0.29.0rc6/qwen3.8-flash-next-nvfp4/gb10-1g2n-cluster-native/qnvfp4-len262144-kvfp8-plemmap-spec3-eager` | gb10-1g2n-cluster-native | 0.29.0rc6 | 미기재(구판) | lite(선언) | BENCH_MODE_LITE · HINT_MISSING_CERTIFICATE · HINT_MISSING_SWEEP_LEVELS |
| `hint/0.29.0rc6/qwen3.8-flash-next-nvfp4/gb10-1g2n-cluster-native/qnvfp4-len262144-kvauto-plemmap-spec3-eager` | gb10-1g2n-cluster-native | 0.29.0rc6 | 미기재(구판) | full | HINT_MISSING_CERTIFICATE |
| `hint/0.1.1.dev53+g30118ba27/qwen3.8-flash-next-nvfp4/rtxpro6000x2-main-native/qnvfp4-len524288-kvauto-pleoffload` | rtxpro6000x2-main-native | 0.1.1.dev53+g30118ba27 | 미기재(구판) | 미기재 | HINT_MISSING_CERTIFICATE |
| `hint/0.1.1.dev53+g30118ba27/qwen3.8-flash-next-nvfp4/rtxpro6000x2-main-native/qnvfp4-len1048576-kvauto-pleoffload` | rtxpro6000x2-main-native | 0.1.1.dev53+g30118ba27 | 미기재(구판) | 미기재 | HINT_MISSING_CERTIFICATE |
| `hint/0.1.1.dev53+g30118ba27/qwen3.8-flash-next-nvfp4/rtxpro6000x2-main-native/qnvfp4-len1048576-kvauto-pleresident` | rtxpro6000x2-main-native | 0.1.1.dev53+g30118ba27 | 미기재(구판) | 미기재 | HINT_MISSING_CERTIFICATE |
| `hint/0.1.1.dev53+g30118ba27/qwen3.8-flash-next-nvfp4/rtxpro6000x2-main-native/qnvfp4-len524288-kvauto-pleresident` | rtxpro6000x2-main-native | 0.1.1.dev53+g30118ba27 | 미기재(구판) | 미기재 | HINT_MISSING_CERTIFICATE |
| `hint/0.1.1.dev53+g30118ba27/qwen3.8-flash-next-nvfp4/rtxpro6000x2-main-native/qnvfp4-len262144-kvauto-pleoffload` | rtxpro6000x2-main-native | 0.1.1.dev53+g30118ba27 | 미기재(구판) | 미기재 | HINT_MISSING_CERTIFICATE |
| `hint/0.1.1.dev53+g30118ba27/qwen3.8-flash-next-nvfp4/rtxpro6000x2-main-native/qnvfp4-len262144-kvauto-pleresident` | rtxpro6000x2-main-native | 0.1.1.dev53+g30118ba27 | 미기재(구판) | 미기재 | HINT_MISSING_CERTIFICATE |
| `hint/0.29.0/qwen3.8-flash-next-nvfp4/gb10x2-cluster-native/len262144-kvauto-plemmap` | gb10x2-cluster-native | 0.29.0 | 미기재(구판) | 미기재 | HINT_MISSING_SLAVE_ATTESTATION |
| `hint/0.29.0/qwen3.8-flash-next-nvfp4/gb10x2-cluster-native/len262144-kvauto-pleresident` | gb10x2-cluster-native | 0.29.0 | 미기재(구판) | 미기재 | HINT_MISSING_SLAVE_ATTESTATION |
| `hint/0.29.0/qwen3.8-flash-next-nvfp4/gb10x2-cluster-native/len1048576-kvfp8e4m3-plemmap` | gb10x2-cluster-native | 0.29.0 | 미기재(구판) | 미기재 | HINT_MISSING_SLAVE_ATTESTATION |
| `hint/0.29.0/qwen3.8-flash-next-nvfp4/gb10x2-cluster-native/len1048576-kvauto-plemmap` | gb10x2-cluster-native | 0.29.0 | 미기재(구판) | 미기재 | HINT_MISSING_SLAVE_ATTESTATION |
| `hint/0.29.0/qwen3.8-flash-next-nvfp4/gb10x2-cluster-native/len524288-kvfp8e4m3-plemmap` | gb10x2-cluster-native | 0.29.0 | 미기재(구판) | 미기재 | HINT_MISSING_SLAVE_ATTESTATION |
| `hint/0.29.0/qwen3.8-flash-next-nvfp4/gb10x2-cluster-native/len524288-kvauto-plemmap` | gb10x2-cluster-native | 0.29.0 | 미기재(구판) | 미기재 | HINT_MISSING_SLAVE_ATTESTATION |
| `hint/0.29.0/qwen3.8-flash-next-nvfp4/gb10x2-cluster-native/len262144-kvfp8e4m3-plemmap` | gb10x2-cluster-native | 0.29.0 | 미기재(구판) | 미기재 | HINT_MISSING_SLAVE_ATTESTATION |

### `solar-open2-250b-nota-nvfp4` (2)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.32.0-g5df63a7203cd/solar-open2-250b-nota-nvfp4/gb10-1g2n-cluster-native/qnvfp4-len262144-kvfp8` | gb10-1g2n-cluster-native | 0.32.0-g5df63a7203cd | PASS | full | HINT_MISSING_SWEEP_LEVELS |
| `hint/0.31.0/solar-open2-250b-nota-nvfp4/gb10-1g2n-cluster-native/qnvfp4-len1048576-kvfp8` | gb10-1g2n-cluster-native | 0.31.0 | PASS | full | HINT_MISSING_CAMPAIGN_INSTANCE · HINT_MISSING_RESOLVE · HINT_MISSING_SWEEP_LEVELS |

### `lfm2.5-2.6b` (4)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.31.0/lfm2.5-2.6b/gb10-1g1n-sub-native/qbf16-len32768-kvauto-t2610291845` | gb10-1g1n-sub-native | 0.31.0 | PASS | full | HINT_MISSING_BUILD_LEDGER |
| `hint/0.31.0/lfm2.5-2.6b/gb10-1g1n-sub-native/qbf16-len32768-kvauto-t2610271715` | gb10-1g1n-sub-native | 0.31.0 | PASS | full | HINT_MISSING_BUILD_LEDGER |
| `hint/0.31.0/lfm2.5-2.6b/gb10-1g1n-sub-native/qbf16-len32768-kvauto-t2610162309` | gb10-1g1n-sub-native | 0.31.0 | lite(기동 가능) | lite(선언) | BENCH_MODE_LITE · HINT_MISSING_BUILD_LEDGER · HINT_MISSING_SWEEP_LEVELS |
| `hint/0.31.0/lfm2.5-2.6b/gb10-1g1n-sub-native/qbf16-len32768-kvauto` | gb10-1g1n-sub-native | 0.31.0 | PASS | full | HINT_MISSING_BUILD_LEDGER · HINT_MISSING_CELL_CONFIG · HINT_MISSING_CELL_STATUS · HINT_MISSING_LOCKSET · HINT_MISSING_RESOLVE |

### `minicpm5-2b` (6)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.31.0/minicpm5-2b/gb10-1g1n-main-native/qbf16-len32768-kvauto-t2610291840` | gb10-1g1n-main-native | 0.31.0 | PASS | full | — |
| `hint/0.31.0/minicpm5-2b/gb10-1g1n-main-native/qbf16-len32768-kvauto-t2610271814` | gb10-1g1n-main-native | 0.31.0 | PASS | full | HINT_MISSING_CAMPAIGN_INSTANCE |
| `hint/0.31.0/minicpm5-2b/gb10-1g1n-main-native/qbf16-len32768-kvauto-t2610270824` | gb10-1g1n-main-native | 0.31.0 | PASS | full | HINT_MISSING_CAMPAIGN_INSTANCE |
| `hint/0.31.0/minicpm5-2b/gb10-1g1n-main-native/qbf16-len32768-kvauto-t2610270714` | gb10-1g1n-main-native | 0.31.0 | PASS | full | — |
| `hint/0.31.0/minicpm5-2b/gb10-1g1n-main-native/qbf16-len32768-kvauto-t2610162139` | gb10-1g1n-main-native | 0.31.0 | lite(기동 가능) | lite(선언) | BENCH_MODE_LITE · HINT_MISSING_SWEEP_LEVELS |
| `hint/0.31.0/minicpm5-2b/gb10-1g1n-main-native/qbf16-len32768-kvauto` | gb10-1g1n-main-native | 0.31.0 | PASS | full | — |

### `gemma-4-26b-a4b-it` (3)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.31.0/gemma-4-26b-a4b-it/gb10-1g1n-main-native/qbf16-len262144-kvfp8-t2610271817` | gb10-1g1n-main-native | 0.31.0 | PASS | full | HINT_MISSING_CAMPAIGN_INSTANCE |
| `hint/0.31.0/gemma-4-26b-a4b-it/gb10-1g1n-main-native/qbf16-len262144-kvfp8-t2610271153` | gb10-1g1n-main-native | 0.31.0 | PASS | full | — |
| `hint/0.31.0/gemma-4-26b-a4b-it/gb10-1g1n-main-native/qbf16-len262144-kvfp8` | gb10-1g1n-main-native | 0.31.0 | PASS | full | HINT_MISSING_CAMPAIGN_INSTANCE |

### `granite-4.2-30b` (3)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.30.0/granite-4.2-30b/gb10-1g1n-main-native/qbf16-len131072-kvauto-t2610271816` | gb10-1g1n-main-native | 0.30.0 | PASS | full | HINT_MISSING_CAMPAIGN_INSTANCE · HINT_MISSING_RESOLVE |
| `hint/0.30.0/granite-4.2-30b/gb10-1g1n-main-native/qbf16-len131072-kvauto` | gb10-1g1n-main-native | 0.30.0 | PASS | full | HINT_MISSING_RESOLVE |
| `hint/0.30.0/granite-4.2-30b/gb10-1g1n-main-native/qbf16-len131072-kvauto-kv33g` | gb10-1g1n-main-native | 0.30.0 | PASS | full | — |

### `qwen3.8-flash-next-fp8` (11)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.31.0/qwen3.8-flash-next-fp8/gb10-1g2n-cluster-native/qfp8-len1048576-kvfp8-plemmap` | gb10-1g2n-cluster-native | 0.31.0 | REFUTE | full | HINT_MISSING_CAMPAIGN_INSTANCE · HINT_MISSING_RESOLVE · HINT_MISSING_SWEEP_LEVELS |
| `hint/0.1.1.dev53+g30118ba27/qwen3.8-flash-next-fp8/rtxpro6000x2-main-native/qfp8-len262144-kvauto-pleresident` | rtxpro6000x2-main-native | 0.1.1.dev53+g30118ba27 | 미기재(구판) | 미기재 | HINT_MISSING_CERTIFICATE |
| `hint/0.1.1.dev53+g30118ba27/qwen3.8-flash-next-fp8/rtxpro6000x2-main-native/qfp8-len262144-kvauto-pleoffload` | rtxpro6000x2-main-native | 0.1.1.dev53+g30118ba27 | 미기재(구판) | 미기재 | HINT_MISSING_CERTIFICATE |
| `hint/0.1.1.dev53+g30118ba27/qwen3.8-flash-next-fp8/rtxpro6000x2-main-native/qfp8-len1048576-kvauto-pleoffload` | rtxpro6000x2-main-native | 0.1.1.dev53+g30118ba27 | 미기재(구판) | 미기재 | HINT_MISSING_CERTIFICATE |
| `hint/0.1.1.dev53+g30118ba27/qwen3.8-flash-next-fp8/rtxpro6000x2-main-native/qfp8-len524288-kvauto-pleoffload` | rtxpro6000x2-main-native | 0.1.1.dev53+g30118ba27 | 미기재(구판) | 미기재 | HINT_MISSING_BENCH_REPORT · HINT_MISSING_CERTIFICATE · HINT_MISSING_PII_TERMS |
| `hint/0.29.0/qwen3.8-flash-next-fp8/gb10x2-cluster-native/len1048576-kvfp8e4m3-plemmap` | gb10x2-cluster-native | 0.29.0 | 미기재(구판) | 미기재 | HINT_MISSING_SLAVE_ATTESTATION |
| `hint/0.29.0/qwen3.8-flash-next-fp8/gb10x2-cluster-native/len1048576-kvauto-plemmap` | gb10x2-cluster-native | 0.29.0 | 미기재(구판) | 미기재 | HINT_MISSING_SLAVE_ATTESTATION |
| `hint/0.29.0/qwen3.8-flash-next-fp8/gb10x2-cluster-native/len524288-kvfp8e4m3-plemmap` | gb10x2-cluster-native | 0.29.0 | 미기재(구판) | 미기재 | HINT_MISSING_SLAVE_ATTESTATION |
| `hint/0.29.0/qwen3.8-flash-next-fp8/gb10x2-cluster-native/len524288-kvauto-plemmap` | gb10x2-cluster-native | 0.29.0 | 미기재(구판) | 미기재 | HINT_MISSING_SLAVE_ATTESTATION |
| `hint/0.29.0/qwen3.8-flash-next-fp8/gb10x2-cluster-native/len262144-kvfp8e4m3-plemmap` | gb10x2-cluster-native | 0.29.0 | 미기재(구판) | 미기재 | HINT_MISSING_SLAVE_ATTESTATION |
| `hint/0.29.0/qwen3.8-flash-next-fp8/gb10x2-cluster-native/len262144-kvauto-plemmap` | gb10x2-cluster-native | 0.29.0 | 미기재(구판) | 미기재 | HINT_MISSING_SLAVE_ATTESTATION |

### `ornith-1.5-9b` (1)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.31.0/ornith-1.5-9b/gb10-1g1n-sub-native/qbf16-len32768-kvauto` | gb10-1g1n-sub-native | 0.31.0 | PASS | full | HINT_MISSING_BUILD_LEDGER · HINT_MISSING_CELL_CONFIG · HINT_MISSING_CELL_STATUS · HINT_MISSING_LOCKSET · HINT_MISSING_RESOLVE |

### `qwen3-32b` (1)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.31.0/qwen3-32b/rtxpro6000ws-1g1n-main-native/qbf16-len40960-kvauto` | rtxpro6000ws-1g1n-main-native | 0.31.0 | lite(기동 가능) | lite(선언) | BENCH_MODE_LITE · HINT_MISSING_RESOLVE · HINT_MISSING_SWEEP_LEVELS |

### `muse-glimmer-30b` (1)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.31.0/muse-glimmer-30b/rtxpro6000ws-1g1n-main-native/qbf16-len131072-kvauto` | rtxpro6000ws-1g1n-main-native | 0.31.0 | lite(기동 가능) | lite(선언) | BENCH_MODE_LITE · HINT_MISSING_RESOLVE · HINT_MISSING_SWEEP_LEVELS |

### `ornith-1.5-35b-a3b` (1)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.30.0/ornith-1.5-35b-a3b/gb10-1g1n-sub-native/qbf16-len262144-kvauto-moetriton-kv8g` | gb10-1g1n-sub-native | 0.30.0 | PASS | full | HINT_MISSING_APPLIED_SET · HINT_MISSING_BUILD_LEDGER · HINT_MISSING_RESOLVE |

### `qwen3.8-27b` (8)

| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |
|---|---|---|---|---|---|
| `hint/0.28.0/qwen3.8-27b/rtxpro6000x2-main-native/qfp8-len1000000-kvfp8` | rtxpro6000x2-main-native | 0.28.0 | 미기재(구판) | 미기재 | HINT_MISSING_LITE |
| `hint/0.28.0/qwen3.8-27b/rtxpro6000x2-main-native/len262144-kvfp8` | rtxpro6000x2-main-native | 0.28.0 | 미기재(구판) | 미기재 | HINT_MISSING_LITE |
| `hint/0.28.0/qwen3.8-27b/rtxpro6000x2-main-native/qfp8-len262144-kvfp8` | rtxpro6000x2-main-native | 0.28.0 | 미기재(구판) | 미기재 | HINT_MISSING_LITE |
| `hint/0.28.0/qwen3.8-27b/rtxpro6000x2-main-native/qfp8-len262144-kvauto` | rtxpro6000x2-main-native | 0.28.0 | 미기재(구판) | 미기재 | HINT_MISSING_LITE |
| `hint/0.28.0/qwen3.8-27b/rtxpro6000-main-native/qfp8-len524288-kvfp8` | rtxpro6000-main-native | 0.28.0 | 미기재(구판) | 미기재 | HINT_MISSING_LITE |
| `hint/0.28.0/qwen3.8-27b/rtxpro6000-main-native/len262144-kvfp8` | rtxpro6000-main-native | 0.28.0 | 미기재(구판) | 미기재 | HINT_MISSING_LITE |
| `hint/0.28.0/qwen3.8-27b/rtxpro6000-main-native/qfp8-len262144-kvauto` | rtxpro6000-main-native | 0.28.0 | 미기재(구판) | 미기재 | HINT_MISSING_LITE |
| `hint/0.28.0/qwen3.8-27b/rtxpro6000-main-native/qfp8-len262144-kvfp8` | rtxpro6000-main-native | 0.28.0 | 미기재(구판) | 미기재 | HINT_MISSING_LITE |

<!-- HINTS:END -->
