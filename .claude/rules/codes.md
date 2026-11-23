# codes.md — 종료 코드·판정·상태값의 뜻 (지침)

> 정본 표는 `.claude/rules/codes.tsv`, 사유 코드 계열 표는 `.claude/rules/reason_families.tsv`다(사용자 결정 h30 · 답 h32).
> 검사기는 `code_table_scan`(crate `.claude/rust/py-boundary-guard`, 런처 `.claude/policies/runtime/code_table_scan.sh`)이고
> `verify_distribution`이 `check --repo .`과 `--self-test`를 돌린다.

## 1. 표가 유일한 정본이다

- 종료 코드 숫자와 판정·상태 낱말의 뜻은 `codes.tsv`에만 적는다. 다른 문서는 뜻을 적지 않고 표를 가리킨다.
  `types.md` 3절과 `consumers.md` 「종료 코드」는 표시 줄 하나만 남기고, 검사기가 그 줄이 있는지 본다.
- 새 코드·새 값은 표를 먼저 따른다. 표에 없는 값을 내면 검사가 실패한다. 표를 만드는 생성기는 두지 않는다.
- 열(이 순서): `scope kind field value meaning status owner_cell evidence approval_ref`. 키 = scope+kind+field+value이고 유일하다.
  빈 칸은 `-`로 쓴다. 판정·상태 행은 kind 가 달라도 scope+field+value 가 겹치면 안 된다.
- `kind`: `exit`(종료 코드) · `verdict`(판정: verdict·*_verdict·result·outcome·cell_outcome) · `status`(상태: 그 밖의 키).
- `scope`(exit): `global` · `exec`(field = 실행파일) · `library`(field = 실행파일 여럿이 함께 쓰는 소스의 이름) ·
  `predicate`(0 = 참, 1 = 거짓을 내는 술어 실행파일) · `launcher`(런처 공통 형식 — 기록용 행, 대조에 쓰지 않는다).
- `scope`(verdict/status): 값이 묶이는 소유자다. `.claude/rust/<crate>/…`·`.claude/skills/<skill>/…`는 그 이름,
  그 밖의 `.claude/<평면>/…`은 평면 이름, 나머지는 최상위 디렉터리 이름이다. 추적 `*.schema.json`의 enum 은
  `schema:<경로>`이고 field 는 속성 이름이다(같은 이름의 속성은 한 닫힌 집합으로 모인다).
- 승인 ref 형식은 `evs-rust-261122:h<N>`이다. 검사기는 형식만 보고, 원장에 실제로 있는지는 캠페인 검토와 gate 가 본다.

## 2. 상태 셋과 행 다루기

| status | 뜻 | 검사기 |
|---|---|---|
| `fixed` | 정본 값 | 통과 |
| `clash-pending` | 이미 부딪치는 값. 담당 cell 이 고칠 때까지 둔다 | 통과(gate 가 허용). 담당 cell 필수 |
| `retired` | 옛 철자·옛 값 | 코드에 남아 있으면 실패 |

- 넣기: 새 값은 `fixed` 행으로 넣는다. 새 `clash-pending` 행은 승인 ref 가 있어야 한다. `clash-pending` 수는 줄기만 한다.
- 고치기: 담당 cell 이 코드를 바꾸면 옛 행을 `retired`로, 새 정본 행을 `fixed`로 둔다. 셸 비교·스키마·픽스처를 같은 cell 에서 고친다.
  바꾸기 전에 소비자의 비교 방식(정확 일치·대소문자 무시·앞부분 비교)을 확인한다.
- 지우기: 코드에서 사라진 값의 행은 그 캠페인의 삭제 승인 절차를 거쳐 지운다. 그 전에는 `retired`로 둔다.
- 메인↔서브를 넘는 낱말(A2A 와이어 형식의 값)은 노드 동기화 cell(x1) 때 함께 바꾼다. 그 전의 두 철자는 `clash-pending`이고
  `owner_cell`은 `x1-sync-common`이며 `evidence`에 `consumers.md「A2A 와이어 형식」<통로>` 또는 `task-report.schema.json`을 적는다.
  양쪽 철자를 다 받는 임시 장치는 두지 않는다.
