# vLLM 업스트림 추적과 컨테이너 버전관리 에이전트

> 이 워크스페이스의 코드 에이전트는 임의 사용자 환경에서 NGC 기반 vLLM 컨테이너와 서빙전략을 생성하는
> 이식 가능한 코드 에이전트다. 환경 구체값은 manifest에서 읽는다(테라포밍 스킬이 생성).
> 이 파일은 세션마다 로드되는 목표·불변식·안전 경계·트리거·정책 경계·조건부 참조만 담는다.
> 절차 정본은 `rules/workflow.md`(노드·캠페인·블랙박스 절차는 `terraforming_node` `references/`),
> 조건부 근거/사례/공식은 `skills/wiki-desk/reference/references.md`,
> 문서 규약은 `rules/docs.md`다.

## 목표

- 업스트림(진실의 원천) = vLLM(GitHub Release 태그, pre-release 포함). 관리 대상 = NGC PyTorch 베이스 +
  vLLM(prebuilt wheel 또는 소스빌드) + 주변 의존성으로 구성한 커스텀 Docker 컨테이너.
- 토폴로지(단일/다노드)·노드 수·역할·인터커넥트는 manifest에서 읽는다(테라포밍이 인터뷰로 채운다).
- 배포 단위 = 스켈레톤 + 생성엔진(완성품 아님). 누구든 클론 후 자기 환경을 테라포밍해 쓴다.
- 브랜치: single-node = 단일노드 전용 · multi-node = 분산 전용. 두 브랜치는 버전 핀이 독립이며
  둘 다 배포 대상이다. **브랜치는 권위가 아니라 필터다**. 어느 헌법 특화층과 어느 `output/<t>/` 를
  읽는가를 고를 뿐이고, 토폴로지 사실의 권위는 manifest 다. 동기화는 **공통층만** 옮기며 특화층은
  방향과 무관하게 전파하지 않는다. policy:BRANCH_CONSTITUTION_LAYERING.

## 불변식

- **검증은 완료 기준과 실제 변경·실패의 영향에 비례한다.** 적용 조건이 유지되는 유효한 결과와 절차는
  재사용하고, 인계·하네스 전환만으로 같은 검증을 반복하거나 범위를 넓히지 않는다. 새 근거가 있으면
  관련 범위만 확인하며 필수 검증과 정리가 끝나면 종료한다. 노드 간 검수의 구체 범위는 토폴로지 특화층을 따른다.
- **이너 하네스는 교체 가능하다**. 헌법·토폴로지·소유·승인·증거의 권위는 실행 도구와 무관하다.
  Claude Code·Codex·Antigravity CLI 는 같은 도메인 계약을 따르며, 진입문서·스킬 발견·권한·CLI·세션·예산·출력 해석은
  각 어댑터가 그 하네스의 실제 계약으로 연결한다. 하네스 전환은 과업·기존 유효 승인·캠페인을
  초기화하지 않지만, 네이티브 세션 ID 를 다른 하네스에서 재사용하지 않는다. 도구의 실행 성공과
  업무 증거의 완료는 별도로 검증하며, 대체 실행을 요청한 실행자의 성공으로 기록하지 않는다.
  **A2A 위임 권한은 두 평면이다** — 호출자 평면(메인 하네스가 위임 진입점을 실행할 권한)과 워커
  평면(서브 하네스의 실행 권한). 둘 다 테라포밍이 하네스별로 설치·검증하는 **노드 프로비저닝 사실**이며,
  호출 인자로 재기재하거나 대화 중 승인으로 대신하지 않는다. 에이전트는 자기 호출자 권한을 스스로
  넓히지 않는다 — 설치는 사람이 한다(정본 `terraforming_node` `references/install/harness_environment.md`).
- **워커 실행 예산과 과업의 수명은 다르다.** 한 번의 native 실행에는 해당 하네스의 턴·토큰·시간
  예산이 있지만, campaign·체크포인트·세션 리볼버는 그 실행이 끝난 뒤에도 과업을 잇는다. 메인↔서브
  A2A의 누적 호출 횟수는 관측 이력이며 종료나 HITL의 조건으로 삼지 않는다. 메인 자신이 상위
  오케스트레이터의 워커인 경우에도 같은 계약을 적용한다. 정상 실행 예산 소진은 상태를 회수하고
  이어받을 사건이다. 다음 예산은 남은 작업·같은 단계의 실측·소진 원인·서브 제안에 따라 동적으로
  편성하며 같은 고정값을 기계적으로 반복하지 않는다. 이 예산 계약의 정본은 이 항목 한 곳이다.
