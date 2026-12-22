"""Runtime patch: Muse-Glimmer-1.5-30B-NVFP4 on vLLM 0.35.0 (text path only).

Why: the 1.5 checkpoint stores `embed_tokens` as W4A16_NVFP4. vLLM 0.35.0 has the embedding method
(ModelOptNvFp4EmbeddingMethod) but its muse_glimmer.py builds `embed_tokens` without `quant_config`, so the packed
weights have no matching parameters. vllm-project/vllm#75696 (merge db427dc2) passes `quant_config` and `prefix`;
this file applies that one hunk. The vision part of that PR is NOT ported: serve with --language-model-only.

Site-init safe: only a lazy finder is installed; vllm and transformers are not imported here. Any other vLLM version or
a changed source line is a hard error when the model module is imported, never a silent no-op.
"""

import importlib.machinery
import sys

_TARGET = "vllm.model_executor.models.muse_glimmer"
_VLLM_VERSION = "0.35.0"
_OLD = """        self.embed_tokens = VocabParallelEmbedding(
            config.vocab_size,
            config.hidden_size,
        )
"""
_NEW = """        self.embed_tokens = VocabParallelEmbedding(
            config.vocab_size,
            config.hidden_size,
            quant_config=quant_config,
            prefix=maybe_prefix(prefix, "embed_tokens"),
        )
"""


class _Loader(importlib.machinery.SourceFileLoader):
    def get_code(self, fullname):
        # Compile from source: the cached .pyc holds the unpatched module.
        from importlib.metadata import version

        found = version("vllm")
        if found != _VLLM_VERSION:
            raise ImportError(f"[muse_glimmer_patch] written for vllm {_VLLM_VERSION}, found {found}")
        path = self.get_filename(fullname)
        source = self.get_data(path).decode("utf-8")
        if source.count(_OLD) != 1:
            raise ImportError("[muse_glimmer_patch] embed_tokens construction not found exactly once")
        print("[muse_glimmer_patch] applied: embed_tokens quant_config (vllm#75696)", file=sys.stderr, flush=True)
        return compile(source.replace(_OLD, _NEW), path, "exec", dont_inherit=True)


class _Finder:
    @staticmethod
    def find_spec(fullname, path=None, target=None):
        if fullname != _TARGET:
            return None
        spec = importlib.machinery.PathFinder.find_spec(fullname, path)
        if spec is None or not spec.origin:
            return None
        spec.loader = _Loader(fullname, spec.origin)
        return spec


if not any(getattr(f, "__name__", "") == "_Finder" and f.__module__ == __name__ for f in sys.meta_path):
    sys.meta_path.insert(0, _Finder)