- 기록: 이미 쌓인 기록(receipt·로그·위키)은 옮기지 않는다. 기록에 남아 다시 읽히는 낱말(lite 인증서·hint 태그 페이로드·
  `resolved.json`)은 바꾸고, 옛 기록은 거부된다(임시 장치 없음). 그 기록은 그것을 만드는 E2E 단계에서 새로 만든다(h32 R1).
- 동결 골든은 다시 녹화하지 않는다. 뜻이 바뀌어 깨지는 골든은 퇴역 후보로 올리고 계약 시험으로 대체한다.

## 3. 종료 코드

- 전역: 0 통과 · 1 검사·실행 실패(위반·환경 전제가 깨진 적용 실패 포함) · 2 사용법·입력 오류 · 126 실행 불가 ·
  127 실행파일 없음 · 128+N 신호 · 101 panic(계약 코드가 아니고 결함). 3 이상은 실행파일별 행이다.
- 런처가 실행파일 없음·실행 불가를 알리면 127·126 이다(E1). 지금의 "ELF 없음 → 2" 공통 형식은 `launcher` 행과
  해당 `exec` 행에 `clash-pending`으로 둔다.
- 3 이상의 값을 1과 같은 뜻으로 쓰면 1로 접는다(E2). 담당 cell 이 접으면 그 행은 `retired`가 되고, 접지 않은 채
  `retired` 값을 내면 검사가 실패한다. 전역 값(0·1·2·126·127·128+N)에 붙인 `exec` 행은 그 실행파일의 뜻 메모라서,
  `retired`가 되어도 전역 행이 그 값을 덮는다.
- 판정 결과를 1로 내는 것은 1의 뜻에 든다(E3 `judge_version_delta` IMPACT). 0/1 을 참/거짓으로 내는 실행파일은
  `predicate` 행으로 둔다(E4).
구현 규칙(옛 `types.md` 3절에서 옮김):
- `main`은 `std::process::ExitCode`를 돌려주고 종료 코드는 `u8` 범위의 값으로만 만든다. `SystemExit` 흉내(`& 0xff` 대
  `i32::try_from`의 갈림)는 두지 않는다. `u8::try_from(status).unwrap_or(1)` 꼴은 범위 밖·음수 코드를 1로 접는다.
  실행파일마다 실제로 쓰는 코드 집합은 이 표에 적고 계약 시험이 고정한다.
- 여러 실패가 겹칠 때 어느 코드를 내는지(우선순위)는 실행파일별 고정 표면이다. 지금 코드의 검사 순서를 그대로 옮기고,
  순서를 바꿔 소비자가 구분하는 코드가 달라지면 `surface-change`다.
- 자식이 신호로 끝난 것의 표기는 실행파일마다 다르다(Python `returncode` 음수 흉내, `128+N`, 문구 — 검토 T-N1). 소비자가 기계로
  읽는 자리만 L1 이며 `ExitStatusExt::signal()`로 받아 그 실행파일의 지금 표기로 낸다. 소비자가 없으면 L3 이다.
- panic(101)은 소비자에게 "정하지 못함"으로 읽힌다. 입력에서 닿는 panic(`unwrap`, 범위 밖 첨자)은 결함이며 입력 오류(2)로 바꾼다.
- stdout 이 닫힌 파이프(EPIPE)면 `println!`이 panic 한다. 셸 소비자가 `| head`·`| sed … | head -1`로 읽는 실행파일(`consumers.tsv`
  `invocation`)은 쓰기 오류를 받아 조용히 끝내고, 쓰기가 성공했다면 냈을 정상 코드를 낸다(판정은 출력 전에 끝난다). 출력하면서
  판정하는 실행파일은 끊긴 때까지의 판정 코드다. Python 판의 BrokenPipeError 동작은 보존 대상이 아니다(L3).
