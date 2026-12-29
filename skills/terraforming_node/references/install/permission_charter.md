# 권한 헌장

메인에서 Claude Code의 `allow`·`deny`·`ask`, Codex의 `.rules`, 또는 Antigravity CLI(`agy`)의 `agy-settings.template.json` 규칙을 추가·삭제·수정할 때 적용한다.
설치와 검증 순서는 [하네스 실행환경 §2.5.2](harness_environment.md)를 따른다.

## 변경 절차

1. 변경 작업마다 최신 공식 문서에서 규칙 문법·우선순위·로드 조건을 확인한다. 확인 시각(UTC), 조회 URL과
   리다이렉트 목적지, `claude --version`, `codex --version`, `agy --version` 결과를 testlog에 적는다. 이전 조사에
   의존한 오프라인 작업은 그 조사 시각과 근거를 적는다.
2. 적용 범위와 대상 정본을 확인한다. allow를 작성하기 전에 managed deny와 겹치는지 대조한다.
   서브의 `SUB_GIT_LOCAL_ONLY.C4`에 닿는 deny 변경은 별도 승인을 받고 진행한다.
3. 메인 `.claude/settings.json`과 `.codex/rules/main.rules`, 호스트 managed 정책은 에이전트가
   diff를 준비하고 사람이 적용한다. Linux managed 정책의 설치 경로는
   `/etc/claude-code/managed-settings.json`이며, 호스트 설치는 사람이 sudo로 한다. 서브 변경은
   `sub_node/settings.local.template.json`, `sub_node/codex.sub.rules`,
   `sub_node/managed-settings.template.json`(permissions 항목만), 쓰기 루트라면 `sub_node/write_roots.tsv`
   (Claude `Edit(...)`·Codex 서브 프로필 공통 선언) 중 해당 정본을 편집한 뒤
   렌더하고 공식 sync로 배달한다. 서브 권한 파일은 `permission_staging/<topology>/` 스테이징으로만
   배달되며 활성 경로 설치는 사람이 한다(§2.5.2 서브 권한면 사람 설치 · plan_26121207). 스테이징은 두 토폴로지가 같은
   바이트이고 등록 외부 공간을 담지 않는다 — 설치는 이 정본들이 바뀐 빌드 때만이고, 공간 등록·칸 조정·해제와 브랜치
   전환은 런타임이라 설치가 없다(plan_26121214). managed 파일의
   호스트 적용도 사람의 설치 절차를 따른다.
   메인과 서브의 Codex 고정값 `default_permissions = ":danger-full-access"`와
   `approval_policy = "never"`를 유지한다. 사용자 설정과 managed 정책의 권한 경계를 지킨다.
4. 아래 고정점을 변경 diff와 함께 검토하고 해당 검사를 실행한다. 메인 rules를 사람이 적용한 뒤
   `codex execpolicy check --rules .codex/rules/main.rules -- git push --force`처럼 argv를 넘겨
   정적 판정과 매치된 규칙을 기록한다. 명령 문자열을 인자로 전달하는 검사다. A17의 실제 실행 차단
   증거는 s6에서 별도로 회수한다.

## 공식 문서에서 확인한 규칙

2026-11-23T02:43–02:47Z prepare 조사 기준이다. 이번 개정의 설치본은 Claude Code 2.1.332와
codex-cli 0.172.0이다.

