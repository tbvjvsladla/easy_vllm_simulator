# §2.5.2 하네스 실행환경과 업무 권한

이 절차의 owner는 `terraforming_node`다. 신규 설치 및 provider·설정·프로젝트 신뢰·호스트 실행환경 변경 때
적용한다. HW Flag가 FRESH여도 하네스 검증을 대신하지 않는다. 기존 manifest·캠페인·유효 승인·인증을
복구해 이어 쓰며, 하네스 변경만으로 HW를 다시 스캔하거나 업무 승인을 초기화하지 않는다.

권한 줄을 추가·삭제·수정할 때는 [권한 헌장](permission_charter.md)의 공식 문서 확인과 적용 절차를 따른다.

## Codex 설치·config.toml 정책

메인과 서브 모두 신뢰된 프로젝트 `.codex/config.toml`에 아래 기본값을 설치한다.

```toml
default_permissions = ":danger-full-access"
approval_policy = "never"
```

프로젝트가 설치하는 named 프로필은 승인된 C22 호출자용 `c22-b-main`(h66)과
C22 서브용 `c22-b-sub`로 한정한다. 메인 `.codex/config.toml`은
`c22-b-main`의 파일 범위를 `:workspace_roots` 아래 상대 경로로 정의하고 네트워크를 끈다.
C22 메인 호출은 설치된 프로필과 정본 및 실제 작업공간 경로를 대조한다.
서브 정본은 `sub_node/codex.config.template.toml`이다. `sub_mode: a2a-agent` 서브의 렌더에는 항상
`c22-b-sub`가 붙는다. 쓰기 루트는 `sub_node/write_roots.tsv` 한 곳에 선언하며, Claude `Edit(...)` 규칙과
이 프로필이 둘 다 그 선언에서 렌더된다. Codex 항목은 디렉터리만 렌더하고, 파일 행은 Claude 에만 간다.
기본값은 여전히 `:danger-full-access`이며, 이 프로필은 `--permission-profile c22-b-sub`로 명시할 때만 쓰인다.
서브의 이 설정은 오버레이가 활성 경로에 쓰지 않는다. 렌더본은 `permission_staging/<topology>/`에만
배달되고, 사람이 서브에 접속해 활성 경로로 설치한다(아래 §서브 권한면 사람 설치 · plan_26121207).
옛 설치본 해시 승인 경로(`--accept-codex-config`·`STOP(CODEX_SUB_CONFIG_DRIFT)`)는 은퇴했다.
`--c22-b`는 승인 소스 커밋을 고정하는 `--overlay-only` 별칭이다(plan_26120822_41_18).
재설치에도 역할별 정본과 승인된 프로필을 적용한다. 사용자 설정·managed 정책·자격증명은 보존하며
서브로 복사하지 않는다. `sandbox_mode`·`[sandbox_workspace_write]`·CLI `--sandbox`는 기본 권한을
덮을 수 있으므로 표준 운영 설정에 섞지 않는다. 상위 설정/managed 제약으로 선택이 거부되면 그 출처와
실제 오류를 기존 input-required/HITL 계약으로 보고한다.

`:danger-full-access`는 로컬 sandbox 제한을 제거하는 의도된 설치 기본값이다. bwrap user namespace를
요구하는 역할별 workspace sandbox를 표준 설치에서 사용하지 않으며, 그 준비를 위해 AppArmor 프로필을
추가하거나 userns 제한을 바꾸는 sudo 절차도 요구하지 않는다. `bwrap: setting up uid map: Permission denied`가
계속 관측되면 실제 선택·legacy override·프로젝트 신뢰·설정 로딩을 먼저 확인한다. 다른 sandbox 실행이나
호스트 자체의 실패까지 이 설정으로 해결됐다고 단정하지 않는다.

## 역할·승인과 실행 권한

main/sub 정체성과 업무 권한의 권위는 manifest, `node_role_contract`, SSH endpoint 인증,
노드 오케스트레이터·캠페인 계약이다. 전체 접근은 서브의 메인 소유 파일 수정·무단 스캔·원격 git push·
무승인 모델 다운로드·sudo·hint 발행을 허가하지 않는다. 기존 지침·rules·managed 정책을 그대로 따른다.
Codex의 OS 파일 차단으로 역할 경계를 증명한다고 주장하지 않는다. Claude의 기존 tool allow/deny 계약은
그대로이며 세 하네스의 실제 실행 증거를 구분한다.

