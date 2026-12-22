# ⚠ generated-unverified — 사람이 지정한 파생 Dockerfile 후보 — 측정 당시 빌드 원본 여부는 미확인 · 생성: renderer
FROM easy-vllm:0.35.0-cu134-aarch64-source-qwen4-mtp-compat
COPY build_patches_src/ /opt/sm121/
RUN cd /workspace/vllm-src && bash /opt/sm121/10-bf16.sh
LABEL org.easy-vllm.gemm="0ee888df366c92838d7a71dc504fb9ae97459f3a" org.easy-vllm.qsa="6cf3898dfe257df41eac062f0aaa0a7ffb350c29 (qsa.py only)"
