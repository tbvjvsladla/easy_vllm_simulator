# easy-vllm

> **복잡한 로컬 LLM 서빙 절차를 코드에이전트와의 협업으로 위임합니다.**
>
> *Upstream-tracking vLLM container & serving-strategy generator — portable skeleton + generation engine + 타겟 GPU 서빙 시뮬레이터.*

---

## 프로젝트가 해결하는 문제

자체 LLM 호스팅 서버에서 **동시 요청과 고속 추론**을 달성하려면 **vLLM**·SGLang·TensorRT-LLM 같은 전용 추론 엔진을 써야 합니다. 그러나 실제 구축 현장에서는 매번 두 가지 난제가 반복됩니다.

1. **빌드**: vLLM은 PyTorch·CUDA·GPU 드라이버 의존성이 얽혀 있어 **컨테이너(샌드박스)화**가 사실상 표준입니다.
2. **서빙**: 모델이 GPU 메모리 안에 안전하게 들어가면서도 목표 속도를 내는 **CLI 인자 조합**을 찾아야 합니다.

이 두 문제는 모델, vLLM 버전, GPU 아키텍처가 바뀔 때마다 전혀 다른 해법을 요구합니다. 한 번 성공한 노하우를 다음 모델에 그대로 재사용하기 어렵고 비전공자에게는 높은 진입장벽이며 전문가에게도 반복되는 소모전이 됩니다.

**easy-vllm은 이 두 과정을 코드에이전트에게 체계적으로 위임합니다.**

<img src="./assets/skill-ecosystem.svg" alt="easy-vllm-simulator 6종 스킬 생태계와 Long E2E 파이프라인 — 상단의 재귀적 지식 사서 wiki-desk가 근거를 제공하고, 설치 1종(terraforming_node), 런타임 3종(upstream-version-watch, vllm-recipe-explorer, adversarial-benchmark), 토큰노믹스 1종(hint-publisher)이 순차 연결되며, 하단의 campaigns(progress-monitor 전신) 아티팩트 체인이 세션을 이어 준다" width="100%">

> **핵심 개발 철학**: easy-vllm은 완성된 컨테이너와 서빙 명령어 모음집이 아니라 **스켈레톤 + 생성엔진**입니다. 저장소에는 골격과 계약 양식만 담겨 있으며 저장소를 클론해 에이전트를 실행하는 순간 사용자의 하드웨어에 맞춘 컨테이너와 서빙 레시피가 생성됩니다.

### 6종 스킬과 Long E2E 운영 체계 한눈에 보기

| 분류 | 이름 | 핵심 역할 |
|---|---|---|
| **설치 스킬 (1종)** | `terraforming_node` | HW 스캔 → `manifest.yaml` 계약서 작성, 선택적 노드 블랙박스(L1~L3) 설치, 멀티노드 A2A 통신·성능 게이트 수립 |
| **런타임 스킬 ①** | `upstream-version-watch` | 4단계 결정론 해소 → Prebuilt Wheel / Source Build 분기, `arch-wall` 3중 빌드 패치, 멀티노드 빌드킷 배달 |
| **런타임 스킬 ②** | `vllm-recipe-explorer` | 메모리 예산 부등식(Generate & Filter) + 스모크 수렴(Loop Until Done) → `3+1+1` 이식 산출물 생성 |
| **런타임 스킬 ③** | `adversarial-benchmark` | 3중 루브릭(루프라인·외부 실측·사용자 목표)과 Devil's Advocate 편향 차단 → `PASS` 인증서 / `REFUTE` 재탐색 |
| **재귀적 개선 (1종)** | `wiki-desk` | Rust 3.1.0 기반 OKF 0.2 단일 포인터 서고, 권위 랭킹 기반 근거 회수, 사람(귀추) 참여형 헌법 진화 지원 |
| **토큰노믹스 (1종)** | `hint-publisher` | 성공·실패(안티패턴) 서빙 이력을 `hint/*` 태그로 발행, `HINTS.md` 자동 갱신, `match` warm-start로 탐색 토큰 절감 |
| **Long E2E 절차** | `campaigns/` | `progress-monitor` 스킬의 전신 — 파일 기반 `proof{ok, source}` 상태 이관, 세션 리볼버, 노드별 병렬 배정 |

---

## 0. 이너 하네스 에그노스틱 정책 — Claude Code · Codex CLI · Antigravity CLI

easy-vllm은 특정 코드에이전트 제품에 종속되지 않습니다. 이 저장소가 배포하는 것은 사람이 설계한 **아우터 하네스(outer harness)** — 헌법·스킬·정책 원장·캠페인 체인·문서 규약 — 이며 그 위에서 실제 파일을 읽고 명령을 수행하는 **이너 하네스(inner harness)** 는 교체 가능한 실행 부품입니다.

<img src="./assets/outer-inner-harness.svg" alt="아우터 하네스 정본과 교체 가능한 이너 하네스 3종(Claude Code, Codex CLI, Antigravity CLI) 어댑터 구조 — init_harness.sh 1회 초기화로 skills/ 상대 링크와 로컬 권한을 연결하고, 하네스 전환 시 캠페인 아티팩트로 인계한다" width="100%">

| 구분 | 아우터 하네스 (이 저장소 · 사람이 설계) | 이너 하네스 (교체 가능 · 실행 도구) |
|---|---|---|
| 구성 요소 | 헌법(`AGENTS.md`·`rules/`) · 6종 스킬 · 정책 18종(조항 78개) · `campaigns/` · `manifest.yaml` | `Claude Code` · `Codex CLI` · `Antigravity CLI (agy)` |
| 권위 | 토폴로지 · 소유 · 승인 · 증거의 **단일 정본** | 진입문서 · 스킬 발견 · 권한 · 세션 · 예산의 **어댑터 문법** |
| 변경 주체 | 사람의 헌법 개정(§6-5) | 어댑터 교체만으로 전환 — 과업 · 승인 · 캠페인 상태 유지 |

