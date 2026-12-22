# ⚠ generated-unverified — 사람이 지정한 파생 Dockerfile 후보 — 측정 당시 빌드 원본 여부는 미확인 · 생성: renderer
FROM easy-vllm:0.35.0-cu134-aarch64-source
COPY build_patches_src/ /opt/inkling/
RUN cd /workspace/vllm-src && bash /opt/inkling/10-inkling.sh
LABEL org.easy-vllm.inkling.draft="vllm PR 70154 5d6ab065c4a3857498c5dcd866446bce0f9d7ec8 adapted SM121" org.easy-vllm.inkling.tile="sxuff 8a4ed98b6b6d8e493adb569640194b4a36c5c4a2 adapted to v0.35.0"
