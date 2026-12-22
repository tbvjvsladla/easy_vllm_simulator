#!/bin/bash
# ⚠ generated-unverified — 셀 이름의 측정 기록은 이 파일의 당시 바이트를 증명하지 않는다 · 생성: renderer
# qwen4-explore-1m 서빙 스크립트 (vllm-recipe-explorer 생성, gpt-oss-20b-normal.sh 구조 동일)
# env 파일에서 주입된 변수: CONFIG_FILE, SERVING_MODEL_NAME, TIKTOKEN_ENABLED

# TIKTOKEN 환경변수 설정
if [ "$TIKTOKEN_ENABLED" = "true" ]; then
    export TIKTOKEN_ENCODINGS_BASE=/encodings
    export TIKTOKEN_RS_CACHE_DIR=/encodings
fi

# 모델구동 런타임 패치 arming (configs/${CONFIG_FILE}_patch.py 존재 시; 메인 저작 arm_patch.sh)
if [ -f /app/configs/arm_patch.sh ]; then source /app/configs/arm_patch.sh; fi

# 선언된 서빙 env (recipe.serve_env)
export HF_HUB_OFFLINE=1
export TRANSFORMERS_OFFLINE=1
export VLLM_NO_USAGE_STATS=1

# vllm serve 실행
vllm serve --config "/app/configs/${CONFIG_FILE}.yaml" \
    --served-model-name "$SERVING_MODEL_NAME" \
    --enable-auto-tool-choice \
    --tool-call-parser qwen4_hermes \
    --tool-parser-plugin /app/configs/qwen4_hermes_parser.py \
    --reasoning-parser qwen4_hermes \
    --reasoning-parser-plugin /app/configs/qwen4_hermes_parser.py
