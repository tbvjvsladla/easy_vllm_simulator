# ⚠ generated-unverified — 사람이 지정한 파생 Dockerfile 후보 — 측정 당시 빌드 원본 여부는 미확인 · 생성: renderer
FROM easy-vllm:0.35.0-cu134-aarch64-source-qwen4-v2
# get_config owns the later application of MTP's hf_overrides; the previous
# Qwen4 config adapter refused it before the upstream call could execute.
COPY configs/qwen4_mtp_runtime_compat.py /opt/easy-vllm/qwen4_patch.py
LABEL org.easy-vllm.variant="qwen4-mtp-config-compat-20261217" org.easy-vllm.parent="easy-vllm:0.35.0-cu134-aarch64-source-qwen4-v2"