모델 선택과 실행 위치를 정책으로 분리하는 자율 에이전트 운영 원칙([Factory vs Cursor](https://factory.com/articles/factory-vs-cursor) · [Cursor — 자율 에이전트](https://cursor.com/ko/workflows/autonomous-agents))을 한 단계 바깥으로 확장했습니다. 모델뿐 아니라 **에이전트 CLI 자체를 교체해도** 축적한 규칙과 작업 이력이 그대로 이어집니다.

### 3종 이너 하네스 연결 규약

| 이음매 | Claude Code | Codex CLI | Antigravity CLI (`agy`) |
|---|---|---|---|
| **진입문서** | `CLAUDE.md` (`@AGENTS.md` 참조) | `AGENTS.md` | `AGENTS.md` |
| **스킬 발견** | `.claude/skills/` (`skills/` 상대 링크) | `.agents/skills/` (`skills/` 상대 링크) | `.agents/skills/` (`skills/` 상대 링크) |
| **로컬 권한 설정** | `.claude/settings.local.json` | `.codex/config.toml` | `.agents/agy-settings.local.json` |
| **실행 진입점** | `bash scripts/e2e.sh claude` | `bash scripts/e2e.sh codex` | `bash scripts/e2e.sh agy` |

모든 스킬의 정본은 저장소 루트의 `skills/` 한 곳에만 두며 각 이너 하네스는 상대 심볼릭 링크로 정본을 참조합니다. 최초 1회 아래 명령으로 로컬 설정과 `.githooks` 경로를 초기화할 수 있으며 기존 로컬 설정은 덮어쓰지 않습니다.

```bash
bash scripts/init_harness.sh
```

### 3종 이너하네스 권한 해제 및 동기화 방법

최초 1회 `init_harness.sh`만 실행하면 세 하네스의 권한이 같은 금지선(`rm`·`bash -c`·`git push --force`·보호 경로 쓰기 등) 아래로 맞춰지고, 이후에는 **옵션 없이** 각 CLI를 띄우면 됩니다. `Antigravity CLI`는 `--settings` 없이 실행하면 `.agents/agy-settings.local.json`을 읽지 않으므로, `init_harness.sh`가 만드는 프로젝트 훅(`.agents/hooks.json`)이 같은 정책 파일을 직접 적용해 자동 승인합니다.

![3종 이너하네스 권한 해제 및 동기화](assets/harness-permission-sync.svg)

```bash
bash skills/terraforming_node/scripts/build_rust_packages.sh   # space_gate 등 Rust 바이너리 빌드 (git 미추적 · pull 후 재빌드 필요)
rm -f .agents/hooks.json                                       # 구버전 agy 훅 삭제 (재생성용 · 최초 설치면 생략 가능)
rm -f .agents/agy-settings.local.json                          # 구버전 agy 정책 삭제 (재생성용 · 최초 설치면 생략 가능)
bash scripts/init_harness.sh              # 3종 권한 설정 + agy 훅 생성 (이미 있는 파일은 덮어쓰지 않음)
agy                                       # Antigravity CLI — 옵션 없이 자동 승인
claude --permission-mode auto             # Claude Code — auto 모드 (금지선 유지)
codex                                     # Codex CLI — .codex/config.toml YOLO 권한 자동 적용
bash scripts/e2e.sh agy                   # 표준 런처 — agy | claude | codex
```

| 하네스 | 실행 | 권한이 오는 곳 | 비고 |
|---|---|---|---|
| Antigravity CLI | `agy` | `.agents/agy-settings.local.json` + `.agents/hooks.json` 훅(`space_gate`) | 훅이 정책을 적용 — 금지선 명령은 `deny`, 일반 명령은 `auto_approve`, 정책 파일이 없거나 읽을 수 없으면 승인하지 않고 agy 자체 확인으로 넘김 |
| Claude Code | `claude --permission-mode auto` | `.claude/settings.local.json` | auto 모드에서도 금지선은 유지 |
| Codex CLI | `codex` | `.codex/config.toml` (추적) | YOLO 권한이 설정으로 적용 |

`.agents/hooks.json`·`.agents/agy-settings.local.json`은 노드 로컬 파일이라 Git에 올라가지 않으며, 클론마다 `init_harness.sh`가 경로를 렌더링해 만듭니다. 훅 실행파일은 Rust(`skills/terraforming_node/rust`)이므로 처음 한 번 `bash skills/terraforming_node/scripts/build_rust_packages.sh`로 빌드되어 있어야 합니다. 세 하네스를 `bash scripts/e2e.sh {agy|claude|codex}`로 바꿔 실행해도 과업과 승인 상태는 이어집니다.

> **업그레이드 주의사항**: `space_gate`는 Git에 올라가지 않는 로컬 Rust 바이너리이고 `init_harness.sh`는 이미 있는 `.agents/hooks.json`·`.agents/agy-settings.local.json`을 덮어쓰지 않습니다. 그래서 기존 노드에서 `git pull`만 하면 구버전 바이너리와 구 훅이 남아, `agy` 자동 승인이 풀리거나 `Run this command?` 확인 팝업이 계속 뜰 수 있습니다. 이때는 `build_rust_packages.sh`로 다시 빌드하고, 두 로컬 파일을 지운 뒤 `init_harness.sh`를 다시 실행하세요(위 코드블록의 처음 네 줄).

> **멀티노드(`multi-node`) 적용 안내**: `sync_to_sub.sh`는 서브의 `.agents/hooks.json`·`.agents/agy-settings.local.json`·`.claude/settings.local.json`·`.codex`를 전송 대상에서 제외하고 `init_harness.sh`도 실행하지 않습니다. 소스 오버레이를 배달한 뒤에는 이번 배달이 바꾸는 Rust crate가 있고 서브가 받는 빌드 평면(`tool_plane`)이 비어 있지 않을 때만, 서브에서 `build_rust_packages.sh --offline`을 자동으로 실행합니다(실패 시 exit 14, 배달 내용은 유지). 따라서 **메인노드는 위 명령을 직접 실행**하고, **서브노드의 훅·정책 파일 재생성은 서브에 접속해 `rm -f .agents/hooks.json .agents/agy-settings.local.json` 뒤 `bash scripts/init_harness.sh`를 직접 실행**해야 합니다. 서브의 바이너리가 최신 소스보다 낡았다고 의심되면 같은 자리에서 `build_rust_packages.sh`도 직접 실행하세요.

### 하네스 전환 및 위임 불변식

- **전환이 과업을 초기화하지 않습니다**: 기존 승인·캠페인·진행 상태는 그대로 계승합니다. 다만 한 하네스의 네이티브 세션 ID를 다른 하네스에서 재사용하지 않고 **캠페인 아티팩트(§5)** 로 인계합니다.
- **실행 성공과 업무 완료를 구분합니다**: CLI 프로세스의 `exit 0`만으로는 완료를 인정하지 않으며 대체 실행한 하네스의 결과를 원래 요청받은 하네스의 성공으로 기재하지 않습니다.
- **A2A 위임 권한은 2개 평면으로 분리합니다**: 호출자 평면(메인 하네스의 위임 실행 권한)과 워커 평면(서브 하네스의 실행 권한) 모두 테라포밍 시 사람이 설치·검증하는 프로비저닝 사실이며 에이전트가 대화 중 스스로 권한을 넓히지 않습니다.
- **실행자는 통제변인이 아닙니다**: A2A 위임은 `provider × backend × model` 순서의 **러너 사다리**로 선언하며 한도 소진·인증 오류·미도달 같은 실행자 평면 실패에서만 다음 순위로 회전합니다.

> **실증 이력**: 메인·서브 모두 네이티브 `Codex CLI`로 싱글 2셀 E2E(MiniCPM5-2B · LFM2.5-2.6B)와 멀티 4종 공식 vLLM 0.32.0 TP2 E2E(Qwen3.8-Flash-Next · Solar-Open2-250B · DeepSeek-V4-Flash · V4.1-Flash-EXL3)를 동일 아우터 하네스 위에서 빌드→서빙→벤치→hint 발행까지 완주했습니다([싱글](docs/report/harness_26102918_싱글_2셀_E2E_완료.md) · [멀티](docs/report/harness_26103005_멀티4종_v032_E2E_완료.md)). 하네스 전환·세션 결속·중복 실행 방지는 `selftest_harness_switch.sh`가 음성대조로 검증합니다.

---

## 1. 설치 스킬 — `terraforming_node`

저장소를 클론하고 `Claude Code`, `Codex CLI`, `Antigravity CLI` 중 원하는 이너 하네스를 띄운 뒤 첫 질문을 입력합니다.

> **사용자**: 이 프로젝트로 무엇을 시작해야 해?
>
> **에이전트**: 먼저 사용자 환경부터 파악해야 합니다. 이 프로젝트는 하드웨어에 맞춰 vLLM 컨테이너와 서빙 전략을 직접 생성하는 구조라서, 환경 확인 전에는 일반 안내만 제공합니다. GPU·OS·모델 저장 위치를 모르는 상태에서 "TP 8로 띄우세요" 같은 근거 없는 답을 지어내지 않도록 잠겨 있습니다. 사용하려는 환경이 **노드 한 대**인가요, **여러 대**인가요?

이 대화로 설치 스킬 `terraforming_node`가 시작됩니다. 역할은 세 가지입니다.
**① 환경기술서(`manifest.yaml`) 작성 · ② 선택적 안전 장치(노드 블랙박스) 설치 · ③ 멀티노드 A2A 통신 체계 수립.**

<img src="./assets/terraforming-node.svg" alt="설치 스킬 terraforming_node — 공통 온보딩(HW 스캔과 HITL 인터뷰로 manifest.yaml 생성, 선택적 노드 블랙박스 L1/L2/L3)과 멀티노드 A2A 하네스(메인 오케스트레이터와 서브 원격 워커 간 SSH 제어면, 문서 회수면, 고속 RDMA 데이터면 및 fail-closed 성능 게이트)" width="100%">

### 1-1. HW 스캔과 환경기술서(`manifest.yaml`)

`terraforming_node`는 프로젝트가 사용자 환경에 맞게 동작하도록 토양을 정비하는 첫 단계입니다. 이 스킬이 생성하는 `output/<topology>/manifest.yaml`은 뒤따르는 모든 런타임 스킬이 vLLM 빌드 설정, 모델 서빙 전략, 루프라인 이론치를 판단할 때 참조하는 **단일 계약서**입니다.

```yaml
# output/<topology>/manifest.yaml — 모든 런타임 스킬이 읽는 단일 환경 계약서

# ── 하드웨어 사실 (대부분 자동 탐지) ──────────────────────────────
topology: single              # 산출물 통로 결정 (output/single | output/multi)
cpu_arch: "aarch64"           # [빌드] NGC 베이스 이미지·manylinux wheel 선정 입력
cuda_version: "132"           # [빌드] NGC 태그 해소 입력
gpus_per_node: 1              # [서빙] tp = len(nodes) × gpus_per_node 산정
gpu_model: "NVIDIA GB10"      # [서빙] VRAM 예산·KV 클램프 / [벤치] 루프라인 이론치

# ── 시스템 전체 개방 스위치 ─────────────────────────────────────
terraforming:
  complete: false             # false이면 런타임 3종 스킬이 모두 info-only로 잠김
  branch_verified: false      # git 브랜치 ↔ topology ↔ 스캔 결과 3자 일치 통과 여부
  scanned_at: ""              # 검증 스캔 시각

# ── 모델 획득 경로 (인터뷰 확정) ────────────────────────────────
model_source: managed         # managed(NAS read-only) | ephemeral(임시) | custom(지정경로)
nas_model_path: /mnt/models   # [서빙] 컨테이너 /app/models로 read-only 마운트되는 원본
# HF 토큰은 manifest에 기록하지 않으며, 비추적 워크스페이스 envs/.env의 HF_TOKEN을 사용합니다.

host_safety:
  installed: true             # 노드 블랙박스 설치 여부 (Y/N 선택)

# ── 멀티노드 전용 영역 ──────────────────────────────────────────
interconnect:
  type: RoCE v2               # [서빙] 분산 NCCL 경로 결정
  gid_index: 3
  bandwidth_gbps: 218         # 성능 게이트 기준선 (합산 180 Gbps 미만이면 fail-closed)
  platform_preset: dgx-spark-gb10
nodes:
  - role: main
    host: <IP_or_hostname>
    ssh_user: <user>
    work_dir: <레포 절대경로>   # 배달·스모크 스크립트가 경로를 여기서 해소(하드코딩 금지)
  - role: sub
    host: <IP_or_hostname>
    ssh_user: <user>
    work_dir: <레포 절대경로>
```

HW 스캔은 반드시 사용자의 HITL(Human-In-The-Loop) 승인을 거쳐 수행하며 이후 하드웨어 구성이 바뀌면 변화를 감지해 기술서 개정을 요청합니다.

### 1-2. 노드 블랙박스 — 통합메모리 호스트 하드다운 방어 (선택 · `sudo`)

`manifest.yaml` 작성이 끝나면 에이전트는 선택 사항으로 **노드 블랙박스** 설치를 제안합니다. GB10 같은 통합메모리 머신은 GPU 메모리와 시스템 메모리가 결합되어 있어 GPU OOM이 곧 호스트 하드다운을 일으킵니다. 하드다운이 발생하면 디스크에 일반 로그를 남길 여유조차 없으므로 항공기 블랙박스처럼 평시에는 조용히 기록하고 사고 시 유일한 사후 증거를 남기는 3단계 감지기를 제공합니다. 일반 PC(discrete GPU) 환경에서는 GPU OOM이 호스트를 죽이지 않으므로 생략할 수 있습니다.

| 레벨 | 재부팅 | 수행 기능 |
|---|---|---|
| **L1** | 불필요 | 1초 주기 수집기 · **ETA 워치독** · 이벤트 통합 · 로그 수명 집행 · `earlyoom` |
| **L2** | 불필요(peer 필요) | **netconsole** 교차 스트리밍 — 멀티노드 전용(단일노드는 `N/A`로 기록) |
| **L3** | 1회 | 사후 포착용 **`efi_pstore`** 확보(`crashkernel`·`ramoops` 제거) |

`sudo` 명령과 재부팅은 에이전트가 임의로 실행하지 않고 `docs/request/`에 사람 수행 지시서를 발행해 사용자가 직접 적용합니다.

### 1-3. 멀티노드 A2A 하네스 — 제어면 · 회수면 · 고속 데이터면

멀티노드 분산 환경에서는 `terraforming_node`가 **행동 규정**, **환경·인터페이스**, **안전 불변식** 세 층의 상위 하네스를 기동합니다. 메인노드(오케스트레이터)와 서브노드(원격 워커)는 [A2A(Agent2Agent)](https://a2a-protocol.org/latest/specification/) 구조를 본떠 SSH로 제어 명령을 전달하고 워커가 자율 수행한 결과를 구조화 관측과 문서로 회수합니다.

<img src="./assets/node-orchestrator-a2a.svg" alt="노드 오케스트레이터 A2A 통신 아키텍처 — 메인노드(terraforming-main)의 relay.sh, agent_control.sh, ProviderAdapter·ProviderCapabilities·ProviderRegistry 3종 어댑터(claude_code, codex_cli, agy), 통합 Transport(SSH_HARDENING, flock, setsid 워치독)가 제어면(SSH)·회수면(NormalizedObservation과 문서)·고속 데이터면(RDMA)으로 서브노드(terraforming-runtime)의 워커 권한 평면, 방향성 permission_drift, space_gate, bootstrap_canary 및 Ray 분산 서빙과 통신하는 구조" width="100%">

| 하네스 계층 | 멀티노드 구성 요소 |
|---|---|
| **행동 규정** | 서브 페르소나(`CLAUDE.md`/`AGENTS.md`)는 얇게 유지 — *무엇을 만들지*만 전달하고 *어떻게 만들지*는 워커 자율에 맡김 |
| **환경·인터페이스** | `manifest.yaml`의 `nodes[]`·`interconnect`, 서브 워크스페이스 렌더·배달(`sync_to_sub.sh`), 능력카드, `tasks/<id>.json`("파일=세션"), 문서 기반 상향 회수 |
| **안전 불변식** | A2A 위임 키 검증, 성능 게이트 fail-closed, 동질성 하드블록, 스코프드 권한·방향성 드리프트 차단, 무단 스캔·코드 회수 금지, 경로 자동 신설 금지 |

#### 노드 오케스트레이터 통신 계층 (어댑터 · 통합 전송 · 구조화 회수)

메인노드의 제어·위임 경로는 `relay.sh` → `agent_control.sh` 단일 진입점에서 **추상화 계층(`ProviderAdapter` · `ProviderCapabilities` · `ProviderRegistry`)** 과 **통합 `Transport`(`transport.rs`)** 를 거쳐 서브노드와 통신합니다. 전체 제어·회수 런타임은 Python과 `jq`에 의존하지 않는 **오프라인 Rust ELF**로 동작합니다.

| 계층 | 담당 모듈 | 동작 방식 및 안전 경계 |
|---|---|---|
| **추상화 · 어댑터** | `provider/{mod,common}.rs`, `provider_{claude_code,codex_cli,agy}.rs` | `claude_code`(v1) · `codex_cli`(v2) · `agy`(v2)를 공통 trait과 10개 capability로 통합. 오케스트레이터·릴레이·카나리는 provider 이름 분기 대신 capability와 trait 메서드만 조회 |
| **러너 사다리 회전** | `relay.sh`, `classify_runner_failure` | HTTP 429·인증 오류·`rc 127`(바이너리 부재) 같은 **실행자 평면 실패**에서만 다음 슬롯으로 회전. `rc 255`(SSH 전송 실패)와 미지 오류·권한 거부는 회전하지 않고 fail-closed 중단 |
| **통합 Transport** | `transport.rs` | `SSH_HARDENING`(`-F /dev/null`, `BatchMode=yes`, `StrictHostKeyChecking=yes`, 포트/에이전트 포워딩 차단), 비차단 작업공간 락 `flock`(`output/.a2a-worker.lock`, 충돌 시 `rc 75`), `setsid` 원격 데드라인 워치독(`Framed` · `Passthrough` · `ClaudeLegacy`, `SIGTERM` → 유예 → `SIGKILL`) |
| **구조화 회수** | `NormalizedObservation`, `c22_live_capture.sh` | 각 하네스의 `stream-json`·`jsonl` 원시 이벤트를 공통 도구 실행/거부 이벤트로 정규화하고, C22 실증 캡처도 `jq` 없는 순수 Bash JSON 파서로 수집. 메인으로 회수하는 대상은 `tasks/<id>.json`과 `docs/`로 제한 |

#### 메인·서브 런타임 분리 및 양 노드 권한 드리프트 경계

- **크레이트 물리 분리**: 메인 전용 오케스트레이터(`terraforming-main`, `rust-main/`)와 서브 배달 런타임(`terraforming-runtime`, `rust/`)을 별도 크레이트로 분리합니다. `sync_to_sub.sh` 오버레이 배달은 `rust/`만 서브로 전송하고 `rust-main/`은 내려보내지 않으며, 서브 저장소는 `origin` 원격이 없는 로컬 Git 전용으로 유지합니다.
- **방향성 권한 드리프트 검증**: 서브 워커의 3종 권한 파일(`.claude/settings.local.json`, `.codex/{config.toml,rules/sub.rules}`, `.agents/agy-settings.local.json`)은 사람이 직접 설치합니다. `harness_permission_probe.sh --permission-drift`가 `compare_claude` · `compare_codex_lines` · `compare_agy`로 스테이징 대비 방향성 드리프트(`wider > differs > narrower > match`)를 판정해 `wider`·`differs`를 fail-closed 차단합니다.
- **실행 경계와 왕복 카나리**: 서브에서는 `space_gate` PreToolUse 훅과 `scoped_rm` 삭제 단일 출구, 격리 검증용 `isolated_agy`가 파일 변경 경계를 지킵니다. `bootstrap_canary`는 3종 이너 하네스의 로컬 실행과 메인→서브 SSH 왕복 위임이 실제 설정 위에서 성립하는지 실증 확인합니다.

인터커넥트 대역폭이 합격선에 못 미치면 에이전트는 `manifest.yaml`을 생성하지 않고 **fail-closed로 즉시 중단**합니다. 검증되지 않은 분산 링크로 서빙을 강행하다가 야간 OOM으로 노드가 멈추는 사고를 코드 단계에서 차단합니다.

<details>
<summary>ConnectX-7 / RDMA 대역폭이 합격선에 못 미칠 때 — HW → SW 6계층 점검표</summary>

상위 물리·링크 계층이 깨져 있으면 소프트웨어 설정만으로는 대역폭이 복구되지 않습니다. 아래 ①→⑥ 순서로 점검한 뒤 `ib_write_bw`를 다시 측정합니다.

| 계층 | 점검 항목 | 확인 명령 |
|---|---|---|
| **① 케이블·물리 (HW)** | ConnectX-7 케이블·트랜시버 규격, 양단 체결 상태, 포트 링크 LED | 육안·LED 확인, 재체결, `ethtool -m <iface>` |
| **② NIC PCIe 장착 (HW)** | PCIe **Gen5 x16** 협상 여부(레인 다운 시 대역 반감), NIC 펌웨어 | `lspci -vv` (`LnkSta:`), `flint -d <dev> q` |
| **③ 링크 속도·MTU (Link)** | 기대 속도 `Active` 링크업, 양단 점보프레임(MTU) 일치 | `ibstat` / `ibstatus`, `ip link` |
| **④ RoCE 구성 (Network)** | **RoCE v2** 및 `gid_index`, 동일 서브넷 `ping`, 양단 **PFC/ECN(lossless)** | `show_gids`, `ping`, `mlnx_qos -i <iface>` |
| **⑤ 드라이버·GPUDirect (SW)** | OFED/DOCA·RDMA 모듈 로드, **GPUDirect RDMA**(GPU↔NIC 직결), IOMMU/ACS | `rdma link`, `lsmod \| grep mlx5`, `nvidia-smi topo -m` |
| **⑥ NCCL/RDMA env (SW)** | `NCCL_IB_HCA`·`NCCL_IB_GID_INDEX`·`NCCL_NET_GDR_LEVEL`, `/dev/infiniband` 마운트·`memlock unlimited` | compose·env 점검, `NCCL_DEBUG=INFO` 진단 |

</details>

---

## 2. 런타임 스킬 ① — `upstream-version-watch` (vLLM 컨테이너 빌드)

사용자가 목표 vLLM 버전을 고르면 `upstream-version-watch` 스킬이 4개의 결정론적 스크립트를 순차 실행해 `resolved.json`을 만들고 빌드 트랙을 판정합니다.

<img src="./assets/upstream-build-track.svg" alt="런타임 1 upstream-version-watch — 4단계 결정론 해소(resolve_torch_pin, resolve_ngc_tag, resolve_wheel, resolve_build_track)로 Prebuilt Wheel과 Source Build 트랙을 판정하고, arch-wall 3중 빌드 패치와 멀티노드 빌드킷 SSH 배달을 수행한다" width="100%">

| 순서 | 스크립트 | 판정 대상 | 권위 출처 |
|---|---|---|---|
| **①** | `resolve_torch_pin.sh` | 목표 vLLM이 요구하는 **torch 버전** | 업스트림 `pyproject.toml`의 `[build-system].requires` |
| **②** | `resolve_ngc_tag.sh` | 해당 torch를 탑재한 **NGC 베이스 이미지 태그** | NGC 컨테이너의 `PYTORCH_BUILD_VERSION` (`buildx imagetools`, 레이어 pull 없음) |
| **③** | `resolve_wheel.sh` | prebuilt **wheel 실재 여부 및 URL** | GitHub Release 자산 목록 실조회 |
| **④** | `resolve_build_track.sh` | **Wheel vs Source Build** + `TORCH_CUDA_ARCH_LIST` | ①의 torch 핀 + `manifest.yaml`의 GPU compute capability |

### 2-1. 빌드 갈래길 — Prebuilt Wheel vs Source Build

- **쉬운 길 (Prebuilt Wheel)**: vLLM이 선언한 torch 버전과 NGC 베이스의 torch 빌드 버전이 접두어 일치하고 공식 wheel이 존재하면 `Dockerfile`이 `NGC 베이스 → apt → wheel pip install → requirements → ray` 순으로 빌드합니다. C++ 컴파일이 없어 몇 분 안에 끝납니다.
- **어려운 길 (Source Build)**: NGC 베이스의 torch와 vLLM 요구 torch가 충돌(ABI 불일치)하면 `Dockerfile.source-build`를 렌더링해 직접 컴파일합니다.

```text
① FROM nvcr.io/nvidia/pytorch:<②가 해소한 태그>
② 소스빌드 키 가드 — (NGC 베이스 × vLLM 버전) 조합의 검증 패치셋 확인
③ ARG VLLM_REPO · VLLM_REF · TORCH_CUDA_ARCH=<내 GPU compute capability> · BUILD_JOBS
④ git clone --filter=blob:none ${VLLM_REPO} → ${VLLM_REF} 체크아웃
⑤ use_existing_torch.py — vLLM 소스의 torch 핀 제거(NGC torch 그대로 사용)
⑥ build_patches_src/ (pre 슬롯) — _C 재컴파일이 필요한 vLLM csrc/Python 소스 패치
⑦ ccache + TORCH_CUDA_ARCH_LIST=${TORCH_CUDA_ARCH} 컴파일
⑧ build_patches/ (post 슬롯) — 빌드 바깥 native 라이브러리·커널 설치
⑨ ray · PATH · 무결성 검증
```

### 2-2. `arch-wall` 돌파 3중 빌드 패치와 멀티노드 빌드킷 배달

`vllm._C`의 AOT(ahead-of-time) 컴파일이 끝나도, 최신 MoE·양자화 모델은 서빙 시점에 GPU 아키텍처 전용 커널을 JIT(just-in-time)으로 요구합니다. vLLM이 모델을 지원하더라도 **내 GPU 아키텍처용 커널이 없으면 서빙할 수 없는 현상**이 `arch-wall`입니다. 예를 들어 DGX Spark(sm_121a)에서 MXFP4 MoE와 FP8 GEMM을 실행할 때는 커널 가용성이 다음 표처럼 달라집니다.

| 모델 요구 연산 | 후보 커널 | sm_121a 가용 여부 |
|---|---|---|
| MXFP4 **MoE expert** | TRTLLM / FlashInfer CUTLASS | ✗ (SM100 / SM90 전용) |
| ↳ | **Triton** | ○ 유일한 정상 실행 경로 |
| ↳ | MARLIN (최후 폴백) | △ 동작하나 안정성 위험 |
| **FP8 GEMM** | DeepGEMM (stock) | ✗ 해당 아치 커널 부재 |
| ↳ | DeepGEMM (`nv_dev` 브랜치) | ○ 네이티브 지원 |

`upstream-version-watch`는 이를 해결하기 위해 **빌드 평면**에 세 층의 패치를 단계적으로 적용합니다.

1. **커널 라이브러리**: `requirements.txt`(`flashinfer-python`·`humming-kernels`·`nvidia-cutlass-dsl`), `build_patches/`(DeepGEMM `nv_dev` 등 소스 빌드 커널), `resolved.json`의 `build_lib_pins`.
2. **pre / post 빌드 패치**: `_C` 재컴파일이 필요한 vLLM 소스 수정은 반드시 **pre(`build_patches_src/`)** 에, 컴파일 결과에 의존하는 외부 커널·네이티브 라이브러리는 **post(`build_patches/`)** 에 배치합니다. 모델별 Python processor/config 보정은 이미지에 굳히지 않고 §3의 런타임 패치로 넘깁니다.
3. **포크 SHA 핀**: `deps 패치 → 소스-게이트 패치 → 자체 이식`으로 해소되지 않을 때만 외부 근거로 검증된 포크 SHA 핀을 최후 수단으로 사용합니다.

**멀티노드에서는 완성 이미지(실측 49.7 GB)를 전송하지 않습니다.** 대신 빌드 동질성을 보장하는 경량 **빌드킷**(`Dockerfile*`, `docker-compose.yaml`, `requirements.txt`, `build_patches*`, `.env.interconnect`, `.env.cluster`)만 SSH로 워커에 배달하고 워커가 자기 노드에서 직접 이미지를 빌드합니다. 루트의 `resolved.json`과 모델 트리플렛(`.env.<model>`)은 구조적으로 배달 대상에서 제외합니다.

---

## 3. 런타임 스킬 ② — `vllm-recipe-explorer` (모델 서빙 전략 수립)

컨테이너가 준비되었다고 최적 서빙 전략이 자동으로 정해지지는 않습니다. 같은 모델과 이미지라도 컨텍스트 길이, KV 캐시 할당, 동시 요청 수 설정에 따라 OOM이 나거나 메모리 절반을 놀릴 수 있습니다.

사용자가 실제로 알고 싶은 질문은 세 가지입니다. 제한된 메모리 예산 안에서 **(1) 최대 context window**, **(2) 동시 접속 수(concurrency)**, **(3) 토큰 생성 속도(tok/s)** 가 얼마인가. `vllm-recipe-explorer`는 이 중 (1)과 (2)를 **Generate & Filter + Loop Until Done** 패턴으로 수렴시킵니다.

<img src="./assets/recipe-explorer-loop.svg" alt="런타임 2 vllm-recipe-explorer — 1단계 Generate & Filter 메모리 예산 부등식 필터, 2단계 Loop Until Done 스모크 수렴 루프, 3단계 3+1+1 이식 산출물(모델 트리플렛 3종, 런타임 패치 1종, 빌드 패치 1종) 패키징" width="100%">

```text
  weights  +  overhead  +  KV   ≤   메모리 예산 × gpu-memory-utilization
     ↑           ↑          ↑
     │           │          └ per-token-KV × max(max-model-len, 대표 요청 길이 × max-num-seqs)
     │           └ 런타임·CUDA 그래프 등 모델·엔진 불변량(실측)
     └ 모델 가중치 크기 × weight 양자화

  ∴  kv-cache-memory-bytes (확정 산출값)  =  예산 × gmu − weights − overhead
```

| 항 | 결정 주체 및 출처 |
|---|---|
| `weights` / `per-token-KV` | 모델 체크포인트 weight 양자화 및 서빙 CLI의 KV 양자화 플래그(`kv-cache-dtype`) |
| `overhead` | 모델과 엔진이 점유하는 불변량(실측값) |
| `max-model-len` | 사용자 요구 context window |
| `max-num-seqs` | `min(사용자 concurrency 요구, 실측 KV-fit)` — 요구가 KV-fit을 넘으면 안전하게 낮추고 사유 기록 |
| `gpu-memory-utilization` | 셀 선언 `target_gpu.target_gmu`가 배포값(`target_gpu`가 없으면 `safety_margin` 승계 후 `gmu_source=hand` 표기) |
| `kv-cache-memory-bytes` | 수렴으로 확정된 **절대 바이트** — 외부 환경 이식 시 핵심 이식 값 |

### 3-1. 모델 하나를 띄우는 다섯 자리 — `3+1+1` 이식 산출물

수렴이 완료된 모델의 산출물은 성립 시점과 소유 주체에 따라 다섯 자리로 깔끔하게 분리됩니다.

| 자리 | 구성 파일 | 성립 시점 | 소유 스킬 | 비고 |
|---|---|---|---|---|
| **트리플렛 3** | `configs/<model>.yaml` · `configs/<model>.sh` · `envs/.env.<model>` | `serve` | `vllm-recipe-explorer` | 서브 미전파(노드별 자체 생산), `lockset.json`에 출처 기록 |
| **런타임 패치 +1** | `arm_patch.sh`(추적·결정론) + `<model>_patch.py`(비추적·휘발) | `serve` (arming) | `vllm-recipe-explorer` | 컨테이너 `site-packages`에 `.pth` 1줄로 몽키패치 arming |
| **빌드 패치 +1 (pre)** | `build_patches_src/` | 컴파일 전 | `upstream-version-watch` | `_C` 재컴파일 필요 패치 |
| **빌드 패치 +1 (post)** | `build_patches/` | 컴파일 후 | `upstream-version-watch` | 빌드 바깥 native lib·커널 |
| **(바깥) 포크 핀** | 변종 이미지 태그 · SHA 핀 | 빌드 | `upstream-version-watch` | 최후 수단(자체 이식 선행) |

---

## 4. 런타임 스킬 ③ — `adversarial-benchmark` (적대적 성능 검증)

앞서 남겨 둔 세 번째 질문 — **토큰 생성 속도가 하드웨어 성능을 제대로 끌어내고 있는가** — 에 답하는 스킬입니다. 단순히 속도를 재고 끝내지 않고 에이전트의 **자기 고양 편향(Self-enhancement Bias)** 을 차단하는 반대편 검사관(**Devil's Advocate**)을 세웁니다.

<img src="./assets/adversarial-benchmark-gate.svg" alt="런타임 3 adversarial-benchmark — 고정 5단계 선행 계측(서빙 확인, 루프라인 이론치, /health 200, 벤치 측정 M, 외부 레퍼런스 hit/empty/no)과 결정론 규칙 게이트의 3갈래 판정(PASS 인증서, REFUTE 재탐색 루프, NEEDS_RUBRIC 사용자 질의)" width="100%">

### 4-1. 고정 실행 순서와 3중 루브릭

`adversarial-benchmark`는 측정 전에 기준선을 먼저 세우고 외부 검색을 건너뛰는 **환각적 완료(Illusory Completion)** 를 구조적으로 막습니다.

```text
① 게이트 확인      실행 중인 serve가 없으면 기동하지 않고 즉시 중단·보고
② 루프라인 (a)     측정보다 먼저 결정론 이론 상한 산출 (R_fp · R_token · expected_achievable)
③ 가동 확인        HTTP /health 200만 인정 (로그 grep 거짓양성 금지)
④ 측정 M           Full / Lite 벤치 실행 → warmup 폐기 + 엔진 로그 교차검증
⑤ 외부 레퍼런스 E  Devil's Advocate가 커뮤니티 실측치 검색 → 결과를 hit | empty | no로 명시 기록
⑥ 판정             결정론 규칙 게이트 → PASS | REFUTE | NEEDS_RUBRIC
⑦ 종결 발행        사람용 리포트(항상 발행) + 재현성 인증서(PASS일 때만 발행)
```

| 루브릭 | 기준 내용 | 성격 |
|---|---|---|
| **(a) 루프라인** | GPU 메모리 대역폭·연산량으로 산출한 이론 상한(speculative decoding 반영) | 결정론 |
| **(b) 외부 레퍼런스 `E`** | 동일 모델·유사 하드웨어의 커뮤니티 실측치 (`hit \| empty \| no`) | 적대적 외부 검색 |
| **(c) 사용자 목표 `c`** | 사용자가 명시한 목표 처리량(예: *"30 tok/s 이상"*) | 사용자 명시 권한 |

### 4-2. 비대칭 판정 게이트의 세 가지 원칙

1. **판정은 LLM 다수결을 배제하고 결정론 규칙으로 내립니다**: 권한은 어느 기준 상수를 쓸지만 고르며 목표를 낮추는 트리거는 사용자만 당길 수 있습니다.
2. **"모른다"(`NEEDS_RUBRIC`)와 "느리다"(`REFUTE`)를 섞지 않습니다**: 기준선을 찾지 못하면 사용자에게 묻고 기준선에 못 미치면 `vllm-recipe-explorer`로 되돌려 재탐색합니다. 무한 기각·무한 루프를 막기 위해 재탐색에는 상한(cap)을 두고 소진 시 시행착오 리포트를 정직하게 발행합니다.
3. **인증서는 `PASS`에서만 나오고 리포트는 항상 나옵니다**: 구조적으로 `FAIL` 인증서가 만들어질 수 없으며 실패 이력도 남김없이 기록됩니다.

---

## 5. Long E2E 업무 수행 절차 — `campaigns` (`progress-monitor` 스킬의 전신)

빌드 → 서빙 → 적대적 검증 → 발행까지 한 사이클은 모델 하나에도 수 시간이 걸립니다. 여러 vLLM 버전과 모델을 조합하면 작업 수명은 반드시 **단일 에이전트 세션보다 길어집니다.** 이때 대화 기억에만 의존하면 ① **정보 유실(Context Loss)**, ② **거짓 완료(False Positive)**, ③ **순차 실행 병목(Bottleneck)** 이 발생합니다.

<img src="./assets/campaign-long-e2e.svg" alt="Long E2E 업무 수행 절차 campaigns(progress-monitor 전신) — campaign.yaml의 노드별 병렬 배정(main/sub 동시 수행), phase별 proof{ok,source} 파일 기록, relay.sh 세션 리볼버 자동 재발급과 progress-monitor 스킬로의 진화 계보" width="100%">

### 5-1. 설계 철학 — "검증하지 말고 파싱하라 (Parse, don't validate)"

`campaigns` 체계는 Rust 진영의 [**"Parse, don't validate"**](https://eli.thegreenplace.net/2026/rusty-thoughts-on-parse-dont-validate/)([한국어 요약](https://news.hada.io/topic?id=34362)) 패턴을 파일 시스템에 적용한 설계입니다. Rust가 검증된 조건을 *타입*에 담듯, easy-vllm은 한 단계가 확인한 결과를 **`proof{ok, source}`를 가진 상태 파일**에 담습니다. 다음 세션이나 다른 이너 하네스는 대화 로그를 뒤지지 않고 그 파일만 읽어 이어받습니다.

```text
campaigns/
├── ACTIVE                          # 활성 캠페인 이름 (부재 시 _bootstrap, 루트 산출물 금지)
├── _template/                      # Git 추적되는 유일한 영역 (빈칸 뼈대)
└── <camp-id>/                      # 비추적 · 캠페인 1회 휘발 인스턴스
    ├── campaign.yaml               # 설계도: matrix(버전×모델) · assignments(노드별 셀) · 예산 · hint 사전승인
    ├── cells/<cell>/               # 노드별 build → serve → bench → publish 단위
    │   ├── config.yaml · lockset.json   # 값마다 출처가 적힌 셀 입력
    │   └── cell.status.json             # pending만 남은 일
    ├── phases/<node>/<phase>.status.json  # 진행 상태 + proof{ok, source}
    ├── relay/                      # 노드 간 위임 원장 (append-only)
    ├── journey.jsonl               # 이탈·반증·축 이동 사유와 다음 의도
    └── evidence_pointers.json      # docs/ 증거 주소록 (purge 게이트 검증 대상)
```

- **쓰는 문 하나, 읽는 눈 하나**: 모든 phase 실행 스크립트가 `campaign_init.sh`로 상태를 기록하고 새 세션은 `campaign_init.sh --resume-brief` 한 화면(선언 · 진행표 · 다음 `pending` 셀 · 이미 반증된 축)만 보고 즉시 재개합니다.
- **실패도 파일로 남깁니다**: 실패 시에도 `status.json`을 기록해 "아직 돌지 않음"과 "돌다 중단됨"을 명확히 가릅니다.
- **Purge 게이트**: 캠페인 인스턴스는 휘발성이므로 모든 `evidence_pointers.json` 항목이 `docs/`에 실재하고 요약 `testlog`가 발행되었을 때만 이전 인스턴스를 비울 수 있습니다.

### 5-2. 세션 리볼버와 싱글노드 병렬 수행

워커 한 번의 호출에는 턴·토큰·시간 예산이 있지만 예산 소진은 실패로 처리하지 않고 **체크포인트를 회수해 다음 워커로 이어받는 정상 사건**으로 다룹니다.

```text
감독 한 걸음 (relay.sh --supervise-step <camp>) — 상주 데몬 없이 판정 기록 후 종료
  completed                 → 다음 pending 셀 착수
  중단 ∧ 전진 관측           → 동적 예산 재편성 후 체크포인트에서 자동 재발급
  중단 ∧ 정체 · 통신/붕괴     → 사람에게 HITL 인계
```

메인노드 역시 더 상위 오케스트레이터의 워커가 될 수 있으므로 이 캠페인 체인은 메인과 서브 양쪽에 대칭 설치됩니다. 또한 배정 권위를 평면 목록에서 **노드별 리스트(`assignments`)** 로 전환하면서 `single-node` 브랜치에서는 메인과 서브가 각자 독립 셀을 **동시에** 수행합니다. 실측 결과 순차 7시간 27분이 걸리던 작업이 동시 수행 **2시간 30분**으로 단축되었습니다. 각 셀 종료 후 동작도 `AUTO`(정리 후 다음 셀) · `HITL`(사람 대기) · `STAY`(서빙 유지)로 세밀하게 지정합니다.

### 5-3. 범용 `progress-monitor` 스킬로의 진화 계보

이 저장소의 `campaigns` 절차는 이후 여러 프로젝트의 장시간 E2E 작업을 관장하는 범용 **`progress-monitor` 스킬의 직접적인 전신**입니다. `easy-vllm-simulator`에서 실전 검증된 핵심 설계 — **① 작업을 셀(cell)과 단계(phase)로 분할**, **② 대화 선언 대신 영수증(`proof`) 파일로 완료 증명**, **③ 중복 검증을 피하는 게이트 묶음**, **④ 정체 감지 및 재개 사다리(세션 리볼버)**, **⑤ 막힌 셀만 분리해 사람에게 넘기는 HITL** — 가 도메인 독립적인 2계층 캠페인 엔진(`progress-monitor`)으로 일반화되어 계승되었습니다.

---

## 6. 재귀적 개선 스킬 — `wiki-desk`와 참여형 헌법 루프

§1~§5가 일을 수행하고 이어 가는 체계라면 §6은 **경험을 지식으로 응축해 다음 사이클을 더 똑똑하게 만드는 재귀적 개선 체계**입니다.

<img src="./assets/wiki-desk-recursive-loop.svg" alt="재귀적 개선 스킬 wiki-desk와 참여형 헌법 루프 — 상단은 docs/ 6단계 권위 랭킹, Rust 3.1.0 OKF 0.2 단일 포인터 서고(__llm-wiki/), 메인 로컬 및 서브 SSH 강제명령 게이트웨이 접근점을 보이고, 하단은 에이전트(연역·귀납)와 사람(귀추 Abduction)이 헌법을 진화시키는 순환 구조를 보여 준다" width="100%">

### 6-1. `docs/` 여덟 서랍과 증거 사슬

이 프로젝트는 **"로그가 곧 에이전트"** 라는 원칙을 따릅니다. 문서로 발행되지 않은 작업은 다음 세션에서 존재하지 않는 것과 같습니다. 모든 기록은 역할별 8개 서랍과 고정 명명 규약(`docs/<종류>/<종류>_<YYMMDDHH>_<주제>.md`)을 따릅니다.

| 서랍 | 역할 | Git 추적 |
|---|---|---|
| `plan/` | 실행 전 의도 — 목표 · 범위 · 단계 · 합격 기준 | 스켈레톤만 (`example.md`) |
| `devlog/` | 작업 중·후 서사 — 결정 · 시도와 폐기 · 재개 지침 | 스켈레톤만 |
| `testlog/` | 판정 기록 — 명령 · 관측 · 환경 스냅샷 · `PASS`/`FAIL` | 스켈레톤만 |
| `simlog/` | 원시 trial vault — 서빙 트라이얼별 로그·후보(기계 생성) | 스켈레톤만 |
| `benchmark/` | Full 계측 — 사람용 리포트(항상) + 인증서(`PASS` 전용) | 스켈레톤만 |
| `report/` | 외부 배포용 자기완결 공지(HTML/MD) | **추적(유일한 예외)** |
| `request/` | 사람 수행 지시서 (`sudo` · 재부팅 · 물리 점검) | 스켈레톤만 |
| `logs/` | 기계판독 시계열 데이터 — 노드 블랙박스 원시 로그 | 비추적 |

```text
증거 사슬:  plan (의도) → simlog (원시) → benchmark (계측) → testlog (판정) → devlog (서사)
```

### 6-2. `wiki-desk` — 원문을 복사하지 않는 단일 포인터 사서 (Rust 3.1.0)

문서가 쌓이면 다음 세션이 필요한 근거를 찾기 어려워집니다. `wiki-desk`는 **Rust 기반 네이티브 CLI**(`skills/wiki-desk/rust/launch.sh`)로 동작하며 메인 노드에 단 하나의 비추적 서고(`__llm-wiki/`)를 OKF 0.2 **포인터 카드** 형식으로 유지합니다.

- **원문 미복사 · 정확한 근거 구간 반환**: 카드에는 원문 경로와 frontmatter 메타·권위 등급만 기록하고 요약을 지어내지 않습니다. 질의 결과는 `docs/testlog/testlog_…:41-58` 같은 실제 줄 범위로 돌려주며 에이전트는 그 구간을 직접 읽고 답합니다.
- **서고는 하나, 접근점은 N개**: 서브 노드는 서고를 복제하지 않습니다. `manifest.yaml`의 `library` 접근자가 메인의 SSH 강제명령 게이트웨이를 가리켜, 셸을 열지 않고 `wiki-desk` 명령만 안전하게 실행합니다. 동시 입고는 배타/공유 `flock`, 쓰기 전 저널, 30일 멱등 원장으로 보호합니다.
- **권위 랭킹 (실행 진실 > 계획 의도)**: 같은 주제를 다룬 문서가 여럿이면 실제 기동 기록이 계획 의도를 이깁니다.

```text
devlog 100  >  testlog 85  >  서브 문서 70  >  plan 55  >  simlog 40  >  seed 25
```

### 6-3. 헌법 3계층(L1~L3)과 사람의 귀추(Abduction) 루프

이 저장소의 헌법은 `AGENTS.md` · `rules/` · `policies/`(**정책 18종 · 조항 78개**)로 이루어지며 **오직 사람이 직접 작성하고 개정**합니다.

| 층 | 경로 | 성격 | 로드 시점 |
|---|---|---|---|
| **L1 · 항상 참인 경계** | `AGENTS.md` (`CLAUDE.md` 진입) | 목표 · 불변식 · 안전 경계 · 트리거 | 매 세션 자동 |
| **L1′ · 토폴로지 특화층** | `rules/strategy.topology.md` | 브랜치별 서브 정체 · 배달 평면 · 스모크 범위(비전파) | 매 세션 자동 |
| **L2 · 절차 계약** | `rules/workflow.md` · `rules/docs.md` | 상태·owner 표 · S1~S4 전이 · 문서 8종 규약 | 필요 시 참조 |
| **L3 · 집행 장치** | `policies/` (`registry.yaml`, `claim_bindings.json`, `predicates/`, `runtime/`, `branch_layer_ledger.json`, `root_registry.json`, `arch_variant_ledger.json`) | 정책 18종 · 조항 78개 · 판정 술어 77개 · 런타임 게이트 | 실행 중 자동 소비 |

`wiki-desk`는 **헌법(`AGENTS.md` 등)을 의도적으로 색인하지 않습니다.** 헌법을 색인하면 순환 참조와 확증 편향이 생기기 때문입니다. 그 대신 에이전트가 남긴 중립적 로그를 사서가 압축하고 마지막 단계인 **규칙의 발명**만 사람이 맡습니다.

| 추론 | 형태 | 이 프로젝트의 담당 |
|---|---|---|
| **연역** (Deduction) | Rule + Case → Result | **에이전트 · 결정론 스크립트** — 버전 해소, 실패 분류기, 정책 게이트 |
| **귀납** (Induction) | Case + Result → Rule | **에이전트 · `wiki-desk` · 블랙박스 롤업** — 로그의 색인과 압축 |
| **귀추** (Abduction) | Rule + Result → **새 Rule 발명** | **★ 사람** — 예상 못한 실패를 설명하는 새로운 공리·헌법 조항 제정 |

> *"이해해야 하는 더 깊은 이유가 있습니다. 검증하기 위해서가 아니라 **참여하기 위해서**입니다."*
> — Jeffrey Litt, *"코드를 이해하는 것"이 새로운 병목입니다* (AI Engineer)

이 프로젝트는 모델 간 서빙 전략의 carry-forward를 금지하고 매 조합마다 참조-그라운디드로 재탐색합니다. 그렇기 때문에 사람이 **루프의 공동 설계자**로 직접 참여해 직관을 헌법과 스킬에 새겨 넣을 때, 에이전트는 미지의 모델과 장애 상황에도 대응하는 체계로 진화합니다.

---

## 7. 토큰노믹스와 `hint-publisher` 스킬

easy-vllm은 완성품을 배포하지 않기 때문에, 새로운 모델의 빌드와 서빙 전략을 탐색하는 과정에서 상당한 **LLM 토큰**이 소비됩니다. 특히 대부분의 토큰은 *"이 커널·플래그 조합이 막혔는지 확인하는 시행착오"* 에 쓰입니다.

<img src="./assets/hint-tokenomics-flow.svg" alt="토큰노믹스와 hint-publisher 스킬 — 1단계 hint.sh make, 5종 차단 가드 check, 사용자 승인 push로 성공 및 --failed 안티패턴 태그 발행, 2단계 HINTS.md와 hints/index.json 자동 카탈로그, 3단계 hint.sh match와 git archive로 seed/hints/에 전개해 다음 탐색을 warm-start하고 토큰을 절감하는 순환" width="100%">

이 비용을 줄이기 위해 AI Tokenomics Foundation의 철학([tokeneconomics.com](https://www.tokeneconomics.com/))에 따라 **검증된 성공 이력**과 **가치 있는 실패(안티패턴) 이력**을 함께 공유하는 `hint-publisher` 스킬과 [`HINTS.md`](HINTS.md) 카탈로그를 운영합니다.

### 토큰이 새는 4곳과 `hint`의 절감 효과

| 토큰 소비 지점 | `hint` 없이 탐색할 때 | `hint`를 받아 warm-start할 때 |
|---|---|---|
| **근거 탐색** | 릴리스 노트 · 이슈 · 포크를 처음부터 검색 | `README.md`와 `JOURNEY.md`로 막힌 지점과 선택 근거부터 확인 |
| **막다른 길 확인** | 이미 실패한 커널 · 플래그를 다시 시도 | `JOURNEY.md`의 버린 방법을 **시도 전에** 건너뜀 |
| **재현 준비** | 빌드 입력 · 패치를 백지에서 재추론 | `serve/`에 담긴 실사용 레시피를 출발점으로 활용 |
| **기대치 설정** | 정상 처리량을 모른 채 반복 계측 | 태그에 기록된 실측 판정을 기준선으로 참조 |

### 7-1. 발행 파이프라인 — `hint.sh make → check → push`

태그 하나는 캠페인 셀 하나(§5)의 E2E 실행 기록을 담은 불변 아카이브입니다. 태그 커밋은 원격 `hint` 브랜치 안내 커밋만 부모로 두므로 본 저장소의 소스 트리 이력과 깔끔하게 격리됩니다.

```text
hint/<vllm버전>/<모델>/<arch>/q<양자화>-len<컨텍스트>-kv<KV dtype>[-<꼬리>]
예) hint/0.32.0-g5df63a7203cd/qwen3.8-flash-next-nvfp4/gb10-1g2n-cluster-native/qnvfp4-len1048576-kvfp8

태그 아카이브(zip) 구성
├── README.md    결과 요약, 서빙 방법, 수신 장비에서 고칠 항목 (실패 태그는 실패 사유 1줄 포함)
├── JOURNEY.md   막힌 지점, 버린 방법, 파라미터 선택 근거
└── serve/       실제 서빙에 사용한 파일 (빌드 레시피 · compose · 설정)
```

1. **초안 생성**: `bash skills/hint-publisher/scripts/hint.sh make --config <이름> [--topology single|multi] [--plane docker|venv] [--failed]`
2. **5종 차단 가드 점검**: `bash skills/hint-publisher/scripts/hint.sh check <초안폴더>` — `leak`(개인값·PII·키, `.claude/pii_terms.txt` 미존재 시 fail-closed) · `duplicate-name` · `missing-file` · `broken-settings` · `base-image` 5가지를 검사합니다.
3. **사용자 승인 발행 & 카탈로그 자동 갱신**: 사용자가 이름·파일 목록을 확인하고 승인한 뒤에만 `hint.sh push <초안폴더> --approved "<승인문구>"`로 annotated 태그를 올리고 메인 노드에서 `HINTS.md`와 `hints/index.json`을 원격 태그 기준으로 자동 재파생(`catalog derive`)합니다.

### 7-2. 소비 방법 — `hint.sh match`로 warm-start하기

```bash
# 1) 내 환경과 유사한 hint 검색 (git 없이 hints/index.json만으로 조회 가능)
bash skills/hint-publisher/scripts/hint.sh match \
  --vllm 0.32.0-g5df63a7203cd --model qwen3.8-flash-next-nvfp4

# 2) 선택한 태그 아카이브를 seed/hints/ 아래로 전개
TAG=hint/0.32.0-g5df63a7203cd/qwen3.8-flash-next-nvfp4/gb10-1g2n-cluster-native/qnvfp4-len1048576-kvfp8
git fetch origin "refs/tags/$TAG:refs/tags/$TAG"
mkdir -p seed/hints/qwen3.8-flash-next-nvfp4
git archive --format=tar "$TAG" | tar -x -C seed/hints/qwen3.8-flash-next-nvfp4
```

전개 후 코드에이전트에게 다음과 같이 지시합니다.

> *"`seed/hints/qwen3.8-flash-next-nvfp4/README.md`부터 읽고 `vllm-recipe-explorer` 인터뷰의 warm-start 근거로 반영해, 평소처럼 plan → 레시피 수렴 → 스모크 게이트 순서로 내 환경 전략을 **다시** 세워 줘."*

> **주의 — `hint`는 복사할 정답이 아니라 탐색을 돕는 지도입니다.** 하드웨어가 다르면 특히 **`kv-cache-memory-bytes` 절대값 · `gpu-memory-utilization` · `TORCH_CUDA_ARCH_LIST`** 를 그대로 복사하지 말고 반드시 `vllm-recipe-explorer`로 재도출해야 합니다.

### 7-3. 실패(안티패턴)까지 발행하는 이유

`hint-publisher`는 성공(`PASS`)뿐 아니라 성능 바닥 미달(`REFUTE`), 기준선 없는 관측(`OBSERVATION-ONLY`), 서빙 실패(`--failed`) 이력도 함께 발행합니다.

> *"We now have patterns for agents, but there's also **anti-patterns**. And I think anti-patterns are a key to understanding what you should not do — because understanding what you should not do is the key to leading you to what you should do."*
> — Frank Coyle, *Anthropic's CCA Exam as a Field-Guide for Agentic Engineering*

LLM 서빙에서는 *"그 길은 막혔다"* 는 기록이 *"이 길로 가면 된다"* 만큼이나 많은 토큰을 절약해 줍니다. 현재 발행된 전체 태그 목록과 판정 분포는 원격 태그에서 자동 생성되는 [`HINTS.md`](HINTS.md)에서 확인할 수 있습니다.

---

## 닫는 글 및 실증 환경

easy-vllm은 로컬 LLM 호스팅이라는 반복 난제를 **① 교체 가능한 이너 하네스(`Claude Code` · `Codex CLI` · `Antigravity CLI`) 위의 단일 아우터 하네스**, **② 설치 1종 + 런타임 3종 + 재귀 사서 1종 + 토큰노믹스 1종으로 역할이 분리된 6종 스킬**, **③ `progress-monitor`의 전신인 Long E2E `campaigns` 아티팩트 체인**, 그리고 **④ 사람이 귀추로 헌법을 개정하는 참여형 루프**로 해결합니다.

주 실험 환경인 **DGX Spark 메인↔서브 멀티노드(RoCE v2 / NCCL 분산)** 뿐 아니라 **Windows WSL2 Ubuntu (RTX 5090)**, **Ubuntu Linux (RTX 4090)**, **Ubuntu 22.04 (RTX PRO 6000)** 등 다양한 단일·분산 하드웨어에서 빌드·감사·서빙 기동을 실증했습니다.

---

## 부록 A — 검증된 모델 무에이전트 운용 매뉴얼

코드에이전트가 §1~§4의 사이클을 마치고 검증된 레시피를 완성한 뒤에는, 일상적인 기동·호출·종료에 에이전트와 토큰을 쓸 필요가 없습니다. `docker`와 `curl`, 그리고 멀티노드 결정론 스크립트만으로 운용할 수 있습니다.

> **역할 구분**: 레시피 탐색과 검증(창의적·비결정론)은 코드에이전트가 맡고 검증 완료된 레시피의 반복 운용(결정론)은 사람이 직접 수행합니다. 새 모델·새 vLLM 버전·하드웨어 변경 시에는 반드시 §2~§4 에이전트 경로로 돌아가 노브를 재도출하세요.

### A-0. 전제 및 브랜치 확인

아래 자산이 준비된 모델에만 적용합니다: `terraforming.complete: true`, 노드 로컬 빌드 이미지, 모델 트리플렛 3종(`configs/<config>.yaml` · `configs/<config>.sh` · `output/<topology>/envs/.env.<config>`).

```bash
git branch --show-current        # single-node 또는 multi-node
ls output/*/envs/.env.*          # 검증된 config 목록
docker images | grep easy-vllm   # 로컬 빌드 이미지
grep -E '^(SERVING_PORT|SERVING_MODEL_NAME|IMAGE_TAG)=' output/<topology>/envs/.env.<config>
```

| 브랜치 | 산출물 통로 | compose 파일 | 기동 방식 |
|---|---|---|---|
| `single-node` | `output/single/` | `output/single/docker-compose.yaml` | `docker compose` 직접 기동 |
| `multi-node` | `output/multi/` | `output/multi/docker-compose.yaml` | 결정론 스크립트(`multinode_serve_smoke.sh`) 경유 |

> 서빙 컨테이너가 실행 중인 동안에는 브랜치를 전환하지 마세요. `output/` 경로의 compose 정의가 바뀌어 실행 중인 정의 파일이 사라집니다.

### A-1. 단일노드 (`single-node` 브랜치)

`output/single/docker-compose.yaml`은 `--profile serve`와 `.env`(예: `NAS_MODEL_PATH`) 및 모델별 `envs/.env.<config>`의 조합으로 변수를 해소합니다. `--env-file`을 빠뜨리면 기본값으로 떨어져 엉뚱한 이미지·포트로 기동되므로 반드시 함께 지정하세요.

```bash
# 띄우기 (manifest의 docker 허용 여부 확인 후 기동)
build_method="$(bash skills/terraforming_node/scripts/scan_node.sh \
  --resolve-build-method --topology single --build-method docker)" \
  && [ "$build_method" = docker ] \
  && docker compose -f output/single/docker-compose.yaml \
    --env-file output/single/.env \
    --env-file output/single/envs/.env.<config> \
    --profile serve up -d

# 준비 확인
docker logs -f ${CONTAINER_NAME:-vllm-serve-container}
curl -s localhost:<PORT>/health      # HTTP 200이면 준비 완료

# 내리기
docker compose -f output/single/docker-compose.yaml \
  --env-file output/single/.env \
  --env-file output/single/envs/.env.<config> \
  --profile serve down
```

**단일노드 직접 기동 안전 경고**: `docker compose` 직접 기동에서는 systemd 호스트 워치독과 컨테이너 `oom_score_adj=800`은 작동하지만 에이전트 경로(`run_trial.sh`)의 **로드 전 RAM 게이트**와 **예산 선언**은 실행되지 않습니다. 검증된 레시피를 그대로 띄우는 것은 안전하나, `gpu-memory-utilization`이나 `max-model-len`을 손으로 키우면 통합메모리 노드에서 호스트 하드다운이 발생할 수 있습니다.

### A-2. 멀티노드 (`multi-node` 브랜치)

멀티노드는 마스터(Ray head + `vllm serve`)와 슬레이브(Ray worker)의 NAS 점검·예산 선언·워치독·양노드 기동·health 폴링을 일괄 처리하는 결정론 스크립트를 사용합니다.

```bash
# 띄우기 (스모크 후 상주 유지)
READY_MAX=600 bash skills/upstream-version-watch/scripts/multinode_serve_smoke.sh <config> --keep-up

# 내리기 (유일한 정식 teardown — docker compose down 직접 호출 금지)
bash skills/upstream-version-watch/scripts/multinode_serve_smoke.sh <config> --down
```

> **주의**: `docker compose down`을 직접 호출하면 마스터/슬레이브 컨테이너만 내리고 **워치독 정지 · `drop-caches` · 예산 회수** 3단계를 빠뜨립니다. 이 경우 다음 기동에서 stale 예산 선언이 남아 `declare_not_honored`(종료 코드 `4`)로 진입이 차단됩니다. 항상 `--down`으로 정리하세요.

| 자주 쓰는 플래그 | 용도 | 종료 코드 | 의미 |
|---|---|---|---|
| `--build` | 양노드 병렬 이미지 재빌드 후 스모크 | `0` | 스모크 통과 (`READY ~Ns` + `SMOKE PASS`) |
| `--build-only` | 빌드만 수행(로드 전 RAM 게이트 미경유) | `2` | 미준비 또는 스모크 실패 |
| `--keep-up` | 스모크 통과 후 컨테이너 상주 유지 | `3` | NAS·설정 실패(RAM 게이트 거부 포함) |
| `--down` | 정식 5단계 teardown 및 예산 회수 | `4` | 예산 선언 실패(로드 0초 차단 → `--down` 후 재시도) |
| `--no-budget` | 진단용 무보호 진입(생략 이력 로그 기록) | — | — |

### A-3. OpenAI 호환 API 호출 및 트러블슈팅

```bash
curl -s localhost:<PORT>/v1/models
curl -s localhost:<PORT>/v1/chat/completions -H 'Content-Type: application/json' -d '{
  "model": "<MODEL>",
  "messages": [{"role":"user","content":"안녕, 자기소개 해줘"}],
  "max_tokens": 256
}'
```

```python
from openai import OpenAI
client = OpenAI(base_url="http://localhost:<PORT>/v1", api_key="not-needed")
r = client.chat.completions.create(
    model="<MODEL>",
    messages=[{"role": "user", "content": "안녕"}],
)
print(r.choices[0].message.content)
```

> 로컬 서빙 엔드포인트는 인증을 검사하지 않으므로 신뢰할 수 있는 내부 네트워크에서만 개방하세요.

| 증상 | 점검 사항 |
|---|---|
| `/health`가 오래 응답하지 않음 | `docker logs`로 모델 로딩 진행 여부 확인(대형 모델은 수 분~십수 분 소요, 중복 기동 금지) |
| 컨테이너가 기동 직후 종료됨 | `--env-file` 누락 여부(A-1) 및 로컬 `IMAGE_TAG` 일치 여부 확인 |
| 멀티노드에서 종료 코드 `4` 차단 | 이전 상주분을 `--down`으로 회수한 뒤 재기동 |
| 모델 파일을 찾지 못함 | `.env`의 `NAS_MODEL_PATH`와 실제 호스트 마운트 경로 대조 |
| 호스트 비정상 종료 | 수동 노브 변경 여부 점검 → §3 에이전트 경로로 재수렴 |
