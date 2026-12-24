#!/bin/bash
set -euo pipefail

# whisper-large-v3-turbo ASR 서빙 스크립트 (vLLM 0.35.0 소스빌드)
# 소스빌드 vllm / NGC torch ABI 보호를 위해 vllm[audio] 대신 누락된 오디오 런타임 패키지만 보충
if ! python3 -c "import av, scipy, soundfile, soxr, librosa, mistral_common" 2>/dev/null; then
    pip install --no-cache-dir --upgrade-strategy only-if-needed av soundfile soxr librosa
fi

exec vllm serve --config "/app/configs/${CONFIG_FILE}.yaml" \
    --served-model-name "${SERVING_MODEL_NAME:-whisper-large-v3-turbo}"