- 오류 값은 크레이트마다 `enum`(+ `std::error::Error`·`Display`)으로 둔다. 문구는 L3 이고, 소비자가 기계로 읽는 분류
  (reason code, `CODE: …` 접두)는 L1 이다. `agent_runtime_support::failure::Failure { class, message }`의 `class`가 기계로 쓰이는 자리는
  열거형 이름을 L1 로 남기고 나머지는 크레이트 오류 타입으로 옮긴다.
- Python Traceback 흉내는 없앤다. tripwire·소비자가 그 줄을 읽는 자리가 있으면 `consumers.md`가 L1 로 적는다. manifest_contract 골든의
  Traceback 행(Python 충돌, 종료 1)은 `types.md` 5절 처분을 따른다.
- 자식 코드 전달·변수 꼴(`exit "$rc"`, `ExitCode::from(code)`, `Ok(n)`)은 값을 판정하지 않는다. 대신 파일별 개수를
  허용 목록 `exit-dynamic` 행으로 센다.

## 4. 판정·상태값

- 잡는 키(닫힌 목록): `verdict status state result outcome lite_verdict inference_verdict cell_outcome budget_outcome
  end_reason control_status sweep_status lite_raw_status authorization_state ingest_status declared_state rubric_authority
  cell_grade benchmark_mode grade`. 목록을 늘리면 그 키의 값 행을 같은 커밋에 넣는다.
- 값은 공백이 없는 한 토큰이다. 공백이 든 값(산문), `{`·`}`·`$`·`%`·`<`·`>`가 든 값(틀), `-`·`/`로 시작하는 값(플래그·경로)은 보지 않는다.
- 한 필드(scope+field) 안에 대소문자만 다른 `fixed` 값이 둘 이상이면 실패한다. `clash-pending` 행은 gate 가 허용하는
  옛 철자라 이 규칙에서 뺀다 — 그래서 옛 철자를 `clash-pending`으로 두고 정본 철자를 `fixed`로 먼저 넣어 둘 수 있다.
- `retired` 값이 JSON 값으로 남으면 실패하고, 같은 소유자의 셸 `case` 패턴·`grep` 인자에 남아도 실패한다
  (그 소유자의 다른 필드에서 그 철자가 `retired`가 아니면 셸 패턴 대조는 하지 않는다).
- 음성 시험 입력·동결 캡처의 대소문자 변종(W14)은 표 행이 아니라 허용 목록의 제외 행이다(`value:<key>=<value>` 또는 `value-exclude`).

## 5. 검사기가 잡는 꼴과 보지 않는 꼴

잡는 꼴:
- 셸: 명령 위치의 `exit N`(따옴표·주석·here-document 본문 밖). 다른 인자는 동적이다.
- Rust(토큰): `process::exit(N)`, `ExitCode::from(N)`, `ExitCode::SUCCESS`/`FAILURE`, 정수형 `const`/`static` `EXIT_*` = 정수.
- TypeScript: `process.exit(N)`, `process.exitCode = N`, `const EXIT_* = N`.
- 값: 한 줄 안의 `"key": "value"`(따옴표가 이스케이프돼도 — JSON·`json!`·raw 문자열·here-document), Rust·TypeScript 의
  `("key", "value")`·`("key", f("value"))`, TypeScript 의 `key: "value"`, 추적 `*.schema.json`의 `enum`·`const`.
- 표 형식(상태 셋 밖·키 중복·담당 cell 없는 `clash-pending`·x1 근거 위치 없음·ref 형식), 문서 표시 줄,
  `consumers.tsv` `reads`의 `exit:` 식.

보지 않음(개수는 3330d7de 기준 대략값):
- 반환값으로 나가는 종료 코드(`Ok(n)`·`return n`·`Fail(n, …)` 약 200곳), hint `fail_exit(.., n)`, 원격 ssh·here-document·Rust 문자열
  안의 `exit N`(약 560곳). 소비자가 구분하는 값은 표에 손으로 적어 둔다.
