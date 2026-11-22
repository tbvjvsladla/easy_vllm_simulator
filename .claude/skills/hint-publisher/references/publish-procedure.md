# publish · 저작 · refacts · 재생 절차 상세 (조건부 reference · SKILL.md §2 에서 옮김)

SKILL.md §2 의 명령 순서(publish → 저작 → 독립 사실 검증 → continue)를 한 단계씩 풀어 쓴 절차다. 명령별 인자는 `hint.sh <명령> --help` 가 정본이다.

## publish

- **publish** 는 셀 증거(명시 id 만 · `campaigns/ACTIVE` 를 읽지 않는다) → 발행 자격 **관측**(계약 §2) → **기본 이름**(결정론 vllm ·
  model · arch · q · len · kv) 파생 · 충돌 확인(§4) → 발행기 구동과 게이트 사전 확인 → 계보(전체 = `inputs/LINEAGE.full.json` · zip 에는
  수신자 요약) → 적용된 산출물 수집(§3 A · native 도 같은 슬롯) → 사실 블록을 채운 스캐폴드 → **정지**한다. 태그 · 브랜치 부수효과 0.
  출력은 채울 PROMPT 목록 · 계보 읽기 목록(크기 포함) · 다음 명령이다. draft 는 `hints/.drafts/<draft_id>/`
  (gitignored — `payload/` · `state.json` · 도구가 쓴 `inputs/`(`naming_base.json` · `tail_sources.json` · 측정 도구 원문 스냅샷
  `inputs/sources/<도구>@<rev12>` 등)). **`--node` 는 생략한다** — 셀 측정 TP > 노드당 GPU 이거나 멀티 serve proof · attestation 이
  있으면 `cluster`, 그 밖은 인증서 `measured_node` 로 도구가 파생한다(모호하면 차단 · 명시는 그때만). **시각 채택**: 앞선 publish 가
  스캐폴드 전에 멈춰 셀 발행 기록만 옛 시각으로 묶였으면 그 시각을 채택해 진행하고 로그로 알린다(사람이 옛 시각을 기억해 넣지 않는다) —
  이미 스캐폴드된 draft 가 있을 때만 `HINT_PUBLICATION_TIME_BOUND`(그 draft 를 이어 저작한다). **이미지
  탐침은 기본이다**: 측정 이미지가 이 호스트에 있으면 **시작하지 않는** 컨테이너의 create(`--pull never --network none` · 규칙 소유 = artifacts 실행기) · cp · rm
  만으로 이미지 안 패치 사본 · 적용 표지 · 원장을 본다(run · start ✗ · 정책 자체검사 계약도 이 모양이다). `--docker-read-only` 가 끈다 —
  그러면 docker 호출은 inspect · history 뿐이고 이미지 표지로만 가를 수 있는 패치는 1.1 에 `unobserved` 로 남는다.
  SHA로 고정한 상류 소스 입력의 릴리스 근거가 없으면 active publish/refacts가 측정된 불변 이미지의 Git HEAD와 exact tag도
  create/cp/rm으로 대조한다. 로컬 관측 권한·SHA·태그가 확인될 때만 이름에 사용하며 이미지와 빌드 원장은 바꾸지 않는다.
  `name`은 읽기 전용이므로 이 탐침을 실행하지 않는다. 이 경우 선택적 `name`의 근거 부재를 active publish의 선행 차단으로 삼지 않는다.

## 저작

