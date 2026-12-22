"""Runtime patch: Muse-Glimmer-1.5-30B-NVFP4 + DFlash-2 on vLLM 0.35.0 (text path only, RTX 4090).

Each entry of PATCHES is one source hunk for one vLLM module, applied when that module is imported.
Site-init safe: only a lazy finder is installed here. Another vLLM version, or a source text that does not occur
exactly once, is a hard error at import, never a silent no-op. Every applied hunk prints one line to stderr.
"""

import importlib.machinery
import sys

_TAG = "[muse_glimmer_patch]"
_VLLM_VERSION = "0.35.0"
PATCHES = []


def _hunk(label, module, old, new):
    PATCHES.append((label, module, old, new))


# --- embed: vllm#75696 (merge db427dc2), one hunk. The 1.5 checkpoint stores embed_tokens as W4A16_NVFP4.
_hunk(
    "embed_tokens quant_config (vllm#75696)",
    "vllm.model_executor.models.muse_glimmer",
    """        self.embed_tokens = VocabParallelEmbedding(
            config.vocab_size,
            config.hidden_size,
        )
""",
    """        self.embed_tokens = VocabParallelEmbedding(
            config.vocab_size,
            config.hidden_size,
            quant_config=quant_config,
            prefix=maybe_prefix(prefix, "embed_tokens"),
        )
""",
)

# --- kvalign: own fix. The shared page of an NVFP4 target with unquantized sliding layers is priced with the first
# layer's backend. Layer 0 slides (Triton), which does not know the NVFP4 packing and prices 512 B/token, not 288.
_hunk(
    "kvalign: price the NVFP4 page with FlashInfer",
    "vllm.platforms.interface",
    """            cls._align_heterogeneous_kv_block_size(vllm_config, backend_classes[0])
""",
    """            cls._align_heterogeneous_kv_block_size(
                vllm_config,
                next(
                    (b for b in backend_classes if b.get_name() == "FLASHINFER"),
                    backend_classes[0],
                ),
            )
""",
)

# --- kvlen: own fix. FA2 multi-token decode rejects a plan whose KV length is shorter than the verified rows. Dummy
# and padding requests of a graph batch can be that short; their output is discarded, so raise them to the row count.
_hunk(
    "kvlen: raise dummy KV lengths to the verified row count",
    "vllm.v1.attention.backends.flashinfer",
    """            seq_lens_np = seq_lens_cpu.numpy()
            num_blocks_np = (seq_lens_np + (page_size - 1)) // page_size
""",
    """            seq_lens_np = seq_lens_cpu.numpy()
            if self.use_fa2_native_decode and num_decodes > 0:
                _rows = num_decode_tokens // num_decodes
                if _rows > 1 and int(seq_lens_np[:num_decodes].min()) < _rows:
                    logger.warning_once(
                        "[muse_glimmer_patch] kvlen: raised KV lengths %s to %d (decodes=%d, tokens=%d)",
                        str(seq_lens_np[:num_decodes].tolist()), _rows, num_decodes, num_decode_tokens,
                    )
                    seq_lens_np = seq_lens_np.copy()
                    seq_lens_np[:num_decodes] = np.maximum(seq_lens_np[:num_decodes], _rows)
            num_blocks_np = (seq_lens_np + (page_size - 1)) // page_size
""",
)


class _Loader(importlib.machinery.SourceFileLoader):
    def get_code(self, fullname):
        # Compile from source: the cached .pyc holds the unpatched module.
        from importlib.metadata import version

        found = version("vllm")
        if found != _VLLM_VERSION:
            raise ImportError(f"{_TAG} written for vllm {_VLLM_VERSION}, found {found}")
        path = self.get_filename(fullname)
        source = self.get_data(path).decode("utf-8")
        for label, module, old, new in PATCHES:
            if module != fullname:
                continue
            if source.count(old) != 1:
                raise ImportError(f"{_TAG} source text not found exactly once: {label}")
            source = source.replace(old, new)
            print(f"{_TAG} applied: {label}", file=sys.stderr, flush=True)
        return compile(source, path, "exec", dont_inherit=True)


class _Finder:
    @staticmethod
    def find_spec(fullname, path=None, target=None):
        if all(fullname != p[1] for p in PATCHES):
            return None
        spec = importlib.machinery.PathFinder.find_spec(fullname, path)
        if spec is None or not spec.origin:
            return None
        spec.loader = _Loader(fullname, spec.origin)
        return spec


if not any(getattr(f, "__name__", "") == "_Finder" and f.__module__ == __name__ for f in sys.meta_path):
    sys.meta_path.insert(0, _Finder)