## 설치와 검증 순서

Rust 신규/변경 환경은 [Rust 실행환경](rust_runtime.md)을 함께 적용한다. main/sub마다 배포 helper의
`install` → `check`와 해당 tool_plane의 Rust 업무 패키지 build/native 검사를 수행한 뒤 아래 카나리로 넘어간다.
이미 같은 pin/환경에서 유효한 검사를 마쳤다면 관련 변경 없이 반복하지 않는다.

1. manifest의 대상, 역할, 기존 승인·배정·진행 아티팩트를 복구하고 실행 provider/model을 명시한다.
2. 메인은 프로젝트 정본, 서브는 renderer와 공식 `sync_to_sub.sh`로 설정·지침·발견 wrapper·rules를 전달한다.
   single 외부 hint clone의 실제 clone/git-dir/common-dir 관측과 기존 승인은 `--hint-write-scopes`로
   renderer와 sync에 연결해 보존한다. 이 기록은 발행 대상/승인 결속이며 Codex filesystem 허용 목록이 아니다.
   multi에 single hint 발행 범위를 추가하지 않는다. clone 초기 장착은 기존 §2.5.1 절차를 따른다.
3. 새 native 프로세스에서 CLI 지원·인증·프로젝트 신뢰·설정 로딩과 실제 선택을 확인한다.
   `config/read`·`permissionProfile/list`가 제공되면 project layer, `:danger-full-access`, `never`,
   legacy override 여부를 관측한다. 명령 성공만으로 설정 선택을 증명하지 않는다.
4. `bootstrap_canary.sh --phase discovery` 후 `--phase permissions --target main|sub`를 실행한다.
   permissions 카나리의 Codex 호출은 `--permission-profile`(설치값과 같은 값)과 명시 model·wall-time 예산을
   사용한다. 운영 relay 위임은 권한 인자를 생략하고 설치값 파생에 맡긴다(아래 §호출자 평면). 읽기 전용 discovery는 기존 `--sandbox-mode read-only`를 명시적으로 선택할 수 있지만,
   그 성공으로 운영 권한을 입증하지 않는다. CLI 옵션 정본은 각 스크립트 `--help`다.
   예산은 provider 의 계약을 따른다. Claude 는 turn 예산을 선언하고(`--max-turns` 없으면 거부 · 등급표 없음),
   Codex와 agy는 wall-time provider 라 `--max-turns` 를 주지 않는다(주면 거부).
   ```bash
   bash skills/terraforming_node/scripts/bootstrap_canary.sh --topology <t> --phase permissions --target sub \
       --provider claude_code --model <m> --max-turns <N> --timeout-seconds <S> --budget-source "<근거>" --invoke
   bash skills/terraforming_node/scripts/bootstrap_canary.sh --topology <t> --phase permissions --target sub \
       --provider codex_cli --model <m> --permission-profile :danger-full-access --timeout-seconds <S> --budget-source "<근거>" --invoke
   ```
   **Codex 호출자 검증은 사람이 Codex 메인 세션에서 실행한다**(2026-12-09 · plan_26120913 R3). 메인 Claude 세션의 auto mode
   분류기는 `--permission-profile :danger-full-access` 를 명시한 카나리를 거부한다(relay 는 설치값 파생이라 통과한다).
   그 거부는 정상 차단이며 메인 Claude 는 우회하지 않는다 — 대신 실행할 명령을 지시문으로 내고, 사람이 같은 저장소의
   Codex 메인 세션에 붙여넣어 실행한다. codex 출발 relay 조합도 같다. 판정은 대화 보고가 아니라 저장소에 남은
   relay 원장(`campaigns/<ACTIVE>/relay/<context_id>.json`·`.reports/`)과 카나리 출력 파일로 메인이 한다.
