#!/bin/sh
# ─────────────────────────────────────────────────────────────────────────────
# build_patches/50-audio-extras.sh — POST(컴파일 후) 의존성 보강 패치
#   what : vLLM 이 setup.py extras["audio"] 로 선언한 오디오 처리 의존(av · soundfile · soxr · mistral_common[audio])을
#          설치한다. 이미 설치된 패키지는 **한 개도 바꾸지 않는다** — 현재 pip freeze 를 제약(-c)으로 건다.
#   why  : source-build 는 `pip install -e .` 만 해서 extras 가 빠진다. MiniCPM-o-5_5 오디오 입력이
#          "Please install vllm[audio] for audio support"(500)로 실패(camp-26123121 Stage 3 스모크 · 2027-01-01).
#   model-trigger: openbmb/MiniCPM-o-5_5 오디오 입력(다른 모델은 영향 없음 — 새 패키지 추가만 · 기존 핀 불변)
#   gate : SM12X_PORT=1 (변종 이미지 한정) · 미설정이면 skipped. stock 이미지 정체는 이 패치로 바뀌지 않는다.
#   plan : docs/plan/plan_26123121_MiniCPM-o-5_5_v036_싱글_탐색캠페인.md (D2/D7 · 3+1+1 빌드 패치 post 위상)
# ─────────────────────────────────────────────────────────────────────────────
ST="${EASY_VLLM_PATCH_STATUS:-/dev/null}"
TAG="[50-audio]"
if [ "${SM12X_PORT:-0}" != "1" ]; then
  printf 'skipped\tSM12X_PORT!=1 (stock 이미지 — 오디오 extras 미적용)\n' > "$ST"
  echo "$TAG skipped (SM12X_PORT!=1)"
  exit 0
fi
SRC=/workspace/vllm-src
[ -f "$SRC/setup.py" ] || { echo "$TAG FAIL vLLM 소스 트리 부재: $SRC" >&2; exit 1; }
# extras 목록은 이 소스 트리의 setup.py 가 권위다 — 여기 다시 적은 목록과 갈리면 멈춘다(조용히 다른 집합을 설치하지 않는다).
for want in '"av",' '"scipy",' '"soundfile",' '"soxr",' '"mistral_common[audio]",'; do
  sed -n '/"audio": \[/,/\]/p' "$SRC/setup.py" | grep -qF "$want" || {
    echo "$TAG FAIL setup.py extras[audio] 에 $want 가 없다 — 이 패치의 목록이 낡았다" >&2; exit 1; }
done
FREEZE=/tmp/easy-vllm-audio-constraints.txt
pip freeze --exclude-editable > "$FREEZE" || { echo "$TAG FAIL pip freeze" >&2; exit 1; }
before=$(wc -l < "$FREEZE")
pip install --no-cache-dir -c "$FREEZE" av soundfile soxr "mistral_common[audio]" || {
  echo "$TAG FAIL pip install (제약 = 현재 freeze · 기존 패키지 변경 금지)" >&2; exit 1; }
python3 - <<'PY' || { echo "$TAG FAIL import 검증" >&2; exit 1; }
import av, soundfile, soxr, scipy
print("[50-audio] import ok", av.__version__, soundfile.__version__, soxr.__version__)
PY
# 기존 패키지 불변 검증: 이전 freeze 의 모든 줄이 지금 freeze 에 그대로 있어야 한다.
NOW=/tmp/easy-vllm-audio-after.txt
pip freeze --exclude-editable > "$NOW"
changed=$(grep -vxF -f "$NOW" "$FREEZE" | wc -l)
[ "$changed" = 0 ] || { echo "$TAG FAIL 기존 패키지 $changed 개가 바뀌었다:" >&2; grep -vxF -f "$NOW" "$FREEZE" >&2; exit 1; }
added=$(( $(wc -l < "$NOW") - before ))
printf 'applied\tvllm extras[audio] 설치 · 신규 %s 패키지 · 기존 %s 불변\n' "$added" "$before" > "$ST"
echo "$TAG applied (신규 $added · 기존 $before 불변)"