- const 배열·상수의 맨 문자열(닫힌 집합 정의 약 40곳), match 라벨·변수를 거쳐 키에 묶이는 생산(수십 곳),
  serde 없는 구조체 필드 초기화(`Res { budget_outcome: … }`), rename 없는 enum(약 16개, serde derive 0개).
- `format!`·`println!` 안의 판정 낱말(Rust 약 430곳), 셸 `echo`·`printf`(약 320곳), 셸 위치 인자로 JSON 값이 되는 꼴
  (`multinode_serve_smoke.sh`의 serve-proof, 캠페인 단계 state).
- JSON 이 아닌 키-값 표면: 인증서 flat YAML(`verdict: PASS`)과 bench_report `## 판정` 표. 이 자리의 낱말도 표의 뜻을 따르지만
  검사기가 대조하지 않는다.

## 6. 래칫(허용 목록과 기준선)

- 허용 목록 `.claude/rust/py-boundary-guard/code_table_allowlist.tsv`: `path form count reason`. 꼴은 `exit-dynamic` ·
  `exit-exclude`(시험·픽스처·빌드의 종료 지점 전부, 디렉터리 `…/` 가능) · `value-exclude`(동결 기록·픽스처의 키-값 전부) ·
  `value:<key>=<value>`(그 파일의 음성 입력·오탐 한 가지).
- 개수는 정확해야 한다. 작업 트리가 더 많으면 `ALLOW-OVER`, 더 적거나 0(파일이 지워지거나 이름이 바뀜)이면 `ALLOW-STALE`이다.
- 기준점은 커밋된 표와 허용 목록(`git show HEAD:<경로>`)이다. 기준점보다 늘었거나 새로 생긴 허용 목록 행은 reason 에,
  새 `clash-pending` 행은 `approval_ref`에 승인 ref 가 있어야 한다. 줄이는 것은 ref 없이 커밋한다. HEAD 에 파일이 없으면 기준점은 빈 표다.
  `--self-test`는 git 없이 심은 기준점으로 같은 규칙을 시험한다.
- 실행파일 대응 `code_table_exec_map.tsv`: 셸·TypeScript 는 파일 이름, Cargo `[[bin]]` 루트는 bin 이름이 실행파일이고, 그 밖의
  소스는 이 표에 적는다. 실행파일 대응이 우선이며 여럿에 대응할 때만 `library:<이름>`을 쓴다. 대응이 없는 파일의 리터럴 종료
  지점은 `EXIT-UNMAPPED`, 판정되는 리터럴이 없는 대응 행은 `MAP-STALE`이다.
- `consumers.tsv`의 `exit:` 식은 `exit:` 뒤 쉼표·공백 앞까지이고 `/`·`|`로 나뉜다. 숫자는 그 bin 의 `exec`·`predicate` 행이나 전역 행으로,
  `EXIT_*` 이름은 그 bin 으로 나가는 상수로 풀려야 한다. 낱말은 넷뿐이다: `nonzero`(0 이 아닌 모든 값) · `other`(앞에 적지 않은 값) ·
  `ignored`(소비자가 종료 코드를 읽지 않음) · `passthrough`(소비자가 받은 코드를 그대로 낸다).
- 이 검사기 자신의 종료 코드: 0 통과 · 1 발견(또는 `--self-test` 불일치) · 2 사용법·입력 오류. 런처는 실행파일 없음 127 · 실행 불가 126.

## 7. 사유 코드 계열

대문자 사유 코드는 이름을 바꾸지 않는다. `reason_families.tsv`(`family example_codes count emitted_as status conflict`)가 계열마다
상태(`deny`·`info`·`fail`·`input-error`·`mixed`·`undetermined`)를 적고, 한 계열에 뜻이 섞이면 `conflict` 열에 적는다.
