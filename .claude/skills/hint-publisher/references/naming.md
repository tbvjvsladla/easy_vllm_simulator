# 이름 (v7). 결정론부는 도구가 만들고 꼬리는 저작자가 근거와 함께 적는다

SKILL.md §5의 상세 이름 규칙을 이 참조에 둔다.

`hint/<vllm>/<model>/<arch>/q<quant>-len<n>-kv<dtype>[-<꼬리>][-t<YYMMDDHHMM>]` 형식을 쓴다. 예
`hint/0.29.0rc6/qwen3.8-flash-next-nvfp4/gb10-1g2n-cluster-native/qnvfp4-len262144-kvauto-plemmap-eager`.
`<vllm>` = 빌드 입력(릴리스 태그 또는 `<직전 릴리스>-g<sha12>`) · `<model>` = HF 등록명 소문자(양자화 접미사 중복 수용) · `<arch>` =
`<hw>-<G>g<N>n-<main|sub|cluster>-<target>[-bare]`(`native` = 실 하드웨어 · Docker 여부 무관 · `-bare` = Docker 없이 호스트 venv ·
2026-09-23 plan_26092311 O-N1) · `q·len·kv` = 체크포인트가 **선언한** 양자화 · 최대 길이 · KV dtype(도구 파생 · 혼합 구성은
`PAYLOAD.identity.quant_composition`). 결정론부의 어휘는 `hints/vocab.json`(사람 편집 tripwire), 어휘 밖 = `HINT_VOCAB_UNKNOWN` · 파생 불가 =
`HINT_AXIS_UNDERIVABLE`. **꼬리**(PLE · spec · graph 등 그 밖의 노브)는 발행 Agent 가 `tail.json` 에 토큰 · 뜻 · 근거로 적고 continue 가
형식(`HINT_TAIL_FORMAT`, `[a-z0-9]+` · 토큰 ≤ 24자 · 꼬리 ≤ 64자 · 중복 ✗ · `t`+숫자 10자리 ✗ · v6 뒤 3축 모양 ✗) · 뜻(`HINT_TAIL_MEANING_ABSENT`) ·
근거(`HINT_TAIL_UNGROUNDED`, 파일 · 키 실재 · 값 일치)를 대조한다(규칙 목록을 늘리지 않고 **거짓 꼬리만** 막는다 · vocab 의 `ple` · `graph` 는
꼬리 권장 토큰 참고 목록). 최종 이름이 로컬 · 원격에 이미 있으면 `-t<YYMMDDHHMM>`(같은 셀의 새 판) · 그래도 있으면 `HINT_NAME_COLLISION`.
v6 이름은 "결정론 3축 + 꼬리 3토큰" 으로 그대로 읽힌다(카탈로그 `문법` 열은 v6 유지). 정의 전체는 계약 §4.
