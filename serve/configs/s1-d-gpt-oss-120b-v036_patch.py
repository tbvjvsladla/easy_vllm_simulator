# s1-d-gpt-oss-120b-v036_patch.py
# Site-init safe lazy patch for vLLM 0.36.0 + triton_kernels 3.8 on SM12x/GB10:
# 1) mxfp4_utils._swizzle_mxfp4 unpacks (layout, opts) from make_default_matmul_mxfp4_w_layout
#    and make_default_matmul_mxfp4_w_scale_layout, whereas triton_kernels 3.8 returns a single Layout.
# 2) gpt_oss_triton_kernels_moe's triton_kernels 3.8 branch omits _constrain_sm12x_block_m, so on
#    SM121 (101376B shared mem) the kernel picks block_m >= 64 and hits OutOfResources (115804B).
import sys
import importlib.abc

_TARGETS = {
    "triton_kernels.tensor_details.layout",
    "triton_kernels.matmul",
}
_ATTR_TAG = "_vllm_mxfp4_compat"


def _wrap_return_tuple(fn):
    if getattr(fn, _ATTR_TAG, False):
        return fn

    def _wrapped(*args, **kwargs):
        res = fn(*args, **kwargs)
        if isinstance(res, tuple) and len(res) == 2:
            return res
        return res, {}

    setattr(_wrapped, _ATTR_TAG, True)
    return _wrapped


def _wrap_matmul_sm12x(fn):
    if getattr(fn, _ATTR_TAG, False):
        return fn

    def _wrapped(*args, **kwargs):
        from triton_kernels.matmul_details import opt_flags
        cur = opt_flags._get_opt_flags_constraints()
        if cur.get("block_m", 999) > 32:
            opt_flags.update_opt_flags_constraints({"block_m": 32})
        return fn(*args, **kwargs)

    setattr(_wrapped, _ATTR_TAG, True)
    return _wrapped


def _patch_module(name, mod):
    if name == "triton_kernels.tensor_details.layout":
        for attr in (
            "make_default_matmul_mxfp4_w_layout",
            "make_default_matmul_mxfp4_w_scale_layout",
        ):
            fn = getattr(mod, attr, None)
            if callable(fn):
                setattr(mod, attr, _wrap_return_tuple(fn))
    elif name == "triton_kernels.matmul":
        fn = getattr(mod, "matmul", None)
        if callable(fn):
            setattr(mod, "matmul", _wrap_matmul_sm12x(fn))


class _PatchLoader(importlib.abc.Loader):
    def __init__(self, fullname, orig_loader):
        self._fullname = fullname
        self._orig = orig_loader

    def create_module(self, spec):
        return self._orig.create_module(spec)

    def exec_module(self, module):
        self._orig.exec_module(module)
        _patch_module(self._fullname, module)


class _PatchFinder(importlib.abc.MetaPathFinder):
    def __init__(self):
        self._busy = False

    def find_spec(self, fullname, path, target=None):
        if fullname not in _TARGETS or self._busy:
            return None
        self._busy = True
        try:
            for finder in sys.meta_path:
                if finder is self or not hasattr(finder, "find_spec"):
                    continue
                spec = finder.find_spec(fullname, path, target)
                if spec is not None and spec.loader is not None:
                    spec.loader = _PatchLoader(fullname, spec.loader)
                    return spec
        finally:
            self._busy = False
        return None


for _name in _TARGETS:
    if _name in sys.modules:
        _patch_module(_name, sys.modules[_name])
if not any(isinstance(f, _PatchFinder) for f in sys.meta_path):
    sys.meta_path.insert(0, _PatchFinder())
