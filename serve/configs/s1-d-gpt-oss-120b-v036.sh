#!/bin/bash
# s1-d-gpt-oss-120b-v036 서빙 스크립트 (camp-26122820-v036-single-s1 · cell D)
# env 파일에서 주입된 변수: CONFIG_FILE, SERVING_MODEL_NAME, TIKTOKEN_ENABLED

export VLLM_USE_DEEP_GEMM=0

# TIKTOKEN 환경변수 설정 (NAS harmony_tokenizer 사용 — 호스트 tiktoken_cache 비어 있음)
if [ "$TIKTOKEN_ENABLED" = "true" ]; then
    export TIKTOKEN_ENCODINGS_BASE=/app/models/hugging_face_ver_model/OpenAI/harmony_tokenizer
    export TIKTOKEN_RS_CACHE_DIR=/app/models/hugging_face_ver_model/OpenAI/harmony_tokenizer
fi

# 모델구동 런타임 패치 arming (configs/${CONFIG_FILE}_patch.py 존재 시; 메인 저작 arm_patch.sh)
if [ -f /app/configs/arm_patch.sh ]; then source /app/configs/arm_patch.sh; fi

# vllm serve 실행
exec vllm serve --config "/app/configs/${CONFIG_FILE}.yaml" \
    --served-model-name "$SERVING_MODEL_NAME"
