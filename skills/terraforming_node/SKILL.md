---
name: terraforming_node
description: >-
  토폴로지-중립 온보딩 오케스트레이터. fresh-clone·미테라포밍 환경에서 토폴로지(single/multi)를 인터뷰로 확정하고
  노드를 스캔해 manifest.yaml과 테라포밍-완수 Flag를 발급한다(multi는 서브 스캔·성능 검증·서브 에이전트 환경·카나리 포함).
  "이제 뭐해야해", "환경 셋업", "온보딩", "테라포밍", "노드 스캔", "단일/멀티 결정", "manifest 생성", "서브노드 셋업",
  "인터커넥트 점검", "서브 에이전트 환경 구축" 지시에 발동. 무단 스캔·미선언/성능 미검증 진행 fail-closed.
when_to_use: >-
  온보딩 외 절차 정본 영역: (1) 노드 블랙박스(호스트 안전체계 Y/N, ETA·열·전력 워치독, docs/logs, L3 지시서),
  (2) 오케스트레이션(메인↔서브 평면, A2A 릴레이·--supervise-step·러너 사다리, 서고 ssh 게이트웨이),
  (3) 캠페인 체인(배치·phase·campaign_init writer·배정·purge) 및 하네스 전환·권한 개정.
---

# terraforming_node

환경 셋업의 토폴로지-중립 진입점이자 **설치 · 블랙박스 · 오케스트레이션(+캠페인 체인)** 절차 정본이다. 상세 본문은 `references/` 네 폴더에 둔다. 먼저 토폴로지를 인터뷰로 확정(§0.5)한다:

- **single** → 단일노드 온보딩(§1S; 서브 등록 시 A2A 제어만 활성, 배달·버전동기 dormant, §2.7.0).
- **multi** → 진입 루틴(§1) + 서브 에이전트 환경 구축(§2: 렌더→전달→카나리).

`upstream-version-watch`(빌드)·`vllm-recipe-explorer`(서빙)와 순서대로 협력하며, 결정론 스크립트와 인터뷰·HITL 판단을 섞지 않는다.

## Contract

- **Goal**. 토폴로지 인터뷰 → 노드 스캔 → `output/<topology>/manifest.yaml` + Flag 발급(multi는 서브 작업환경 포함).
- **When to invoke**. fresh-clone · HW/네트워크/manifest 변경 · `scripts/staleness_gate.sh` preflight 필요 반환 시. 하네스·권한·신뢰·실행환경 변경만 있으면 HW 재스캔 없이 §2.5.2로 진입(조건부 preflight, 유효 승인·로그인 재요구 ✗).
- **Inputs / Outputs**. 인터뷰 답·실측 스캔·git 브랜치 → `output/<topology>/manifest.yaml`, Flag attestation, (multi) `output/<topology>/sub_provision/` + 카나리 리포트.
- **State / Handoff**. `execution-approved` 전제를 생성한다(runtime-ready 등은 `policies/runtime/completion_gate.sh`). Flag → `upstream-version-watch` → `vllm-recipe-explorer`. 서브 전달은 `upstream-version-watch/scripts/sync_to_sub.sh` 단일 경로.
- **Deterministic commands**. §4 공개 표면 표가 전수이며 플래그 정본은 각 `--help`다.
- **Single Native runtime**. [node-local Native runtime](references/install/native_runtime.md)로 설치·기동한다.
- **Worker / Owns**. 워커 예산·가드 정본은 `AGENTS.md`(서브 `sub_node/comms.md`). 소유: `manifest.yaml`(§2.7.10), `terraforming-flag`, `agent-card`(unsigned), `sub-agent-env`, `node-identity`(§2.7.6), `topology-axis-contract`(§2.7.0), `sub-control-plane`(§2.7), `grounding-exchange`(§2.7.8), `campaign_init.sh`, `docs/logs/<node_id>/`.

## Mandatory procedural spine