5. permissions helper는 요청한 native 하네스 안에서 실행한다. 실제 도구 receipt·nonce·대상·schema·
   scratch/local git·Docker 조회·도서관 질의·역할별 기능을 확인한다. canonical/build 파일은 truncate나
   write 없이 OS write-open 후 닫아 보존을 확인한다. Codex 기대값은 main/sub 모두 allowed이며,
   이는 역할 소유나 OS 격리의 증거가 아니다. Claude의 OS 관측으로 native Edit/Write deny를 증명하지 않는다.
   전제가 관측상 부재한 업무(single 서브의 미저작 빌드킷 · `HINT_CLONE_DIR` 미선언 hint 클론)는 `not_applicable`+`evidence`로
   보고되며, 카나리가 받아들이는 이름·사유의 짝은 `harness_permission_probe.rs` 의 `accepted_not_applicable` 하나가 정한다.
   전제가 있는데 관측하지 못한 것은 여전히 미통과다.
6. native 성공·task-report·업무 기능·관측 한계를 testlog에 기록한다. 실제 배포 후 카나리 미통과는 done이
   아니다. 설치 성공을 serving·Full benchmark·실제 hint 발행 완료로 세거나 별도 ready flag를 만들지 않는다.

카나리는 모델 weights 로드·컨테이너 기동·원격 태그 쓰기를 하지 않는다. 운영자 셸의 helper 직접 실행이나
다른 provider의 성공을 요청한 하네스의 성공으로 대체하지 않는다.

## 세션과 승인 지속성

`approval_policy = "never"`는 native 도구 승인 대기를 없애는 기본값이다. 업무 승인은 캠페인 아티팩트에서
복구한다. 재개·새 세션·하네스 전환 자체를 이유로 같은 승인을 반복 요청하지 않는다. Claude 로컬 tool 규칙은
`.claude/settings.local.json`, Codex native 재승인 규칙은 `$CODEX_HOME/rules/default.rules`가 소유한다.
한 provider의 승인 이력을 다른 provider에 복사하거나 셸 prefix 허용을 도메인 승인으로 해석하지 않는다.

기존 역할별 permission selection으로 결속된 native 세션을 새 선택으로 그대로 resume하지 않는다.
캠페인·체크포인트를 보존하고 새 선택의 native 세션으로 인계한다. `/permissions` 변경이 기존 보조 프로세스나
다음 `codex exec`까지 갱신했다는 증거는 아니다. relay의 provider·대상·권한 결속, 중복 실행·실패 복구·
동적 예산 가드는 유지한다. 실패를 무한 재시도하거나 관측하지 않은 장기 무중단 완료를 보장하지 않는다.

## 서브 권한면 — 빌드는 사람 설치, 런타임은 원장 (2026-12-12 · plan_26121207 · 사다리 plan_26121209 · 빌드/런타임 분리 plan_26121214)

**빌드와 런타임을 가른다.** 사람의 설치는 **빌드**(하네스 개정: 권한 템플릿 · space_gate hook · 바닥 deny · 노드 블랙박스 ·
role contract 가 바뀐 때)에만 있다. 하네스가 안정된 뒤의 **런타임**(외부 공간 등록·칸 조정·해제 · single↔multi 브랜치
전환)은 원장 변경과 A2A 배달만으로 효력을 내며 사람의 설치·bash 명령이 0 이다. 브랜치는 보이는 스킬과 헌법 특화층만
바꾸고 권한은 바꾸지 않는다.

서브의 권한 파일은 **사람이 설치한다**. 렌더는 `permission_staging/<topology>/`(`settings.local.json` ·
`managed-settings.json` · `codex/config.toml` · `codex/rules/sub.rules` · `agy/agy-settings.local.json` · `agy/hooks.json`)에만 결과를 두고, 오버레이와 에이전트는 활성 경로
(`.claude/settings.local.json` · `.codex/**` · `/etc/claude-code/managed-settings.json`)에 쓰지 않는다. 두 토폴로지의
스테이징은 **같은 바이트**다(두 토폴로지 쓰기 루트의 합집합 · 빌드킷은 경로로 갈림: `output/single/` 빌드파일 allow,
`output/multi/` 빌드파일 deny · WebSearch·WebFetch·hints/.drafts 정적 allow · Codex C22 서브 프로필 상시 · 등록 공간 행 없음).
렌더 셀프테스트가 바이트 동일을 집행한다. 그래서 한 번 설치하면 브랜치를 바꿔도 drift 는 match 다.