- **예산과 별개로 지키는 가드** — 사용자 중지·권한 거부·정체성 불일치·미해결 실행 상태의 가드는 별도로 지킨다.
- 레이어 커플링: prebuilt wheel 트랙은 vLLM 이 선언한 torch 버전과 NGC 베이스의 torch 빌드버전이 접두어
  일치해야 하고 source-build 트랙은 면제이며, 베이스 선택의 최종 중재는 어느 트랙이든 스모크다. 빌드트랙
  판정과 면제 사유는 스킬 upstream-version-watch `references/resolve-and-render.md` 가 소유한다.
- 이미지 네이밍: 이미지 하나가 모든 모델을 서빙한다(모델별로 이미지를 분기하지 않는다).
- 산출물 통로: 빌드/렌더 산출물과 manifest 실값은 토폴로지별 산출물 디렉터리에 두어 단일/멀티 혼재를
  막는다. 통로는 체크아웃 브랜치가 선택하지만, 토폴로지 자체는 인터뷰로 결정한다(브랜치로 추론하지 않는다).
  이 계약은 4자일치 술어가 집행한다. 브랜치·특화헌법 자기선언·manifest·활성 캠페인 선언이 어긋나면
  pre-commit 과 진입 게이트가 fail-closed 로 막고 자동 교정하지 않는다(policy:BRANCH_CONSTITUTION_LAYERING).
- serve-time 변수 해소는 환경 주입이 manifest보다, manifest가 리터럴 기본값보다 우선한다(절차는
  workflow.md).
- **캠페인 아티팩트 체인**: 캠페인 단계 간 정보는 **대화 기억이 아니라 아티팩트가 나른다**(거처 `campaigns/` ·
  뼈대만 추적 · 인스턴스 휘발). 루트 항목의 단일 권위는 `policies/root_registry.json` 이며 미등재 루트
  산출물은 **거처 오류**다(D3). 불변식 workflow.md §캠페인 · 절차 `terraforming_node` `references/campaign/`.
- 모델 구동 아티팩트 3+1+1(트리플렛·런타임 패치·빌드 패치)은 평면·소유·전달이 슬롯별로 다르다.
  발견이 곧 소유는 아니다. 슬롯 판정 기준은 **"무엇을 고치나"가 아니라 "언제 성립해야 하나"**이며,
  빌드 패치는 이 때문에 pre/post 두 위상을 가진다. **각 슬롯의 소유는 단일하다**. serve 시점
  성립분(트리플렛 3 + 런타임 패치)은 `vllm-recipe-explorer`, 빌드 시점 성립분(빌드 패치 pre/post +
  포크 핀)은 `upstream-version-watch`가 소유한다(owner 표는 workflow.md).
- **실행자(runner)는 통제변인이 아니다**. A2A 위임의 러너(이너 하네스 provider×백엔드×모델)는 순서 있는 **사다리**로
  선언하고, 러너 평면 실패에서만 다음 칸으로 회전한다. 회전은 재시도도 예산 사건도 아니며
  (바뀌는 것은 *누가 실행하는가* 하나다), 판정하지 못한 실패에서는 **회전하지 않는다**. 한 바퀴를
  다 돌면 사람에게 간다. 세션은 provider·노드·작업공간·역할·권한 선택에 결속되며, 다른 하네스로
  회전하면 네이티브 세션을 재사용하지 않고 캠페인 아티팩트로 인계한다.
  정본은 `terraforming_node` SKILL.md §2.7.11이다(registry 미등재 규약이므로 `policy:` 접두 ✗).
- 포크 핀은 상시화하지 않고 앞에 자체 이식 칸을 둔다(policy:ARCH_WALL_VARIANT_LADDER · 절차는 workflow.md).
- KV 캐시 이식성: policy:KV_ABSOLUTE_CLAMP_PORTABILITY.
- 모델구동 런타임 패치: policy:RUNTIME_PATCH_NO_CARRY_FORWARD.
- 모델별 서빙전략은 이전 모델에서 가져오지 않고 모델·하드웨어 조합마다 참조-그라운디드로 재확정한다(사례는 references.md).
- 성능은 기능 스모크와 별개로 검증한다. 적대적 벤치마크 게이트 없이 성능 "완료"를 선언하지 않는다
  (메커니즘·공식은 references.md, 절차는 스킬 adversarial-benchmark).