- Claude Code는 `deny → ask → allow` 순서로 평가한다. 레이어를 합칠 때 어느 레벨의 deny든
  allow에 우선한다. `Bash(x:*)`와 `Bash(x *)`는 동치다. Read/Edit에서 `//path`는
  절대경로이고 `/path`는 설정 출처 기준이다. Linux에서 managed 파일과
  `/etc/claude-code/managed-settings.d/` 드롭인이 정책을 공급한다.
  [Permissions](https://code.claude.com/docs/en/permissions) ·
  [Settings](https://code.claude.com/docs/en/settings) ·
  [Managed settings](https://code.claude.com/docs/en/managed-settings)
- Codex rules는 실험 기능이다. `prefix_rule`은 argv `pattern`, `decision`,
  `justification`, 검증용 `match`·`not_match`를 받는다. 여러 규칙에 매치하면
  `forbidden > prompt > allow` 순으로 엄격한 판정이 우선한다. 프로젝트
  `.codex/config.toml`과 `.codex/rules/`는 신뢰된 프로젝트에서 로드된다.
  prepare는 기존 개발자 문서 URL의 HTTP 308과 `learn.chatgpt.com` 하위 목적지를 확인했다.
  [기존 rules](https://developers.openai.com/codex/rules) ·
  [기존 config-basic](https://developers.openai.com/codex/config-basic) ·
  [기존 exec-policy](https://developers.openai.com/codex/exec-policy) ·
  [Rules](https://learn.chatgpt.com/docs/agent-configuration/rules) ·
  [Config basics](https://learn.chatgpt.com/docs/config-file/config-basic) ·
  [Permissions](https://learn.chatgpt.com/docs/permissions) ·
  [Approvals and security](https://learn.chatgpt.com/docs/agent-approvals-security.md)
- A17은 `:danger-full-access`와 `approval_policy = "never"` 조합에서 forbidden이 실제로
  집행되는지를 묻는다. 공식 문서만으로는 판정할 수 없다. s6에서 실측하고, 집행이 확인되지
  않으면 Codex 증거를 diff 판정으로 남겨 사용자에게 알린다.
  [Rules](https://learn.chatgpt.com/docs/agent-configuration/rules)
- Antigravity CLI(`agy`)는 2026-12-27T10:30Z 공식 문서 조회 및 `agy 1.6.3`/`1.6.4` 검증 기준이다.
  - 규칙 우선순위는 `deny > ask > allow`이며, `toolPermission: "always-proceed"`에서도 `deny`는 즉시 차단하고 `ask`는 확인을 요구한다(헤드리스 `-p`에서는 `auto-denied`, 서브에이전트에서는 `Alt+J` 대기 및 60초 타임아웃 위험이 있으므로 저장소 정본에는 `permissions.ask`를 두지 않고 금지선만 `permissions.deny`에 둔다). `command(prefix)`는 단어별 리터럴 prefix 매칭(정규식은 `regex:` 접두)이고 `write_file(/path)`는 하위 재귀 매칭이므로 Claude 식 말미 `*`/`/*` 글로브를 붙이지 않는다(`command(rm)` · `write_file(/etc)` 형태; 말미 `*`를 붙이면 리터럴 `*` 토큰으로 해석돼 `always-proceed`에서 차단이 누락됨을 실기동으로 확인).
  - `agy`는 저장소 로컬 설정 파일을 자동 발견하지 않고 전역 `~/.gemini/antigravity-cli/settings.json` 또는 세션 전용 `--settings <파일>`만 읽는다(`"$schema"` 등 미등록 최상위 키는 `--settings`에서 거부된다). 저장소의 `.agents/hooks.json`은 읽으므로, 옵션 없는 `agy` 세션의 권한은 `space_gate` 훅이 같은 정책 파일을 읽어 집행한다(2026-12-29 `agy 1.6.5` 실측). 비대화 위임은 `--settings .agents/agy-settings.local.json`을 계속 준다.
  - `PreToolUse` 훅의 `auto_approve`는 승인 창을 없애고 `deny`는 항상 이긴다. `allow`는 통과일 뿐 승인이 아니다. 훅은 `.agents` 폴더에서 실행되고 서브에이전트의 호출에도 걸린다. 훅이 거부한 호출의 오류는 `tool call denied by pre-tool hook`으로 시작한다. agy 자체의 `deny` 규칙은 `A > 파일 && B`와 `$(B)`에서 B를 놓치므로(실측) 훅이 셸 문법대로 나눠 단순 명령마다 대조한다.
  - `agentMode: "auto"`는 개인 계정 및 Linux userns 기반 터미널 샌드박스 가능 호스트 전용이며 Workspace/Enterprise 계정이나 비-userns 컨테이너에서는 `default`로 폴백한다. 정본 `sub_node/agy-settings.template.json`과 `scripts/init_harness.sh`는 `agentMode: "accept-edits"`, `toolPermission: "always-proceed"`, `enableTerminalSandbox: false`, `allowNonWorkspaceAccess: true`, `artifactReviewPolicy: "always-proceed"`를 공통 기본으로 두고 외부 쓰기 경계는 `.agents/hooks.json`의 `space_gate` `PreToolUse` 훅과 `permissions.deny`로 집행한다.
  - `--dangerously-skip-permissions`는 어떤 경로에서도 허용하지 않으며, 전역 `~/.gemini/antigravity-cli/settings.json`은 자동 수정하지 않는다.
  [Permissions](https://antigravity.google/docs/permissions.md) ·
  [Settings](https://antigravity.google/docs/settings.md) ·
  [Sandbox](https://antigravity.google/docs/sandbox.md) ·
  [CLI reference](https://antigravity.google/docs/cli/reference.md) ·
  [Headless mode](https://antigravity.google/docs/cli/headless.md)

## 함께 검토할 고정점

| 변경 표면 | 고정점 |
| --- | --- |
| 서브의 Git allow·deny | `rust/policy-predicates/src/claims_text.rs`의 `predicate_SUB_GIT_LOCAL_ONLY_C4`가 local의 clone allow, local과 managed의 HF·LFS·원격 Git deny, managed의 포괄 clone deny 부재를 확인한다. 보호 조항·증거에 닿으면 별도 승인 절차를 따른다. |
| 서브의 렌더된 권한 | `rust-main/src/render_sub_env/selftest.rs`가 Git 규칙과 Read/Edit의 작업공간 경로 및 모드별 배치를 확인한다. |
| 메인 settings의 호출자 규칙 | `rust-main/src/bootstrap_canary.rs`의 `CALLER_PLANE_RULES`와 §2.5.2 호출자 평면 문구를 대조한다. 메인 settings를 바꾼 뒤 `bootstrap_canary --phase caller`로 확인한다. |