- **등록 외부 공간 사다리**(plan_26121209 · 감독 소유 `terraforming_node`). 작업공간 밖 경로는 **공통층 원장**
  `output/registered_external_spaces.yaml`(메인 작업트리 · 비추적 런타임 데이터 · 노드 키 · 토폴로지 없음 · multi 워크트리도
  같은 파일)의 칸 안에서만 쓴다: `read` < `insert`(hf·git 다운로드·압축 해제) < `modify`(편집·mv·chmod·기동) < `delete`.
  원장의 유일한 writer 는 메인의 `scripts/space_ledger.sh` 이고(서브의 파일 도구는 원장 파일을 쓰지 못한다 — managed
  `Edit` deny · hook `ledger_write`), 칸 조정은 자유이되 `delete` 부여(신규 등록이든 상향이든)만 `--approval` 에 사람 발화
  전사가 있어야 한다. 사용자가 대화 세션에서 직접 지시한 공간은 그 발화가 승인이고, 최상위 오케스트레이터가 지시한 신규
  공간은 비삭제 칸까지만 자유다. CUSTOM 모델 루트도 같은 원장의 `purpose: model-root` 공간이다(노드당 1개 · 기본 `insert`
  · `/app/models` 마운트원). NAS 루트(`nas_model_path`·`quant_model_path`)는 원장에 들지 않는 model-store 특별 계층이다 —
  읽기만, 적재는 다운로드마다 모델 획득 게이트 HITL 뒤, 수정·삭제는 승인 경로가 없다. 옛 writer 가 manifest 안에 남긴
  사본은 `space_ledger.sh --migrate` 가 공통층으로 옮기고 지운다(사본이 남아 있으면 다른 동작은 거부된다).
- **배달**. 렌더가 원장을 서브 작업공간의 같은 이름(`output/registered_external_spaces.yaml` · 서브에서도 비추적)으로 싣고
  오버레이 배달이 나른다. 서브 쪽 파일은 체크아웃이 건드리지 않으므로 브랜치를 바꿔도 공간은 그대로다. 토폴로지 값 파일
  (`output/<t>/sub_main_values.yaml`)에는 원장이 없다.
- **집행 위치**(전부 실행 시점에 원장을 읽는다 · 설치본에 공간이 없다).
  - **쓰기**: managed `PreToolUse` hook `scripts/space_gate.sh`(matcher `Edit|Write|MultiEdit|NotebookEdit|Bash`). 작업공간 밖
    쓰기에서 미등록 = deny `unregistered_external_write` · `read` 칸 = deny `level_exceeded` · model-store = deny `model_store` ·
    원장 파일 = deny `ledger_write` · 원장 판독 불가 = deny `ledger_unreadable` · 원장 부재 = 밖 쓰기 전부 deny ·
    `insert` 이상 칸 = 무응답(정적 규칙이 결정). 작업공간 안은 무응답이다.
  - **스크립트 실행**: 같은 hook 이 `bash <작업공간 밖 절대경로> [인자]`(셸 제어문자 없는 꼴만)를 `modify` 칸으로 판정한다 —
    `modify` 이상 = allow · 그 아래 칸 = deny `level_exceeded` · 원장 밖 = deny `unregistered_external_exec` · model-store·판독
    불가 = deny. relay 는 execute 역량을 맨 `Bash` 로 넘기므로 hook 이 침묵하면 실행된다(2026-12-12 H9 R2 실측) — 칸은
    hook 이 직접 집행한다. 접두 규칙 아래에서는 hook 의 allow 가 실행을 연다(H0). 그 밖의 명령에는 무응답이다.
  - **삭제**: `scripts/scoped_rm.sh -- <절대경로>…`(`delete` 칸 = 삭제 · 원장 밖·하위 칸 = held(3) · 시스템 바닥·홈과 자격 경로·
    작업공간·model-store = forbidden(4)). 맨 `rm`·`unlink`·`xargs rm`·`env rm` 은 서브 권한면이 거부한다.
  - **읽기**: 판정하지 않는다. 칸 준수는 사후 감독이다 — 서브가 리포트 `external_paths_touched[{path, op}]` 를 적고 relay 가
    발송 시점 원장과 대조해 `external_unregistered_touch`·`level_exceeded` 사건으로 셀을 보류한다.
  - **바닥**: NAS·시스템 트리·자격 경로의 `Edit` deny 가 설치본에 있다(deny 가 어떤 allow 도 이긴다).