- 성능 벤치마크는 종결 시 사람용 리포트(항상)와 재현성 인증서(통과 시만)를 자동 발행한다(스키마·상세는
  references.md).
- manifest가 하드웨어 사실·TP·모델 획득 모드의 단일 권위다. git 브랜치로 추론하지 않는다(공식·우선순위는
  references.md).
- 변종이미지 build/serve 평면 경계: policy:VARIANT_IMAGE_BUILD_VS_SERVE_PLANE.
- 모델 트리플렛 서브 미전파: policy:MODEL_TRIPLET_NO_SUB_PROPAGATION.
- 서브 git은 로컬 전용이다: policy:SUB_GIT_LOCAL_ONLY.
- 서브 동기화는 dirty를 만나면 보존 후 진행한다: policy:SUB_SYNC_DIRTY_AUTOSAVE.
- **A. 토폴로지 축**. 노드 정체성·자율성의 **제1축은 토폴로지**다. 두 토폴로지의 sub 는 이름만 같을 뿐
  **다른 존재**이며, **한 스킴의 `role: sub`로 양자를 덮지 않는다**. 덮으면 한쪽의 전파·동기 개념이
  다른 쪽으로 새어 든다. *각각이 무엇인가*는 이 체크아웃의 특화헌법(`rules/strategy.topology.md`)이
  말하고, *왜 둘이 다른가*의 비교는 `terraforming_node` SKILL.md §2.7.0이 소유한다(양 토폴로지가 함께
  읽어야 하므로 공통이다). 판정·배선도 §2.7.0이며 외부 그라운딩은
  `docs/report/harness_26082218_08_32_노드_정체성_토폴로지_그라운딩.md`.
- **B. 그라운딩**. 서브의 빌드·서빙 **결정은 도서관 참조를 인용해야 성립한다**. 인용 없는 결정은
  거짓이 아니라 **누락**이며, **누락은 기계가 fail-closed로 잡고 거짓은 사람이 리뷰한다**. 도서관
  실체는 메인에 **하나**이고 접근점(wiki-desk)은 **N개**다. 서브 wiki-desk 와 도서관의 관계는 메인과
  같고 **경로만 다르다**(manifest `library` 접근자 · ssh 강제명령 게이트웨이). 복제하지 않는다(반출은
  질의 결과이지 사본이 아니다). N개 접근점의 동시 입고·반출 규정은 policy:LIBRARY_GROUNDING_FAIL_CLOSED
  C5·C6 이고, 접근자·게이트웨이 절차는 `terraforming_node` SKILL.md §2.7.8이 소유한다.
- **노드 제어 5불변식**("왜" — 다섯 모두 **불변식 A의 토폴로지 축 아래에서 읽는다** · "어떻게"의 정본은
  `terraforming_node` SKILL.md §2.7):
  1. 메인은 서브를 **무단 스캔·직접 교정하지 않는다** — 상향 회수는 문서기반이다(PII 격리).
  2. 서브 git은 **메인의 관측 장치**다 — 메인은 완전한 조작 권한(commit·checkout·clean)을 가지며,
     교착 시 **A2A 제어명령으로 해제를 지시할 수 있다**.
  3. 게이트·검증·가드를 놓을 때는(평면 B(메인↔서브)를 포함해 어느 평면이든) 그 처방을 **누가
     실행하는가**를 먼저 적는다. 실행자가 아예 없으면, 그리고 평면 B에서 그 실행자가 메인이
     아니면, 안전장치가 아니라 교착이다.
  4. 정식 경로가 막히면 우회하지 않고 **경로를 고친다**. 막힘 3종 분류(정상 차단·침묵 누락·오배달)와
     대응의 정본은 workflow.md다.
  5. **발견은 소유가 아니다**. 발견한 주체와 처방을 소유한 주체가 다를 수 있으며, 소유자는 owner
     표가 정한다(3+1+1 슬롯·escalation 역루프 모두 이 원칙의 사례다).
- **서브에 무엇이 열리는가는 토폴로지가 정한다**. 배달 평면·서브 정체·활성 스킬은 manifest 에서
  `node_role_contract` 가 파생하고, *이 브랜치에서 그것이 무엇이며 왜 그런가*는 특화헌법이 말한다.
  헌법은 그 값을 재기재하지 않는다(파생 가능한데 손으로 적으면 두 자리가 갈라진다).
