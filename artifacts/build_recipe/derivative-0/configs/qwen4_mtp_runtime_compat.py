"""Model-scoped candidate for Qwen4 MoE on vLLM 0.35.0; unverified.

Sources: vllm-project/vllm PR 71659, commit 937ab3837e9b19af5e79681c800e3c2edd3920e5;
gionatamettifogo/Qwen4-35B-A3B-NVIDIA-L40S-vLLM commit 2d69d00a8b543c219ac9df1f4f09faf37c72cd85.
This only adapts Python serving-time config and registry; it installs no native kernels.
"""

import importlib.abc
import importlib.machinery
import json
import pathlib
import sys

_TARGETS = {
    "vllm.transformers_utils.config",
    "vllm.model_executor.models.registry",
    "vllm.config.engram",
}


def _patch(module):
    if module.__name__ == "vllm.transformers_utils.config":
        original = module.HFConfigParser.parse

        def parse(self, model, trust_remote_code, revision=None, code_revision=None, **kwargs):
            config_path = pathlib.Path(model) / "config.json"
            if not config_path.is_file():
                return original(self, model, trust_remote_code, revision, code_revision, **kwargs)
            data = json.loads(config_path.read_text(encoding="utf-8"))
            if data.get("model_type") != "qwen4_moe":
                return original(self, model, trust_remote_code, revision, code_revision, **kwargs)
            # get_config applies hf_overrides after parse, including MTP overrides.
            # Match HFConfigParser: consume it here, never forward it into from_dict.
            kwargs.pop("hf_overrides", None)
            from transformers import Qwen4ExpConfig
            for section in ("text", "vision"):
                if f"{section}_config" in data:
                    data[f"{section}_config"]["model_type"] = f"qwen4_exp_{section}"
            data["model_type"] = "qwen4_exp"
            kwargs.setdefault("name_or_path", str(model))
            config = Qwen4ExpConfig.from_dict(data, **kwargs)
            config = module._maybe_remap_hf_config_attrs(config)
            print("[qwen4-patch] config adapter applied", file=sys.stderr, flush=True)
            return data, config

        module.HFConfigParser.parse = parse
    elif module.__name__ == "vllm.model_executor.models.registry":
        registry = module.ModelRegistry.models
        registry["Qwen4MoeForConditionalGeneration"] = registry["Qwen4ExpForConditionalGeneration"]
        print("[qwen4-patch] model registry alias applied", file=sys.stderr, flush=True)
    elif module.__name__ == "vllm.config.engram":
        module._NGRAM_LAYER_FIELDS["Qwen4MoeForConditionalGeneration"] = "ple_layer_ids"
        print("[qwen4-patch] engram layer mapping applied", file=sys.stderr, flush=True)


class _Loader(importlib.abc.Loader):
    def __init__(self, loader):
        self.loader = loader

    def create_module(self, spec):
        return self.loader.create_module(spec) if hasattr(self.loader, "create_module") else None

    def __getattr__(self, name):
        return getattr(self.loader, name)

    def exec_module(self, module):
        self.loader.exec_module(module)
        _patch(module)


class _Finder(importlib.abc.MetaPathFinder):
    def find_spec(self, fullname, path=None, target=None):
        if fullname not in _TARGETS:
            return None
        spec = importlib.machinery.PathFinder.find_spec(fullname, path)
        if spec is None or spec.loader is None:
            raise ImportError(f"qwen4 patch target unavailable: {fullname}")
        spec.loader = _Loader(spec.loader)
        return spec


if not any(type(f).__name__ == "_Finder" and type(f).__module__ == __name__ for f in sys.meta_path):
    sys.meta_path.insert(0, _Finder())
    print("[qwen4-patch] candidate import hook armed", file=sys.stderr, flush=True)
