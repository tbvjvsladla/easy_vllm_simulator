#!/bin/bash
set -euo pipefail

# Qwen3-TTS-12Hz-1.7B-CustomVoice TTS 서빙 스크립트 (vLLM-Omni v0.35.0rc1)
exec vllm serve "/app/models/Model/voice model/Qwen3-TTS-12Hz-1.7B-CustomVoice" \
    --omni \
    --deploy-config /app/configs/qwen3-tts-deploy.yaml \
    --served-model-name "${SERVING_MODEL_NAME:-Qwen3-TTS-12Hz-1.7B-CustomVoice}" \
    --host 0.0.0.0 \
    --port 8000
