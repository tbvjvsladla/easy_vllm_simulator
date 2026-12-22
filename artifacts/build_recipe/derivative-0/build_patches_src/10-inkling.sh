#!/bin/bash
set -euo pipefail
test "$(git rev-parse HEAD)" = 4cc0dd4cb95e7cbe783e2532778520cfda95b914
git apply --check /opt/inkling/gb10.patch
git apply /opt/inkling/gb10.patch
python3 -m py_compile vllm/models/inkling2/nvidia/{dspark,ops/{gemv_q8,ll_gemm_sm120}}.py
