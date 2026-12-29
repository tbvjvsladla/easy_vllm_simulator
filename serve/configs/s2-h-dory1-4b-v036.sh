#!/bin/bash
# s2-h-dory1-4b-v036 서빙 스크립트 (camp-26122820-v036-single-s1 · S2 H)
# env 파일에서 주입된 변수: CONFIG_FILE, SERVING_MODEL_NAME, TIKTOKEN_ENABLED

export VLLM_USE_DEEP_GEMM=0
export MAX_JOBS="${MAX_JOBS:-2}"
export NINJA_MAX_JOBS="${NINJA_MAX_JOBS:-2}"

# TIKTOKEN 환경변수 설정
if [ "$TIKTOKEN_ENABLED" = "true" ]; then
    export TIKTOKEN_ENCODINGS_BASE=/encodings
    export TIKTOKEN_RS_CACHE_DIR=/encodings
fi

# 모델구동 런타임 패치 arming (configs/${CONFIG_FILE}_patch.py 존재 시; 메인 저작 arm_patch.sh)
if [ -f /app/configs/arm_patch.sh ]; then source /app/configs/arm_patch.sh; fi

# vllm serve 실행 (BASH_ENV=/serve_time_gmu.sh 가 vllm 함수를 정의하면 exec 를 쓰지 않는다)
if [ "$(type -t vllm)" = "function" ]; then
    vllm serve --config "/app/configs/${CONFIG_FILE}.yaml" \
        --served-model-name "$SERVING_MODEL_NAME"
else
    exec vllm serve --config "/app/configs/${CONFIG_FILE}.yaml" \
        --served-model-name "$SERVING_MODEL_NAME"
fi