1. **staleness 판정**. `bash skills/terraforming_node/scripts/staleness_gate.sh --topology <single|multi> --repo . [--observed <scan.json>]`. exit 0(`FRESH`)이면 HW 재진입 불요(하네스·권한 축만 있으면 §2.5.2). exit 4가 착수 근거.
2. **토폴로지 인터뷰**(§0.5.2) 선행. 미선언 emit fail-closed(§0.5.3), 브랜치 불일치 HITL 전환(§0.5.4).
3. **모델 획득 모드 인터뷰**(§0.5.7) → **0차 init-plan + 자기-HITL 승인**(§0.5.8).
4. **스캔**(single=§1S · multi=§1.1 5-전제조건 → §1.2 승인 → §1.3 스캔 → §1.4 성능 게이트).
5. **게이트 + 3자-일치**(§1.5) → 통과 시 **manifest + Flag 기입**(§1.6 / §1S, HITL).
6. **하네스 실행환경(main·등록 sub)**. 권한 → 렌더 → 전달 → 노드별 Rust 설치·offline 빌드/기동 → discovery·권한 카나리(§2.3–§2.5.2). **순서**: `rust_bootstrap.sh install|check`(ELF·Flag 불요) → `build_rust.sh`·`build_rust_packages.sh`가 1–5 런처·`render_sub_env.sh`·카나리·`relay.sh`보다 선행(미빌드 시 상태 2; `references/install/rust_runtime.md` §명령 순서와 ELF 의존). 기동·카나리 미통과 시 done ✗.
7. **호스트 안전체계 최종 Y/N**(§2.6), Flag 발급 이후 독립 선택조항.

## Failure → reference routing

| 실패 신호 | 라우팅 대상 |
|---|---|
| 재진입 여부 불명(HW·manifest 변화) | `skills/terraforming_node/scripts/staleness_gate.sh` |
| 스캔/게이트/3자-일치 blocked · emit fail-closed | `skills/terraforming_node/scripts/scan_node.sh` · `references/install/onboarding.md` |
| 서브 환경 렌더 실패 | `skills/terraforming_node/scripts/render_sub_env.sh` · `references/install/sub_agent_env.md` |
| 위임/카나리 provider 실행문법 | `skills/terraforming_node/references/orchestration/agent-control-adapter.md` |
| 하네스 전환·Codex 권한·설정 로딩 실패 | `references/install/harness_environment.md` |
| Rust 미설치·pin 변경·빌드/기동 준비 | `references/install/rust_runtime.md` |
| Flag 미발급(info-only) | `skills/terraforming_node/scripts/manifest_contract.sh` |
| 서브 허용 행위·평면 A/B·git 교착 / 전파 혼선 | §2.7 · §2.7.4 → `references/orchestration/control_planes.md` |
| `docs/logs/<node_id>` 경로 갈림 · hostname 누출 | §2.7.6 → `references/orchestration/topology_identity.md` |
| 싱글에 멀티 개념 혼입 · `role: sub` 의미 | §2.7.0 → `references/orchestration/topology_identity.md` + `scripts/node_role_contract.sh` |
| 서브 근거·인용 누락 · 서고 접근 불가 | §2.7.8 → `references/orchestration/grounding_exchange.md` + `scripts/library_access.sh` |
| 위임 소진·중단 · 재개 · 러너 실패 | §2.7.7a · §2.7.11 → `references/orchestration/a2a_relay.md` |
| 워치독 트립 · 블랙박스 미설치/검증 실패 | §2.6 → `references/blackbox/host_safety.md` · `references/blackbox/logs_plane.md` |
| 캠페인 상태·purge·보류/재개 | `references/campaign/` (`layout.md`·`phases.md`·`writers.md`·`assignment_supervision.md`·`purge.md`) |

## § 라우팅 — 번호는 안정 식별자다

외부 `SKILL.md §x` 인용은 여기서 해소되고 본문은 각 reference에 있다.

## 0. 전제 / 입력
→ `references/install/onboarding.md`

## 0.5 토폴로지 진입 인터뷰 게이트 (fail-closed)
→ `references/install/onboarding.md` (0.5.1–0.5.9). 첫 동작은 토폴로지 인터뷰이며 미선언 시 fail-closed, 브랜치 추론 ✗.

## 1S. 단일노드 온보딩 (topology=single)
→ `references/install/onboarding.md`

