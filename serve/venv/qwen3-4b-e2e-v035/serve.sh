#!/bin/bash
# build.sh 로 만든 venv 로 vLLM 을 띄운다(앞에서 계속 실행).
# 부르는 법(serve 폴더 = output/single 에서): bash venv/qwen3-4b-e2e-v035/serve.sh
set -euo pipefail

MODEL_DIR="${MODEL_DIR:-/__HINT_NAS_MODEL_DIR__/hugging_face_ver_model/Qwen/Qwen3/Qwen3-4B}"
CONFIG="${CONFIG:-qwen3-4b-e2e-v035}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
WORK="${WORK:-$HERE/work}"
LIB="$WORK/syslib"

env_value() { sed -n "s/^$1=//p" "$ROOT/envs/.env.$CONFIG" | tail -1; }
SERVING_PORT="${SERVING_PORT:-$(env_value SERVING_PORT)}"
SERVING_MODEL_NAME="${SERVING_MODEL_NAME:-$(env_value SERVING_MODEL_NAME)}"

[ -x "$WORK/venv/bin/vllm" ] || { echo "venv가 없습니다. build.sh 를 먼저 실행하세요." >&2; exit 1; }
[ -d "$MODEL_DIR" ] || { echo "모델 폴더가 없습니다: $MODEL_DIR (MODEL_DIR 로 바꾸세요)" >&2; exit 1; }

site="$("$WORK/venv/bin/python" -c 'import sysconfig; print(sysconfig.get_paths()["purelib"])')"
libs="$site/torch/lib:$LIB/cuda/lib64:$LIB/lib:$LIB/lib/nvshmem/13:$LIB/hpcx/ompi5/lib:$LIB/hpcx/ucx/lib:$LIB/hpcx/ucc/lib"
# 호스트 GPU 드라이버가 이미지의 CUDA 보다 오래되면 이미지에 든 호환 라이브러리를 먼저 쓴다.
host_driver="$(nvidia-smi --query-gpu=driver_version --format=csv,noheader | head -1)"
image_driver="$(cat "$LIB/cuda_driver_version")"
if [ "${host_driver%%.*}" -lt "${image_driver%%.*}" ]; then
  libs="$LIB/cuda/compat/lib:$libs"
fi

export LD_LIBRARY_PATH="$libs"
export PATH="$LIB/cuda/bin:$WORK/venv/bin:$PATH"
export CUDA_HOME="$LIB/cuda" CUDA_PATH="$LIB/cuda"
export TRITON_PTXAS_PATH="$LIB/cuda/bin/ptxas" TRITON_CUOBJDUMP_PATH="$LIB/cuda/bin/cuobjdump"
export TRITON_NVDISASM_PATH="$LIB/cuda/bin/nvdisasm"
export TRITON_CUDACRT_PATH="$LIB/cuda/include" TRITON_CUDART_PATH="$LIB/cuda/include"
export TRITON_CUPTI_INCLUDE_PATH="$LIB/cuda/include" TRITON_CUPTI_LIB_PATH="$LIB/cuda/lib64"
export OPAL_PREFIX="$LIB/hpcx/ompi5"
export PROTOCOL_BUFFERS_PYTHON_IMPLEMENTATION=python CUDA_MODULE_LOADING=LAZY
export XDG_CACHE_HOME="$WORK/cache" VLLM_CACHE_ROOT="$WORK/cache/vllm" FLASHINFER_CACHE_DIR="$WORK/cache/flashinfer"

exec "$WORK/venv/bin/vllm" serve --config "$ROOT/configs/$CONFIG.yaml" \
  --model "$MODEL_DIR" --served-model-name "$SERVING_MODEL_NAME" --port "$SERVING_PORT"
