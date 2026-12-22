#!/bin/bash
set -euo pipefail
test "$(git rev-parse HEAD)" = 4cc0dd4cb95e7cbe783e2532778520cfda95b914
d=/opt/sm121
(cd "$d"; sha256sum -c checksums)
git apply --check "$d/gemm.diff" "$d/qsa.diff"
git apply "$d/gemm.diff" "$d/qsa.diff"
g=vllm/models/qwen4_exp/nvidia/low_latency_gemm.py
q=vllm/models/qwen4_exp/nvidia/ops/qsa.py
# Isolate the additional 2048-wide shapes from stock 2560-wide plans.
sed -i '/^QWEN4_EXP_SM121_GEMM_PLANS:/i import os as _os\n_SM121_GEMM = _os.getenv("EASY_GB10_GEMM") == "1"
 /# --- Qwen4-35B-A3B/i }\n_QWEN4_SMALL = {
 /# --- Qwen4-35B-A3B/,/^    # LM head\.$/{ /^    # LM head\.$/i }\nif _SM121_GEMM:\n    QWEN4_EXP_SM121_GEMM_PLANS.update(_QWEN4_SMALL)\nQWEN4_EXP_SM121_GEMM_PLANS.update({
 }
 /# --- Qwen4-35B-A3B/,/^}$/s/^}$/})/
 /warmup_configs: set\[SkinnyGemmConfig\] = set()/a\    matched = 0
 /warmup_configs.update(plan.values())/a\        matched += 1\n    print(f"[gb10] GEMM={_SM121_GEMM} matched={matched} module={type(module).__name__}", flush=True)
' "$g"
sed -i '/^def _select_sm121_config/i import os as _os\n_SM121_QSA = _os.getenv("EASY_GB10_QSA") == "1"\nprint(f"[gb10] QSA={_SM121_QSA}", flush=True)
s/elif _is_sm121():/elif _SM121_QSA and not is_fp8 and _is_sm121():/' "$q"
python3 -m py_compile "$g" "$q"