## 1. 멀티노드 진입 루틴 (topology=multi)
→ `references/install/onboarding.md` (§1.1–§1.7: 5-전제조건·승인·스캔·성능 게이트·3자 일치·manifest·서브 work_dir).

## 2. 서브 에이전트 환경 구축 (A2A-개념)
→ `references/install/sub_agent_env.md` (§2.1–§2.5.1: 분류학·아티팩트·§2.3 렌더→전달·A2A 계약·카나리·§2.5.1 single 서브 hint 장착). **카나리 미통과 = done ✗.**

### 2.5.2 하네스별 실행환경·업무 권한 동등성

Rust 설치·검증은 `references/install/rust_runtime.md` 소유. 각 노드에서 Rust 빌드·manifest 확인 후 카나리 전에 사람이 권한을 동기화한다: 메인은 `space_ledger.sh --render-main-staging`, 서브는 공식 배달본을 쓰고 `probe=skills/terraforming_node/rust/target/release/harness_permission_probe`로 `"$probe" --install-permissions` 검토 후 `--apply` 실행([양쪽 공통 설치 안내](references/install/rust_runtime.md#양쪽-공통-명령)).
→ `references/install/harness_environment.md`. Codex는 main/sub 모두 `default_permissions = ":danger-full-access"`, `approval_policy = "never"`(named 프로필은 `c22-b-main`·`c22-b-sub` 한정). 호스트 정책은 사람이 sudo 설치, 권한 줄 개정은 [권한 헌장](references/install/permission_charter.md).

## 2.6 호스트 안전체계 — 세션 최종 선택조항 (Y/N · 양 토폴로지 공통)

> single 은 §1S manifest+Flag 기입 직후 · multi 는 §2.5 카나리 통과 직후 이 절로 온다.
> **Flag 발급 이후**에 오는 **독립 Y/N 선택조항**이다(미설치여도 Flag valid).

- opt-out 존중. 통합메모리 노드 후속 안내는 서빙 기동 직전 채팅 1줄뿐 — **serve 스크립트/로그 배너 코드변경 ✗**. **discrete GPU 노드는 무경고.**
- 설치·검증은 사람이 sudo 수행(무인 sudo ✗). 레벨(L1–L3)·자산 표·`### 2.6.1` L3 `docs/request/` 위임 → `references/blackbox/host_safety.md`.
- 자산 뿌리: `skills/terraforming_node/scripts/node_blackbox/` · `skills/terraforming_node/scripts/host_safety/`.
- 데이터 평면 `docs/logs/<node_id>/` → `references/blackbox/logs_plane.md`, WSL2 범위 → `references/blackbox/wsl_scope.md`.

## 2.7 노드 제어 규약 (메인↔서브 평면·범주·권위)
→ `references/orchestration/control_planes.md` (**§2.7.0 분기표 선행**).

### 2.7.0 제1축인 토폴로지 분기
→ `references/orchestration/topology_identity.md`

### 2.7.1 권한 평면 A/B · 2.7.2 행위 3범주 · 2.7.3 B0–B3 상태 · 2.7.4 도구별 권위 · 2.7.5 sync 평면 분리
→ `references/orchestration/control_planes.md`

### 2.7.6 노드 정체성(`role` + `rank`)
→ `references/orchestration/topology_identity.md`

### 2.7.7 A2A 제어명령 프로토콜
→ `references/orchestration/a2a_relay.md` (2.7.7a). 재개 기본은 `relay.sh --supervise-step <camp> --apply` 자동 재발급(승인·중단·복구 가드 통과 필수).

### 2.7.8 서고 접근자 (서브 wiki-desk ↔ 메인 서고)
→ `references/orchestration/grounding_exchange.md` (`library_access.sh` HITL · ssh 강제명령 게이트웨이 · 누락 fail-closed, 진위 사람 리뷰).

### 2.7.9 Phase 감독
→ `references/campaign/phases.md` · 특화층 `references/orchestration.topology.md`.

### 2.7.10 Agent_Card v2 · 서브 manifest
→ `references/install/sub_agent_env.md` (unsigned). 서브 권한면·외부 공간 사다리(`space_ledger.sh`·`space_gate`·`scoped_rm.sh`, delete만 HITL) → `references/install/harness_environment.md`.

### 2.7.11 러너 사다리
→ `references/orchestration/a2a_relay.md`. 회전은 러너 평면 실패에서만(예산 사건 ✗), 소진 = 차단성 HITL.

### 캠페인 체인 (`references/campaign/`)
`layout.md` · `phases.md` · `writers.md` · `assignment_supervision.md` · `purge.md`. 불변식: `rules/workflow.md` §캠페인 아티팩트 체인.

## 3. 결정론 vs 판단 분리

결정론 = §4 스크립트(스캔·게이트·렌더·계약/누락 판정·체크섬). 판단 = 이 페르소나(인터뷰·승인·전환 안내·ib_write_bw·§2.6 Y/N·카나리·인용 진위 리뷰). 회귀: `bash policies/runtime/verify_distribution.sh`, `agent_control.sh --self-test`는 `policies/runtime/runtime_selftest.sh` 호출.

## 4. 공개 표면. 외부 호출 전체 진입점

`antipattern_scan.sh --tripwire`가 이 표 밖 외부 호출을 막는다. 배달 = `render_sub_env.sh` 서브 적재 여부. 활성 진입점은 노드 로컬 Rust ELF `.sh` 런처다(부재 시 exit 2/127, Python 대체 ✗).

| 진입점 | § | 배달 | 비고 |
|---|---|---|---|
| `scripts/campaign_init.sh` | 캠페인 | ✓ | 유일 writer(B `campaign_init`, 플래그 `--help`) |
| `scripts/campaign_template_validator.sh` | 캠페인 | ✓ | 캠페인 뼈대·술어 P1–P6 검증(B) |
| `scripts/selftest_campaign_lifecycle.sh` | 캠페인 | — | 수명 상태·전파 자체검사(`rust-main`) |
| `scripts/manifest_contract.sh` | §0.5·§1S·§2.7.10 | ✓ | Flag/manifest 게이트(B; 프로세스 내는 T 링크) |
| `scripts/node_role_contract.sh` | §2.7.0·§2.7.6 | ✓ | upstream U `node_role_contract` 직접 기동 |
| `scripts/check_sub_hint_equip.sh` | §2.5.1 | ✓(single) | single 서브 hint 장착 판정·`--clone` https 고정 |
| `scripts/scan_node.sh` | §1.3–§1.5·§2.7.10 | ✓(벤치 서브) | 스캔·게이트·`--emit-manifest`·`--p1-self-check`·서브 자기조립 |
| `scripts/render_sub_env.sh` | §2.3 | — | 서브 환경·Card·값 파일 렌더·`--verify-sub-assembly` |
| `scripts/staleness_gate.sh` | spine 1 | — | 조건부 preflight 트리거(`rust-main`) |
| `scripts/bootstrap_canary.sh` | §2.5 | — | model-less 카나리(`rust-main`) |
| `scripts/harness_permission_probe.sh` | §2.5.2 | ✓ | native 권한 관측·설치(`rust`) |
| `scripts/rust_bootstrap.sh` | §2.5.2 | ✓ | Rust 설치·status·offline check·exec |
| `scripts/rust_toolchain.pin` | §2.5.2 | ✓ | Rust 버전·컴포넌트·target 정본 |
| `scripts/build_rust_packages.sh` | §2.5.2 | ✓ | Q/T/P/U/terraforming/정책 locked release 빌드 |
| `scripts/selftest_rust_bootstrap.sh` | §2.5.2 | — | offline 설치·격리 회귀 |
| `scripts/selftest_bootstrap_permissions.sh` | §2.5.2 | — | 카나리 증거·음성대조 회귀 |
| `scripts/selftest_sub_hint_write_scopes.sh` | §2.5.2 | — | 외부 hint 범위 회귀 |
| `scripts/selftest_claude_native_events.sh` | §2.5.2 | — | native 도구 이벤트 회귀 |
| `scripts/relay.sh` | §2.7.7a·§2.7.11 | — | 턴제 릴레이·`--supervise-step`·러너 사다리 |
| `scripts/turn_budget.sh` | §2.7.7a | — | 턴 예산 검증(`adversarial-benchmark/rust-main`) |
| `scripts/agent_control.sh` · `rust-main/src/provider/` · `rust-main/src/transport.rs` · `rust-main/src/provider_claude_code.rs` · `rust-main/src/provider_codex_cli.rs` · `rust-main/src/provider_agy.rs` | §2.7.7 | — | provider-neutral orchestrator·adapter·transport(`rust-main`) |
| `scripts/selftest_harness_switch.sh` | §2.7.7 | — | 하네스 전환·세션·원장 경쟁 회귀 |
| `scripts/library_access.sh` | §2.7.8 | — | 서고 접근점 발급·회수(HITL) |
| `scripts/audit_session_ssh.sh` | §2.7.7 | — | 세션 transcript ssh 감사(A1) |
| `scripts/agent_card_contract.sh` | §2.7.10 | — | Agent Card v2 검증 |
| `scripts/node_blackbox/logs_lifecycle.sh` | §2.6 | — | `docs/logs` 수명 집행 |
| `scripts/node_blackbox/seed_from_journal.sh` | §2.6 | — | Phase 0 레거시 저널 수확 |
| `scripts/node_blackbox/adversarial_stress.sh` | §2.6 | — | 방어층 가압 시험(벤치마커 ✗) |
| `scripts/node_blackbox/node_identity.sh` | §2.7.6 | ✓ | `node_id` 해소(`bb_host identity`) |
| `scripts/node_blackbox/` (`blackbox_session.sh`·`budget_renew_loop.sh`·`blackbox_eta.sh`·`regen_envelope.sh`·`blackbox_thermal.sh`·`mem_watchdog_eta.sh`·`thermal_watchdog.sh`·`agent_guard.sh`·`install_node_blackbox.sh`·`verify_node_blackbox.sh`·`purge_host_safety.sh`) | §2.6·§2.6.1 | ✓ | 워치독·데이터 평면·HITL sudo 설치/검증/정리(`rust/src/hostsafety/`) |
| `scripts/node_blackbox/publish_install_request.sh` | §2.6.1 | — | 메인 전용 L3 수행지시서 발행 |
| `skills/terraforming_node/scripts/host_safety/` | §2.6 | ✓ | 협역 워치독 `mem_watchdog.sh` · 설치자 `install_host_safety.sh` |
| `scripts/campaign_init.py` · `scripts/turn_budget.py` · `scripts/agent_control.py` · `scripts/manifest_contract.py` · `scripts/manifest_contract_compat_owner.py` | — | — | 골든·스키마 문자열 호환용 퇴역 경로(현행 `.sh`) |

- 배달 입력은 `RepoInput::runtime`/`main_only`·`include_str!`에서 파생(미선언 fail-closed · 메인 전용 `plane = "main"`).
- `scan_node.sh` 설치 방식 해소: [onboarding](references/install/onboarding.md#설치-빌드-방식).
- 서브 배달은 `.sh` + Rust 소스(`target/`·`.py` 제외)만 전달하며, 소스 변경 시 `sync_to_sub.sh --apply`가 서브에서 `--offline` 빌드한다(실패 exit 14 · `references/install/rust_runtime.md` §서브와 다른 PC 배포).

## 5. 금지

- 무단 스캔·서브 무단 프로빙(A2A·문서 회수 사용) · HITL 없는 서브 `work_dir` 신설(§1.7) · `ib_write_bw` 미검증 멀티-ready 기입.
- 무증거 manifest 오버라이드 · topology/브랜치 불일치(3자-일치 위반) · 빌딩블럭·메인 manifest의 서브 전달(값 파일만 배달, 서브 자기 조립).
- 무증거 빈 정체성 렌더 · 템플릿 IP/호스트 baking(PII-free) · 카나리(§2.5) 미통과 done 선언 · 재스캔으로 검증 대체.
- SSH 키 교환·물리망 대행 · 에이전트 무인 sudo 실행(호스트 안전체계 설치 주체는 항상 사람).
