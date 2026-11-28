# request_<YYMMDDHH>_서브_에이전트_활성화

> **수행지시서 템플릿**(추적 · PII-free) — terraforming_node `references/install/sub_agent_env.md` §서브 에이전트 활성화가 쓴다.
> 메인 Agent 는 카나리 discovery(`bootstrap_canary.sh --topology single --invoke ...`)가 **비활성 신호**(exit 4 = 실행 실패:
> SSH 전송 실패(rc 255)·서브 `claude` CLI 없음/PATH 밖(`runner_unavailable`)·비0 종료·권한 거부 ·
> exit 5 = 서브 `claude` 가 JSON·결과 모양이 아닌 출력을 냄(로그인 만료·대화형 프롬프트 대기 등) · exit 124 = 시간 초과)를 보였을 때만 이 파일을 복제해
> `docs/request/request_<YYMMDDHH>[_MM_SS]_서브_에이전트_활성화.md` 로 발행한다(이름은 `wiki-desk/rust/src/doc_naming.rs` 로 실제
> KST 시각에서 파생 · `<…>` 자리는 발행 시 채운다 · 이 인용 블록은 지운다).
> 왜 사람인가: 서브 에이전트의 활성화(로그인·인증·CLI 설치)는 **사용자 책임**이다(사용자 결정 2026-11-22). 메인은 서브 manifest 를
> **대리 발급하지 않는다** — 서브가 자기 manifest 를 조립하고 메인은 감독 대조로 확인만 한다. 서브 Flag 가 없는 동안은 기존 게이트가
> 막는다(info-only). 인증 값은 비밀이라 에이전트는 만들지도 옮기지도 않고 **존재만** 확인한다.

## ① 전제·준비물

- 대상: single 서브 노드 1대(manifest `nodes[sub]` · sub_mode `a2a-agent`). 그 노드에 셸로 로그인할 수 있는 사람.
- 서브 워크스페이스 경로: `<SUB_WORKSPACE>` — 얻는 법: 메인 `output/single/manifest.yaml` 의 `nodes[sub].work_dir`.
- 서브 주소·계정: `<SUB_SSH>` — 얻는 법: 같은 manifest 의 `nodes[sub].host` · `ssh_user`.
- 이번 카나리가 보인 신호: `<CANARY_SIGNAL>` (exit 4 · 5 · 124 중 하나와 결과 JSON 의 `reason_codes` — 예 `NONZERO_EXIT`·`RUNNER_UNAVAILABLE`).
- 카나리 예산 선언: `<TURN_BUDGET>` — 메인이 선언한 `--max-turns`·`--timeout-seconds`·`--budget-source` 값(기본값 없음 · 선언이 없으면 카나리는 시작하지 않는다).
- 서브 코드에이전트(Claude Code CLI) 계정 인증 수단(사람 소유).

## ② 단계별 명령 (서브 노드에서 · 사람이 직접)

```bash
# A) 서브로 SSH 가 되는지(메인에서) — 카나리가 exit 4(SSH rc 255)였다면 먼저 이것이 풀려야 한다
ssh -o BatchMode=yes <SUB_SSH> true && echo ssh-ok

# B) 서브에서: CLI 존재와 로그인 상태 — 인증 값은 화면에 찍지 않는다
command -v claude && claude --version
claude auth status 2>&1 | head -3      # 로그인 안 돼 있으면 대화형으로 `claude` 를 한 번 실행해 로그인한다

# C) 서브에서: Rust 도구체인이 준비됐는지 — 서브는 자기 노드에서 빌드한다(서브 에이전트가 쓰는 scan_node 등의 실행체 전제)
cd <SUB_WORKSPACE>
bash .claude/skills/terraforming_node/scripts/rust_bootstrap.sh status
```

판정: A 는 `ssh-ok` 가 찍힌다 · B 는 `claude` 경로와 버전이 나오고 `auth status` 가 로그인 상태를 말한다 · C 는 `state=ready` 와 exit 0 이다
(`status` 는 도구체인만 본다 — `state=missing|partial|stale|foreign` 이면 exit 3 이고 `reason=` 줄이 원인이다. 이 지시서의 범위는 도구체인 확인까지이며,
프로젝트 실행체 빌드(`build_rust_packages.sh` 등)는 설치 흐름의 별도 단계다).

## ③ 성공 판정

메인에서 카나리 discovery 를 다시 돌려 exit 0 이 나와야 한다(`--topology` 와 예산 3종은 필수 — 없으면 시작하지 않는다).

```bash
bash .claude/skills/terraforming_node/scripts/bootstrap_canary.sh --topology single --target sub \
    --max-turns <N> --timeout-seconds <S> --budget-source "<선언 근거>" --invoke
```

- 기대: exit 0 — 서브의 `claude -p` 가 task-report 스키마에 맞는 JSON 으로 응답한다.
- 활성이 확인되면 메인은 relay 로 서브에 manifest 자기조립을 맡긴다(`sub_agent_env.md` §서브 manifest 자기조립). 이 지시서의 범위는 활성화까지다.

## ④ 실패 시 분기

| 증상 | 조치 |
|---|---|
| exit 4 · SSH rc 255 | 네트워크·키·`known_hosts` 를 사람이 확인한다. 메인이 키를 대신 만들지 않는다 |
| exit 4 · `runner_unavailable` | 서브에 `claude` CLI 가 없거나 PATH 밖이다 — 설치·PATH 를 고친 뒤 ② B 를 다시 한다 |
| exit 5 · JSON 아님 | 로그인 만료·대화형 프롬프트 대기 — 서브에서 `claude` 를 열어 로그인 상태를 확인한다 |
| exit 124 | 서브가 응답하지 못했다 — 부하·네트워크를 확인한다. 타이머를 늘려 우회하지 않는다 |

## ⑤ 회수물 (에이전트에게 돌려줄 것)

- ③ 의 카나리 discovery 종료 코드와 출력(비밀 미포함).
- 인증 값·토큰은 **회수물이 아니다**.

## ⑥ 예상 소요·비용

- 사람 5~15분(로그인 포함). 비용 없음.