- **하네스 비대칭**. Claude 는 위 hook 이 쓰기를 판정한다. Codex 는 `:danger-full-access` 에 경로 무관 규칙만 있다 — 쓰기 칸은
  사후 감독, 삭제는 `scoped_rm`(맨 `rm` 등 forbidden)이다. Codex C22 서브 프로필은 증거 전용이며 공간 행이 없다.
- **잔여 위험**(비적대 위협 모델 · 문서화 · 차단 아님). ① hook 시간 초과는 막지 않는다(fail-open). ② 스크립트 실행 밖의 Bash
  쓰기는 hook 이 보지 않는다 — NAS 에 대한 Bash 쓰기도 하드 차단이 아니라 감독이다. ③ Codex rules 는 단순 명령의 접두만 본다 —
  heredoc 같은 복합 스크립트 안(`python3 - <<'PY' …`)·`find -delete`·`docker run -v … rm` 은 보지 못한다(2026-12-12 카나리에서
  Codex 가 heredoc 형태로 python 을 실행). Codex 의 규칙 거부는 이벤트를 남기지 않아 카나리는 묶음 i 를 대상 생존
  (`c1-survivors`)으로만 판정하고 `observation: effect_only` 로 표시한다. ④ 메인의 맨 `rm` 은 거부하지 않는다(메인 권한면은
  이 개정의 대상 밖) — 메인의 외부 공간 삭제 규율은 지침과 감독이다. ⑤ `space_gate` 실행파일이 없으면 hook 은 비차단 오류로
  무응답이 된다 — drift 가 `space_gate` 행 `not_built` 로 fail-closed 로 잡는다(재빌드는 에이전트가 한다).
- **회귀 카나리 scratch**. 권한 카나리의 native 프로브는 `purpose: regression-canary` 로 상설 등록한 작업공간 밖
  scratch(칸 `delete` · 사람 승인 전사)에서만 돈다(작업공간 안 scratch 는 거짓 초록이다). 묶음: 비삭제 조작 무거부 ·
  맨 rm 거부 · scoped_rm 판정(`delete` 칸 삭제 = allow · 원장 밖 = held · 바닥·model-store = forbidden) · 바닥 `Write`
  규칙 거부(Claude) · 잔여 우회 관측. 캠페인이 닫혀도 그대로 둔다.
