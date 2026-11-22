# 페이로드에 무엇이 실리나 (조건부 reference · SKILL.md §4 에서 옮김)

```
README.md · 00-hint.md(지도 — 먼저 읽는다) · 01-artifacts.md · 02-narrative.md · 03-benchmark.md ·
PAYLOAD.json · LINEAGE.json(수신자 요약 ≤ 20KB + 봉인 출처 스냅샷) · PROVENANCE.json · artifacts/<slot>/… · (multi) artifacts/compose/sub_recipe.json
```

- **lite 셀은 `03-benchmark.md` 를 싣지 않는다**(2026-10-16 · plan_26101614 U14): 선언된 lite-only 셀(`PAYLOAD.cell_grade: lite` · 단일 술어
  `template.is_lite_cell`)은 판정 표기가 **`lite(기동 가능)`**(성능 판정 아님 · 기계 판정 칸은 OBSERVATION-ONLY 그대로)이고 lite 수치 · 측정
  구성 · 도구 원문은 00 머리 `FACT:lite_summary` 에 둔다. full 셀의 03 §3.3 에는 데이터셋 출처 절(`FACT:dataset_provenance` · 부재 = synthetic
  부재 추론 · 소급 ✗)이 실린다.

- annotated 태그 본문은 brief 한 문단 + "zip 의 `00-hint.md` 부터" 포인터 + 증거 주소 footer **v2**(`bench_ref` + `bench_kind:
  certificate|bench_report` — 발행 저장소 로컬 경로 · 수신자 해소 대상 아님)뿐이다 — 지도는 zip 안에 있다(계약 §7.3).
- 페이로드 `README.md` 는 `PAYLOAD.naming` 에서 **"이 태그 이름 읽는 법"**(세그먼트별 값 · 뜻 · 출처 · 꼬리 토큰 뜻 · timestamp · `native`
  = 실 하드웨어(Docker 여부 무관) · `-bare` = Docker 없이 · 세대 표)을 생성한다.
- **판정의 기계 표면**: `PAYLOAD.measurement.verdict` ∈ PASS · REFUTE · OBSERVATION-ONLY(인증서 유무와 무관 · 판정 원천에서) · 00 사실 블록
  판정 행 · REFUTE/OBSERVATION-ONLY 배너 · 카탈로그 `판정` 열(계약 §3.0.2).
- **native 셀도 Docker 셀과 같은 슬롯**(build_recipe · build_patch_pre/post · compose · triplet + native 고유 `native-install.sh` · pip freeze ·
  기동 기록)을 싣는다. 슬롯 파일마다 `verification`(verified | generated-unverified) · `generated_by`(cell-run | renderer | agent) ·
  `relevance`(required | inactive-inferred | unknown)와 근거가 붙고, generated-unverified 파일은 **첫 줄 경고** · `PAYLOAD.slots[*].file_records` ·
  01 `검증` 열의 세 자리가 일치해야 한다(계약 §3.3 · 불일치 `HINT_VERIFICATION_MARK_MISMATCH`). native 의 compose · `serve_runner.sh` 는
  Docker 셀과 같은 렌더러로 이 셀의 트리플렛을 넣어 생성한 `generated-unverified/renderer` 다. 적용된 빌드 패치는 다 싣고 이 모델에 필요한지는
  `relevance` 로 따로 말한다(패치 헤더 대상 × 모델 `architectures` × 엔진 로그 발화 · 하나라도 없으면 `unknown`).
- `artifacts/` 는 **그 셀이 실제로 쓴 것만** 싣는다: 쓰인 Dockerfile 1종과 그것이 COPY 하는 파일(소스빌드도 `requirements.txt` — D-a) ·
  compose · `serve_runner.sh` · env **형상** 템플릿(실물 `.env` ✗) · 적용된 빌드 패치. skip 된 패치 · 쓰이지 않은 Dockerfile · 다른 평면
  파일은 싣지 않는다. 측정 **뒤** 재생성된 env 형상도 싣지 않는다(렌더러가 바뀌면 측정 당시 없던 키 · 다른 값이 실린다 — 01 §1.1 '싣지
  않은 파일' `post-measurement-regenerated`) — 측정 당시 값은 측정한 실행의 엔진 로그 env echo(01 §1.4 '측정 실행의 env 관측')가 사실로
  대신한다. compose 슬롯 추적 파일도 Dockerfile 처럼 측정 당시 개정을 싣는다(01 §1.1 '실린 리비전'). 적용 판정 1순위는 이미지 안 빌드 원장, 원장 없는 옛 이미지는 `unobservable` + 라벨된 재구성(계약 §3 A).
- 결손은 차단이 아니라 **기재**다(00 · `PAYLOAD.missing[]` · 카탈로그 결손 열 · 01 결손 문구도 `missing` 에서 파생 — v7 신설
  `HINT_MISSING_SUB_RECIPE` · `HINT_MISSING_APPLIED_SET` · `HINT_MISSING_NATIVE_LAUNCH`). 부재로 막는 자리는 닫힌 목록이다 — 관측 · A 층 · 여정 ·
  셀 서사 증거(plan·devlog·testlog) · 계측 바인딩(인증서 또는 bench_report) · 이름·노드 축의 증거 · 승인 기록 · `pii_terms.txt`. 그 밖의
  차단은 양성 검출이다(계약 §3.1 표 · §5 표).