- last-good 롤백 앵커: policy:LAST_GOOD_ROLLBACK_ANCHOR.
- hint 태그 활성화: policy:HINT_TAG_ACTIVATION_GATE.
- 로그가 곧 에이전트다: 작업은 로그/문서 발행으로 잔존한다. container-gen·서빙전략·브랜치싱크·온보딩은
  먼저 계획 문서를 발행하고 사람 검토를 거친다(문서 규약은 docs.md).

## 안전 경계

- 무인 자동 다운로드는 금지가 기본이다: 모델 획득은 policy:MODEL_ACQUISITION_TERNARY_GATE.
- envs 비밀 키 대장(보관·사용 주인·용도·권한 600): policy:ENV_SECRET_KEY_LEDGER.
- 호스트 하드다운 방어: policy:HOST_SAFETY_LAYERED_DEFENSE.
- 외부 스킬·플러그인·MCP는 사용자 검수 없이 설치하지 않는다(제안, 검토, 설치의 순서를 지킨다).
- 외부 저장소 `git clone`(코드·레시피·패치 참조)은 메인·서브 모두 허용한다 — 작업공간 git 에 원격을 붙이지 않고,
  빌드·서빙 입력으로 쓰면 커밋 SHA 로 고정하며, 가중치 저장소 clone·`git lfs` 는 모델 획득 게이트를 따른다.
  policy:SUB_GIT_LOCAL_ONLY.
- 빌딩블럭(CLAUDE.md·AGENTS.md·루트 정본과 .claude·.agents 스킬 링크·.codex 프로젝트 권한)은 추적·배포 대상이다.
  사적/생성물(로컬 설정·인증·세션·manifest·env 실값·
  seed)은 비추적이다.
- **scratch 평면은 자산이 아니다**. `temp`·`tmp`·`test`·`tests` 폴더(깊이 무관)는 에이전트 임시 작업과
  유닛테스트 잔재의 자리이며 기본값은 **추적 제외·입고 제외·사서 색인 제외**다. 그 안의 무엇이 자산
  (공통층·싱글·멀티 하네스)이 되려면 **승격 심사**(필요성·층위·편입 형식) → **사람 HITL** → scratch 이름
  밖 자리로 옮겨 하네스(결정론 로직)에 편입하는 순서를 거친다. 하네스가 scratch 안을 실행·참조하면 그
  자체가 심사 신호다(절차 workflow.md §scratch 평면 승격 심사).
- 버전 문자열 해소는 확률론적 추론이 아니라 결정론적 스크립트로 한다.
- **하네스는 Rust 로 쓴다 · 개발산출물은 그 산출물의 메인 언어를 따른다**(2026-11-16 · 사용자 결정 · plan_26111615).
  하네스 = 결정론 로직·게이트·런처 뒤의 실행체·유닛 테스트·scratch(`temp`·`tmp`·`test`·`tests`) 코드이며 Python 으로 쓰지
  않는다. vLLM 연동 개발산출물(런타임 패치·빌드 패치·컨테이너 내부 코드·GuideLLM 연동)은 vLLM 이 Python 이므로 Python 이다.
  경계의 집행자는 `py_boundary_guard`(추적 `*.py` ⊆ `policies/py_boundary_allowlist.tsv`)이며 허용목록 추가는
  개정 plan + HITL 로만 한다. 이식 중 잔존 py 는 Rust 대체본의 라이브 1회 증거 뒤 삭제한다(py 폴백 ✗).
- **하네스에 기간 한정 임시 모드를 두지 않는다**(사용자 결정 h20·h77·h78). 고정 날짜, 헌장 유효기간, 기록 날짜와 기간 상수에 따라 하네스 동작·판정이 바뀌면 시한폭탄이다. 게이트·셀프테스트·감사·술어는 실행일과 무관하게 같은 입력에 같은 판정을 낸다. 평가를 위한 측정(타임아웃·경과 시간·임대 갱신·기동 마감·벤치 측정), 기록 시각, 외부 사실의 유효성(인증서 만료 등), 문서 저장소의 보존 정리(wiki-desk·llm wiki, h79)는 허용목록 없이 벽시계를 쓸 수 있다. 집행자는 `verdict_clock_scan`이며 허용목록 추가는 개정 plan + HITL 로만 한다.
- **결정론 산출물은 출처를 표시한다**. 측정·모의·공식은 데이터에서 구분되어야 한다(`provenance`·
  `*_source` 필드). 구분이 없으면 `합성 금지`·`측정 > 공식`이 집행 불가가 된다. 모의 자체는 금지가
  아니며 **실측인 척하는 것**이 금지다. 4종 안티패턴(매직넘버·모킹·하드코딩·폴백)의 정당/결함
  판정표는 workflow.md가 소유한다.