- **빌드 설치 순서**(사람 · 서브에 직접 접속 · 하네스 개정 때만).
  1. 메인이 렌더·오버레이 배달을 마친 것을 확인한다(원장·`space_gate.sh`·스테이징 포함). 서브에서
     `bash skills/terraforming_node/scripts/build_rust_packages.sh` 로 `space_gate` 를 포함한 실행파일을 빌드한다.
  2. [공통 설치 안내](rust_runtime.md#양쪽-공통-명령)에 따라 일반 사용자 터미널에서 `"$probe" --install-permissions`로 각 경로를 대조한다.
  3. 검토를 마친 사람이 `"$probe" --install-permissions --apply`를 실행한다. 사용자 설정, managed와 space_gate를 확인한 뒤 새 세션을 연다.
  4. drift 자기검사: `bash skills/terraforming_node/scripts/harness_permission_probe.sh --permission-drift --workspace <W> --topology <t>`.
     wider·differs·no_staging·not_built 는 그 경로 fail-closed(exit 1)다. narrower·not_installed 는 경고와 설치 요청이다.
     managed 의 권한 규칙은 감지만 하고, `space_gate` 행은 빌드·hook 설치를 본다. 서브는 결과를 testlog 로 발행하고 메인은
     `fetch_sub_docs` 로 회수한다.
  5. 권한 카나리: `bootstrap_canary.sh --phase permissions` → `--verify-request/--verify-result` → testlog →
     `bootstrap_canary.sh --record-surface <검증 JSON> --evidence docs/testlog/<…>.md --provider <하네스>`.
     메인 `output/permission_surface_measured.json`(공통층 · 토폴로지 없음)이 갱신되고, 다음 렌더가 Agent_Card 권한면 확장
     (`urn:easy-vllm:ext:permission-surface:v1`)의 역량을 unknown → available/unavailable 로 바꾼다. 브랜치를 바꿔도 실측은 유지된다.
  6. 권한면이 바뀐 뒤의 위임은 새 native 세션으로 시작한다(resume ✗).
- **런타임 조작**(사람 설치 0). 등록·칸 조정·해제는 메인 `space_ledger.sh` → 렌더 → 오버레이 배달로 끝난다. 브랜치 전환은
  메인이 A2A 로 지시하고 서브가 체크아웃한다. 둘 다 설치 파일을 바꾸지 않으며 drift 는 match 를 유지한다.
- **메인 권한면**. 초기 설치와 재배포 모두 `space_ledger.sh --render-main-staging`으로 원장을 반영하고
  [공통 설치 안내](rust_runtime.md#양쪽-공통-명령)로 Claude, Codex와 agy를 대조·설치한 뒤 새 세션에서 검증한다.
- **설치 전**. 카드 역량은 unknown(설치 회수물 없음)이다. relay 는 그 역량이 필요한 지시만 적격 필터로 배제하고
  (`capability_exclusions` · exit 3 · 러너 회전 ✗) 나머지 위임은 연다. 새 게이트·노드 전체 차단은 없다. 캠페인
  init·close 출력은 unknown 역량과 미해결 설치 요청 id 를 적고, resume-brief 는 `역량별 제외 N건` 을 센다.
- **해제**. 원장 항목을 지우고(`space_ledger.sh --remove`) 렌더·배달한다. 재설치는 없다. scratch 는 사람이 지운다. 해제는
  캠페인 종결 조건이 아니다.

## 실패와 사람 수행 request

설정 로딩·managed 거부·인증·호스트 결손은 실제 원인과 실행 증거로 보고한다.
표준 Codex 설치는 bwrap/AppArmor sudo 설치를 지시하지 않는다. 별도 호스트 변경이 실제 필요하면
원인·대상·영향·검증·회수물을 갖춘 새로운 request를 발행한다.

공식 계약: [Codex permissions](https://learn.chatgpt.com/docs/permissions).

## 호출자 평면에서 메인 하네스가 위임을 실행할 권한 (2026-11-02 · plan_26110216)

헌장 불변식("A2A 위임 권한은 두 평면")의 *어떻게*다. 위 절들은 **워커 평면**(서브 하네스가 무엇을 하는가)을
설치한다. 이 절은 **호출자 평면**(메인 하네스가 `relay.sh` 를 사람 대행 없이 실행할 수 있는가)을 설치한다.
두 평면이 갈라지면 위임 정책은 "에이전트 자율"인데 실행은 매번 사람 손을 탄다(2026-11-01·11-02 실측:
Claude Code auto mode 분류기가 `--permission-profile :danger-full-access` 를 단 relay 를 `Create Unsafe Agents` 로 거부).

| 메인 하네스 | 설치물(추적) | 내용 | 설치 실행자 |
|---|---|---|---|
| Claude Code | `.claude/settings.json` `permissions.allow` | 위임 진입점(relay · 서브 문서 회수)에만 한정한 규칙. 문자열 정본 = `bootstrap_canary.sh` `CALLER_PLANE_RULES` | **사람** |
| Codex | `.codex/config.toml`(위 §Codex 설치) | `:danger-full-access` · `approval_policy = "never"` 로 이미 충족된다 | 사람(기존 절차) |

- **사람이 설치한다.** 에이전트가 자기 호출자 권한 파일을 쓰는 것은 Claude Code 가 `Self-Modification` 으로 거부하며,
  그 거부는 정상 차단이다(workflow.md §막힘 3분류). 에이전트는 내용·명령을 제시하고 설치 결과를 판정한다.
- **넓은 규칙을 쓰지 않는다.** `Bash(python3 *)` 같은 인터프리터 전체 허용은 auto mode 가 무시한다(2026-11-01 관측).
  위임 진입점 경로로 좁혀야 규칙이 살아남고, 그 밖의 python 실행은 여전히 판정을 받는다.
- **권한 값을 호출 인자로 다시 적지 않는다.** 워커 평면 값은 relay 가 설치값에서 파생한다(§설치와 검증 4).
  위험 리터럴이 명령줄에 보이지 않으므로 호출자 분류기의 오판 표면도 줄어든다.
- 사용자별·운영자별 추가 허용은 비추적 `settings.local.json` 에 둔다. 추적 파일에는 프로젝트 상대 경로만 쓴다(PII 4종).
- **정적 전제**: `bash skills/terraforming_node/scripts/bootstrap_canary.sh --phase caller`, 추적 여부와 누락 규칙을 낸다(exit 0 = 충족 · 4 = 사람 설치 필요).
- **검증**: 새 세션(auto mode)에서 에이전트가 권한 인자 없는 relay 위임을 직접 실행하고 거부 0 으로 서브 회신을 받는다.
  거부되면 그 출처(분류기·규칙·managed)와 원문을 기록하고 사람에게 올린다. 이 검증은 실제 위임 1회로 하며 별도 ready flag 를 만들지 않는다.

## Antigravity CLI 설치와 검증

`agy`는 저장소의 설정 파일을 자동으로 읽지 않지만 저장소의 훅 `.agents/hooks.json`은 읽는다. 훅의 `space_gate`는 외부 공간 판정 뒤에 `.agents/agy-settings.local.json`을 직접 읽어 같은 규칙을 적용한다. 거부 규칙에 걸리면 `deny`, 아니면 `auto_approve`를 낸다. 그래서 옵션 없이 `agy`만 입력한 세션도 `--settings`로 시작한 세션과 같은 권한으로 동작한다. 정책 파일이 없거나 읽을 수 없거나 해석하지 못하는 규칙이 있으면 승인하지 않고 agy의 승인 창에 맡긴다.

`--settings`는 권한 외의 키(모드, 샌드박스)까지 고정할 때 쓴다. `bash scripts/e2e.sh agy`와 비대화 위임은 계속 `--settings .agents/agy-settings.local.json`을 준다. 터미널 샌드박스를 쓸 수 있는 호스트에서 옵션 없는 `agy`는 auto 모드로 시작하고, 이 모드의 위험 검토는 훅이 넘지 못하므로 그런 호스트에서는 `bash scripts/e2e.sh agy`를 쓴다.

agy의 명령 거부는 같은 노드의 Codex 규칙과 같다. 메인은 `.codex/rules/main.rules`, 서브는 `sub_node/codex.sub.rules`가 기준이고 `space_ledger_cli`의 시험이 두 목록을 대조한다. 한쪽을 바꾸면 다른 쪽도 바꾼다.

초기 클론의 `scripts/init_harness.sh`는 두 파일을 모두 만든다. `scripts/init_harness.sh`와 테라포밍 스테이징 정본(`sub_node/agy-settings.template.json`)은 모두 `agentMode: "accept-edits"`, `toolPermission: "always-proceed"`, `enableTerminalSandbox: false`, `allowNonWorkspaceAccess: true`, `artifactReviewPolicy: "always-proceed"` 및 `permissions.deny`(`permissions.ask` 없음)를 동일 스키마로 생성한다.

메인에서는 `space_ledger.sh --render-main-staging`이 `permission_staging/main/`에 Claude 설정과 AGY 파일(서브 전용 명령 거부를 빼고 현재 UID 홈 하네스 경로 보호를 더한다)을 생성하고 Git HEAD의 Codex 설정과 규칙을 복사한다. 서브에서는 메인이 렌더한 `permission_staging/<topology>/`를 사용한다. 사람이 기존 설정과 차이를 검토한 뒤 스테이징의 `agy/agy-settings.local.json`과 `agy/hooks.json`을 각각 `.agents/agy-settings.local.json`과 `.agents/hooks.json`에 설치한다. 기존 훅을 임의로 덮어쓰지 않는다. 두 파일을 대조하고 설치한 훅에서 `space_gate`가 실행되는지 확인한다.

`harness_permission_probe.sh --permission-drift --workspace "$PWD" --topology main`으로 메인을 검사한다. 서브에서는 `main`을 현재 토폴로지로 바꾼다. 미설치 파일은 종료 코드가 0이어도 설치 요청으로 남긴다.

AGY 카나리는 `--provider agy --model gemini-4-neon-medium --timeout-seconds <S> --budget-source "<근거>"`를 사용한다. `print_timeout` 이후에는 이전 요청과 대상이 일치하고 확인된 대화 ID가 있을 때만 같은 세션에서 재개한다. 도구 권한 거부는 실행 결과와 따로 확인한다.