- **저작**은 발행 Agent 의 일이다. LINEAGE 읽기 목록을 읽고 챕터마다 질문에 답한다: 02 에 벽마다 산문 + `kind: wall` 블록(≥ 1 필수) ·
  기각 · 오진 · 열린 물음 · 01 §1.3 의 서빙 노브마다 `kind: value-status` 블록(전송·신원 노브 `model`·`host`·`port`·`served-model-name` 제외) ·
  원인·해소는 출처의 **원문 발췌**로. 발췌와 서명은 `excerpt` 출력에서 글자 그대로 옮긴다 — 린터가 출처와 대조한다(계약 §8).
  **이름 꼬리**(00 §0.9 · 계약 §4.2): 이 셀을 같은 `q·len·kv` 의 다른 셀과 가르는 노브를 골라 draft `inputs/tail.json` =
  `[{token, meaning, evidence: {file, key, value}}]` 로 적는다(근거 = 이 셀의 서빙 yaml · 셀 env · 러너 · 셀 config 의 키와 값 그대로 ·
  가르는 노브가 없으면 `[]` 를 **명시**). 후보 표는 참고일 뿐이다(강제 ✗). 후보 셋을 v6 순서 그대로(`ple…-spec…-graph|eager`) 쓰면
  거부된다 · 산문에 태그 이름을 글자로 적지 않는다(`HINT_TAG_LITERAL_IN_PROSE` — 이름은 사실 블록이 소유한다). **Agent 저작 파일**:
  렌더러로 만들 수 없는 슬롯 파일은 publish 가 빈 파일 + PROMPT 로 요청한다 — 첫 줄 `⚠ generated-unverified` 경고를 지우지 말고 본문을
  채운다(`HINT_AGENT_ARTIFACT_ABSENT` · `_UNAUTHORED` · 경고 불일치 `HINT_VERIFICATION_MARK_MISMATCH`).
  `excerpt` 출력은 **정규화된** 원문이다(`\n` 으로만 줄을 가른다 · tqdm `\r` 진행 조각은 마지막만 · ANSI 색 제거 · 노드 호스트/IP ·
  NIC 장치 이름 · 운영자 경로는 자리표시) — 줄 번호는 grep -n 과 같다(`--numbered` 가 그 번호를 `L<n>` 으로 붙여 보여 준다 — 발췌
  본문에는 번호를 옮기지 않는다). 로그 · .sh · Dockerfile · JSON 같은 비-마크다운 출처의 발췌 머리는 `§L<a>-<b>`(그 줄 번호)이고 마크다운
  출처는 제목 줄의 앞부분이다(계약 §8.3). 측정 도구(sweep_bench · run_bench · lite_bench · 드라이버)의 **측정 시점 원문**은 publish 가
  draft `inputs/sources/<도구>@<rev12>` 에 스냅샷하고 LINEAGE 후보로 올린다 — 발췌 출처 토큰은 `<도구>@<rev12>` 이고 머리는 언제나
  `§L<a>-<b>` 다(03 §3.4 사실 블록이 목록 · `git show` 좌표를 싣는다). bench JSON 에 없는 인자(temperature · ignore-eos · range-ratio)는
  거기서 인용한다. 사실 블록(`<!-- FACT -->`) · 03 부하 곡선 · 00 배너는
  손대지 않는다. 템플릿 최상단의 **저작 자기점검**(`<!-- SELFCHECK -->` · 아래 7부류)을 사실 검증에 넘기기 전에 스스로 훑는다(봉인이 지운다).
  오진 블록의 `현재지위` 는 **원래 주장**(서명에 옮긴 당시 주장)의 지위다 — 반증 = 원래 주장이 거짓 · 확증 = 참 · 가설(강등) = 확인되지
  않아 가설로 내림 · 미결(정정된 이해는 `해소` 칸 · 정본 `template.CURRENT_STATUS_MEANINGS`).

## refacts · 재생 · 멈춰 확인

- **refacts**(`hint.sh refacts --draft <draft>`): 같은 `generated_utc` 로 FACT 블록 · PAYLOAD · LINEAGE · PROVENANCE · template_facts 를
  재생성하고 저작 산문 · `tail.json` · `factcheck.json` 은 보존한다 · 바뀐 FACT 를 diff 로 출력 · 부수효과는 draft 안뿐이다(커밋 뒤 거부).
  FACT 오기의 처방이 "`--out` 재생성 + 손 이식" 이던 손작업을 대신한다.
- **캠페인 밖(발행 기록 재생)**: 입력은 이미 있는 발행 기록(`docs/_evidence/<topic>.json` · `evidence_publisher` 가 만든다 —
  `.claude/rules/docs.md` §publisher 계약)이다. `publish --publication <topic> --replay [--node cluster]` → 저작 →
  `continue --draft <draft> --generated-utc <UTC> --approved-by "<사람 발화 전사>" --approved-utc <UTC>`. 재생 publish 는 draft 밖에 쓰지
  않는다 — draft 밖 쓰기는 continue 가 그 발행 기록의 promotion_target 을 새 태그로 다시 적는 것부터다(계약 §6).
- **멈춰 확인하고 싶으면** `continue --no-push`(봉인 · 로컬 검증까지) → 이어가기는 **continue 재실행**이다. 오프라인 재생(원격 조회 없음)은
  `continue --no-push --guide-commit <안내 커밋 SHA>` 로 부모를 지정한다(push 까지 가는 발행에서는 쓸 수 없다 — `HINT_GUIDE_PIN_REQUIRES_NO_PUSH`).