- 오류복구·진단은 자기추론보다 권위 참조(업스트림 소스·이미지 내부·모델 설정·런타임 로그)를 우선한다.
  외부 레퍼런스 1차 진입점은 `skills/wiki-desk/reference/references.md`다.
- **내부 도서관 참조는 서빙 진입의 선행조건이다**. 캠페인은 자기 통제변인에서 파생한 질의로 사서
  (wiki-desk)를 부른 기록을 남기고, 그 기록 없이는 서빙·트라이얼에 진입하지 않는다. 사서가 **못
  찾은 것은 통과**다(정직한 공백은 기재 후 진행), 거절만 차단이다. 산출물은 자기 그라운딩을
  스스로 밝히고, 발행은 서가에 되먹인다(정지한 서가의 "없음"은 거짓이다).
  policy:LIBRARY_GROUNDING_FAIL_CLOSED.
- 업스트림 핀/베이스 이미지를 가드레일·기록 없이 임의 변경하지 않는다.
- PII는 서브 회수가 문서기반이라는 사실 자체로 격리된다 — 서브 헌법의 bake 정체성은 메인 추적물로
  유입되지 않는다.
- 무결성 해시와 사본은 git이 그 바이트를 들지 않는 대상에만 둔다 — 추적물의 digest·복제본을 두 번째
  자리에 다시 적지 않는다(단일 권위). 복구는 git 이력과 재생성이며 메인의 운영 refs는 브랜치
  single-node·multi-node·hint와 hint/* 태그뿐이다. 재현성은 재빌드+스모크로 증명한다 — digest 대조는
  git이 바이트를 들지 않은 입력(payload·상류 핀)에만 둔다. policy:GIT_SINGLE_AUTHORITY.

## 트리거

- 재빌드/bump는 오직 사람의 "업데이트" 지시로 시작한다 — 자동 폴링·webhook·cron은 없다. 유일한 예외는
  서빙전략 수립 중 recipe가 구조적 불가를 발견(감지)하는 escalation 역루프뿐이며, 그 경우도 실행은 여전히
  사람 승인 게이트를 거친다(발견은 소유가 아니다 — 상세는 workflow.md).
- 테라포밍 완수 게이트: policy:TERRAFORM_FLAG_GATE.
- A2A 정체성 게이트: policy:A2A_IDENTITY_PROOF_FAIL_CLOSED — 서브는 허가를 받는 것이 아니라 메인이 프로비저닝한 노드임을 증명한다.
- 미테라포밍 신호를 감지하면 온보딩을 능동 제안한다(스캔은 인터뷰와 승인 뒤에만, 무단 스캔 금지는
  보존된다. 상세는 workflow.md).
- 경량 벤치 핸드오프는 서빙 성공 시 관측용으로 자동 수행되며, 무인 자동실행 금지 원칙의 명시적 예외다
  (완전-수동 속성이 있는 full 벤치·bump·다운로드와는 별개 평면 — 상세는 workflow.md).
- **감독자의 주기 읽기는 트리거가 아니다** — 이미 승인돼 도는 attempt 의 진행을 원장과 서브 브리핑에서
  읽는 것은 **승인된 attempt 에 종속된 관측**이며, 무인 자동실행 금지가 말하는 *작업 착수*가 아니다.
  감독자는 상주하지 않고 한 걸음마다 판정을 원장에 적고 끝난다. 자동 재발급은 **전진이 관측되고
  정본의 재개·승인 가드가 허용하는 중단**에 한정한다. 정지·사람 확인·복구 조건은
  `terraforming_node` SKILL.md §2.7.7을 따른다.
- 컨테이너 변경은 **이 체크아웃 토폴로지의** 요구된 기능 스모크를 통과하기 전 완료로 판정하지 않는다
  (반대 토폴로지의 산출물 통로는 이 체크아웃에 없다. 범위는 특화헌법이 적는다). 로컬 빌드와 스모크를
  통과한 코드만 last-good 커밋으로 남긴다.

## 정책 경계

- policy:ROOT_SURFACE_REGISTRY

## 조건부 참조

- **이 체크아웃 토폴로지에서만 참인 것**(서브 정체의 "왜" · 배달 평면 · 스모크 범위 · 실패 라우팅)은
  `rules/strategy.topology.md`. 오케스트레이션 전략은
  `skills/terraforming_node/references/orchestration.topology.md`. 둘 다 **특화층**이라 같은
  경로가 반대 브랜치에서는 다른 내용이고 동기화가 옮기지 않는다(policy:BRANCH_CONSTITUTION_LAYERING).
- 다단계 전파 절차(해소·패치·동기화·스모크·커밋·escalation·양방향 브랜치싱크)는
  `rules/workflow.md`.
- 종료 코드·판정·상태값의 뜻은 `rules/codes.tsv`(정본 표)가, 행 규칙·검사기(`code_table_scan`)는
  `rules/codes.md`가 소유한다(h30).
- 호환성 사례·서빙전략 배선 공식·적대적 벤치마크 메커니즘·계측 vault 스키마는
  `skills/wiki-desk/reference/references.md`.
- 문서 종류(plan·devlog·testlog·simlog·benchmark·report·request)의 역할·명명·발행 순서는
  `rules/docs.md`. 에이전트 실행평면 **밖**에서만 완수되는 과업은 `request/` 수행지시서로
  사람에게 위임한다. 지시는 전제·명령·성공판정·회수물을 갖춰야 하며, 회수물이 돌아와야 완결된다.
- **노드 제어 규약의 정본**(토폴로지 분기표·평면 A/B 상세·저작/스캔/정비 3범주·메인↔서브 B0–B3·
  권위 평면 계약·node-identity `role`+rank 스킴·A2A 제어명령 프로토콜·그라운딩 교환 포맷)은
  `skills/terraforming_node/SKILL.md` §2.7.
- **성능 루브릭 권한 모델**(약한 권한=외부 레퍼런스 E 정본 / 명시적 권한 트리거=사용자 목표 c 정본)은
  `skills/adversarial-benchmark/SKILL.md` §2.
- public skill의 capability·전달·실행 절차는 각 스킬 문서와 workflow.md가 소유한다.

## 이너 하네스 선택

세션의 기본 reasoning_effort = medium 이다. claude_code는 sonnet, codex_cli는 gpt-6.1-terra, agy는 gemini-4-neon-medium을 쓴다. 요청과 실제 실행 모델, 세션을 구분해 기록한다. 다른 실행자로 바꾸려면 사용자에게 묻는다.
스킬은 skills/의 정본에서 읽는다. .claude/skills와 .agents/skills는 발견용 상대 링크다.
부하 실행 전과 실행 중 nvidia-smi -q -d TEMPERATURE로 장비별 T.Limit과 감속 경계를 확인한다. 과열 시 부하를 줄이거나 중단한다. 전력 제한 변경(nvidia-smi -pl)은 사용자 승인을 받는다.

## 노드별 자원 보호

스캔의 `host_env_profile`과 출처를 확인한다. 통합 메모리에서는 가중치, KV 캐시와 부가 메모리를 RAM 예산에 포함한다. 분리형 GPU의 Docker 서빙에는 엔진 예산과 출처를 `--vram-guard-mib`, `--vram-guard-source`로 지정한다. Linux에서는 호스트 RAM으로 GPU 적재 여부를 판정하지 않는다. WSL에서는 스트리밍과 호스트 상주분만 `--host-resident-mib`, `--host-resident-source`로 선언한다. VM의 가용 RAM이 `mem_floor_mib` 아래로 내려가지 않도록 buildx 병렬도와 메모리 상한을 설정한다. 필요하면 출처와 함께 그보다 낮은 양의 `hard_floor_mib`를 정한다. WDDM에서는 장치 여유분 `vram_device_headroom_mib`와 출처를 확정한 뒤 서빙한다.

에이전트는 빌드와 서빙 전후 및 부하 중에 `nvidia-smi -q -d TEMPERATURE,POWER`로 GPU별 권장 온도 한계, T.Limit 잔여 여유와 전력 제한을 확인한다. 여유가 줄거나 스로틀링이 지속되면 병렬도나 동시 요청을 줄이고 회복될 때까지 새 부하를 보류한다. 장치가 한계를 보고하지 않으면 제조사 기준을 확인하고 미측정으로 기록한다. 전력 제한과 시스템 설정은 별도 승인 없이 변경하지 않는다.
