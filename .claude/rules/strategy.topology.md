# strategy.topology.md — 싱글노드 브랜치 특화 헌법

**topology: single** · layer: topology · 경로 규약 `*.topology.md` · policy:BRANCH_CONSTITUTION_LAYERING

> 위 한 줄이 이 파일의 **자기선언 헤더**다 — 결정론 술어 `topology_parity.sh`(Rust) 가 이 바이트를 읽어
> 체크아웃 브랜치·`output/single/manifest.yaml`·활성 캠페인 선언과 대조한다(4자일치). frontmatter 에
> 두지 않는 이유: 인식되지 않는 frontmatter 키의 처분은 **문서화된 동작이 아니고**, 블록 HTML 주석은
> 컨텍스트 주입 전에 제거된다 — 그러면 *술어가 읽는 바이트*와 *에이전트가 읽는 컨텍스트*가 갈린다.
> 본문에 두면 둘이 같은 자리를 읽으므로 갈라질 수 없다.

> **이 파일은 특화층이다.** 같은 경로가 `multi-node` 브랜치에는 **다른 내용**으로 존재하며, 브랜치
> 동기화는 이것을 방향과 무관하게 **전파하지 않는다**. 공통층(`CLAUDE.md` ·
> `.claude/rules/{workflow,docs}.md`)이 먼저이고, 이 파일은 그 위에서 **이 토폴로지에서만 참인 것**만
> 말한다. 여기 없는 것: 절차(→ `workflow.md`) · 계약기가 파생하는 값(→ `node_role_contract.sh`) ·
> 두 토폴로지의 **비교**(→ `terraforming_node` SKILL.md §2.7.0 · 양쪽이 읽어야 하므로 공통이다).

## 이 브랜치가 무엇인가

`single-node` 는 **단일노드 전용 배포 라인**이다. 체크아웃은 두 가지를 고른다 — 읽을 헌법 특화층(이
파일)과 산출물 통로(`output/single/`). **토폴로지 사실의 권위는 여전히 `output/single/manifest.yaml`
이며 브랜치가 아니다**(공통층 불변식). 브랜치는 필터이고, 둘이 어긋나면 4자일치 술어가 막는다.

## 서브는 A2A 원격 에이전트다 — 그래서 동기가 필요 없다

싱글의 `sub` 는 **A2A 원격 에이전트**다: SSH public-key/known-host 관계가 endpoint를 인증하고,
서브가 자기 에이전트로 조립한 서브 manifest(`self_role: sub` · `terraforming.issued_by: sub`)가 role·HW 사실을 소유하고, 메인은 감독 대조로 확인해(`confirmed_by: main` + 확인 시각 · 서브가 자기 manifest 에 적는다) readiness 를 연다 — 메인이 서브 파일을 쓰지 않는다. `Agent_Card.json`은 unsigned capability/discovery metadata다. 서브는 자율적으로 처리하며 통신은 client↔server 다. `sub_mode`
는 `a2a-agent` 이고 sub↔sub 통신은 없다 — 각자 메인하고만 대화한다. **이 문단은 "왜"만 적는다** —
판정·배선의 정본은 `node_role_contract.sh`(manifest 파생)와 SKILL.md §2.7.0 이며, 파생값을 여기에
다시 적지 않는다.

- **버전 핀은 노드마다 독립이다.** 집단 연산에 참여하지 않으므로 ABI 커플링이 없고, 메인과 서브가
  같은 핀을 들 이유가 없다. 멀티가 요구하는 lockstep 정합은 여기 적용될 이유가 애초에 없다.
- **manifest 에 서브가 등록되면 A2A 에이전트 제어 확장기능이 열린다** — 얻는 것은 위임·관측이지
  배달 평면이 아니다. 서브 등록은 그 평면을 켜지 못한다.
- **서브는 자기 빌드킷을 자율 저작한다.** 메인은 서브의 빌드 산출물을 밀어 넣지 않는다.
- **서브도 자기 manifest 를 갖는다** — 서브 에이전트가 설치 뒤 자기 조립하고 메인이 감독 대조로 확인하며(`self_role: sub` ·
  Flag `issued_by: sub` · `confirmed_by: main`), `Agent_Card` 는 A2A 평면 계약이지 HW 사실의 자리가 아니다.

## 결과 인수

서브는 기존 workflow 안에서 자기 검증을 마치고 문서로 반환한다. 메인은 정상 결과를 인수해 자기
오케스트레이션·카탈로그 업무를 수행하며, 같은 일을 표본·전수로 다시 검증하지 않는다. 실제 문제가
드러나면 해당 항목의 설명·정정을 서브에 요청하고 수정된 결과를 인수한다.

반환 결과에서 실제 인계 문제가 드러난 경우에만 해당 토폴로지의 예외 처리 참조를 읽는다.
참조: [싱글 인계 예외](../policies/handoff_exception.topology.md).

## 배달 평면은 dormant · 오버레이만 열린다

- S2.5 의 **빌드킷 평면은 이 브랜치에서 dormant** 다(`node_role_contract` 의 `delivery_plane` 판정).
  대신 **에이전트 환경 오버레이**(헌법·comms·런타임 스킬·블랙박스·capability Card)는 배달된다 — 그것이
  확장기능의 내용이다. 절차 정본은 SKILL.md §2.7.5 다.
- 공통층의 "S2.5 배달분은 메인 S4 커밋 전까지 미검증 후보다" 문단은 **빌드킷 평면 이야기이므로 이
  브랜치에서는 성립하지 않는다**. 오버레이 배달에는 그 되돌림 규약이 적용되지 않는다.
- **이미지 save/load 전송은 영구 금지다**(공통층).

## 실패 라우팅 — 이 토폴로지 전용

단일노드에는 분산 런타임(NCCL·Ray) 실패 축이 없다. 공통층 `workflow.md` §실패 라우팅이 전부를 갖는다.

## 스모크의 범위

컨테이너 변경은 **이 브랜치 토폴로지의 기능 스모크**(TP=1 단일노드 서빙 · health 200 + 추론 1회)를
통과하기 전 완료로 판정하지 않는다. 반대 토폴로지의 스모크를 여기서 요구하지 않는다 — 그 산출물
통로는 이 체크아웃에 없다.
