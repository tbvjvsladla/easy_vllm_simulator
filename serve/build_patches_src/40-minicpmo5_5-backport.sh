#!/bin/sh
# ─────────────────────────────────────────────────────────────────────────────
# build_patches_src/40-minicpmo5_5-backport.sh — PRE(컴파일 전) 소스 이식 패치
#   what : vLLM PR #76852 (d3e0270, MiniCPM-o 5.5 지원) + #78475 (8f66f59, MiniCPM-V 4.7 canvas 개행 회귀
#          되돌림) 을 v0.36.0(770a0d5) 위에 자체 이식. vllm/ 11파일 · +309/−73 · Python 전용(csrc 무변경).
#   why  : stock v0.36.0 MiniCPMO 디스패치 표 = {(2,6),(4,5)} → MiniCPM-o-5_5 (version 5.5 ·
#          text_model_type qwen3_5_moe_text) 기동 불가. 지원 PR 은 태그 3일 뒤 main 머지.
#   conflict: model_arch_config_convertor.py 1헝크 — main 쪽 `_select_joint_schema_head`(Clef · PR 델타 밖)를
#          버리고 PR 의 `MiniCPMOModelArchConfigConvertor` 만 채택. 나머지 14파일 clean 3-way.
#   model-trigger: openbmb/MiniCPM-o-5_5 (다른 모델 경로는 기존 클래스 그대로 — 상위집합 이미지)
#   gate : SM12X_PORT=1 (변종: 소스 이식) · 미설정이면 skipped.
#   plan : docs/plan/plan_26123121_MiniCPM-o-5_5_v036_싱글_탐색캠페인.md (Stage 2a)
#   diff sha256: 3238f8fb39a661749f57a434e9c95a6b8554e2d10b97bec66a115d2789a5842e
# ─────────────────────────────────────────────────────────────────────────────
set -eu
ST="${EASY_VLLM_PATCH_STATUS:-/dev/null}"
if [ "${SM12X_PORT:-0}" != "1" ]; then
  printf 'skipped\tSM12X_PORT!=1 (stock)\n' > "$ST"; echo "[40-mcpo55] skip: SM12X_PORT!=1"; exit 0
fi
SRC=/workspace/vllm-src
cd "$SRC"
BASE=$(git rev-parse HEAD)
[ "$BASE" = "770a0d5eab903ce8c34f7fd24334cb190dabae94" ] || { echo "[40-mcpo55] FAIL base $BASE != v0.36.0"; exit 1; }
TMP=$(mktemp)
cat > "$TMP" <<'EASY_VLLM_PATCH_EOF'
diff --git a/vllm/config/model.py b/vllm/config/model.py
index 13a401ee48..828bb69f0c 100644
--- a/vllm/config/model.py
+++ b/vllm/config/model.py
@@ -116,6 +116,7 @@ TokenizerMode = Literal[
     "glm5_next",
     "alpamayo2_super",
     "hy_v4",
+    "minicpmo5_5",
     "mistral",
     "deepseek_v32",
     "deepseek_v4",
@@ -199,6 +200,7 @@ class ModelConfig:
       trajectory and special tokens added; selected automatically for
       `nvidia/Alpamayo2-Super`.
     - "hy_v4" uses the HF tokenizer with HYV4 VL chat rendering.
+    - "minicpmo5_5" uses the HF tokenizer with MiniCPM-o 5.5 chat rendering.
     - "mistral" will always use the tokenizer from `mistral_common`.
     - "deepseek_v32" will always use the tokenizer from `deepseek_v32`.
     - "deepseek_v4" will always use the tokenizer from `deepseek_v4`.
@@ -836,6 +838,8 @@ class ModelConfig:
                 self.tokenizer_mode = "qwen4"
             elif arch == "HYV4VLForConditionalGeneration":
                 self.tokenizer_mode = "hy_v4"
+            elif arch == "MiniCPMO5_5":
+                self.tokenizer_mode = "minicpmo5_5"
             elif arch == "DeepseekV32ForCausalLM":
                 self.tokenizer_mode = "deepseek_v32"
             elif arch in (
diff --git a/vllm/model_executor/models/config.py b/vllm/model_executor/models/config.py
index 03ed7bdae9..95f23b2961 100644
--- a/vllm/model_executor/models/config.py
+++ b/vllm/model_executor/models/config.py
@@ -122,6 +122,14 @@ class DeepseekV32ForCausalLM(VerifyAndUpdateConfig):
         _set_deepseek_indexer_logits_dtype(vllm_config)
 
 
+class MiniCPMO5_5Config(VerifyAndUpdateConfig):
+    @staticmethod
+    def verify_and_update_model_config(model_config: "ModelConfig") -> None:
+        # Keep media placeholders between the surrounding text parts.
+        if model_config.multimodal_config is not None:
+            model_config.multimodal_config.interleave_mm_strings = True
+
+
 class MiniMaxM3SparseConfig(VerifyAndUpdateConfig):
     @staticmethod
     def verify_and_update_config(vllm_config: "VllmConfig") -> None:
@@ -2245,6 +2253,7 @@ MODELS_CONFIG_MAP: dict[str, type[VerifyAndUpdateConfig]] = {
     "LlamaBidirectionalModel": LlamaBidirectionalConfig,
     "LlamaNemotronVLForSequenceClassification": LlamaNemotronVLConfig,
     "LlamaNemotronVLModel": LlamaNemotronVLConfig,
+    "MiniCPMO5_5": MiniCPMO5_5Config,
     "MiniMaxM3SparseForCausalLM": MiniMaxM3SparseConfig,
     "Mamba2ForCausalLM": MambaModelConfig,
     "MiniMaxM3SparseForConditionalGeneration": (
diff --git a/vllm/model_executor/models/minicpmo.py b/vllm/model_executor/models/minicpmo.py
index 667367e891..61edb2bb45 100644
--- a/vllm/model_executor/models/minicpmo.py
+++ b/vllm/model_executor/models/minicpmo.py
@@ -326,10 +326,14 @@ class MiniCPMOProcessingInfo(MiniCPMVProcessingInfo):
     def get_supported_mm_limits(self) -> Mapping[str, int | None]:
         return {**super().get_supported_mm_limits(), "audio": None}
 
+    def get_audio_chunk_input(self, mm_kwargs: Mapping[str, object]) -> bool:
+        # Non-streaming chat uses one pair of markers per clip from 4.5 on.
+        return bool(mm_kwargs.get("chunk_input", self.get_model_version() < (4, 5)))
+
     def get_audio_placeholder(
         self,
         audio_lens: int,
-        chunk_input: bool = True,
+        chunk_input: bool,
         chunk_length: int = 1,
     ) -> str:
         hf_processor = self.get_hf_processor()
@@ -409,18 +413,6 @@ class MiniCPMODummyInputsBuilder(MiniCPMVDummyInputsBuilder[MiniCPMOProcessingIn
 
 
 class MiniCPMOMultiModalProcessor(MiniCPMVMultiModalProcessor[MiniCPMOProcessingInfo]):
-    def get_audio_prompt_texts(
-        self,
-        audio_lens: int,
-        chunk_input: bool = True,
-        chunk_length: int = 1,
-    ) -> str:
-        return self.info.get_audio_placeholder(
-            audio_lens,
-            chunk_input=chunk_input,
-            chunk_length=chunk_length,
-        )
-
     def process_audios(
         self,
         mm_data: Mapping[str, object],
@@ -440,7 +432,10 @@ class MiniCPMOMultiModalProcessor(MiniCPMVMultiModalProcessor[MiniCPMOProcessing
             audio_inputs = self._call_hf_processor_on_prompts(
                 prompts=[self.info.audio_pattern] * len(parsed_audios),
                 mm_data={"audios": [[audio] for audio in parsed_audios]},
-                mm_kwargs={**mm_kwargs, "chunk_input": True},
+                mm_kwargs={
+                    **mm_kwargs,
+                    "chunk_input": self.info.get_audio_chunk_input(mm_kwargs),
+                },
                 out_keys={"audio_features", "audio_feature_lens"},
             )
 
@@ -516,10 +511,11 @@ class MiniCPMOMultiModalProcessor(MiniCPMVMultiModalProcessor[MiniCPMOProcessing
             else:
                 audio_len = audios.get_audio_length(item_idx)
 
+            chunk_input = self.info.get_audio_chunk_input(hf_processor_mm_kwargs)
             return PromptUpdateDetails.select_token_ids(
                 cached_encode(
                     tokenizer,
-                    self.get_audio_prompt_texts(audio_len),
+                    self.info.get_audio_placeholder(audio_len, chunk_input=chunk_input),
                     add_special_tokens=False,
                 ),
                 unk_token_ids,
@@ -680,42 +676,13 @@ else:
     _MiniCPMOBaseModelBase = object
 
 
-class MiniCPMOBaseModel(_MiniCPMOBaseModelBase):
-    """Base mixin class for MiniCPM-O models with audio support."""
+class MiniCPMOAudioMixin:
+    """Audio tower shared by the legacy and Qwen3.5 vision backbones."""
 
-    # Unlike the vision-only MiniCPM-V models, audio weights are loaded here.
-    hf_to_vllm_mapper = WeightsMapper(orig_to_new_prefix={"tts": None})
-
-    packed_modules_mapping = {
-        "qkv_proj": [
-            "q_proj",
-            "k_proj",
-            "v_proj",
-        ],
-        "gate_up_proj": [
-            "gate_proj",
-            "up_proj",
-        ],
-    }
-
-    @classmethod
-    def get_placeholder_str(cls, modality: str, i: int) -> str | None:
-        if modality.startswith("image"):
-            return "(<image>./</image>)"
-        if modality.startswith("video"):
-            return "(<video>./</video>)"
-        if modality.startswith("audio"):
-            return "(<audio>./</audio>)"
-
-        raise ValueError("Only image, video or audio modality is supported")
-
-    def __init__(self, *, vllm_config: VllmConfig, prefix: str = ""):
-        super().__init__(vllm_config=vllm_config, prefix=prefix)
-
-        with self._mark_tower_model(vllm_config, "audio"):
-            self.apm = self.init_audio_module(
-                vllm_config=vllm_config, prefix=maybe_prefix(prefix, "apm")
-            )
+    if TYPE_CHECKING:
+        config: Any
+        embed_dim: int
+        apm: MiniCPMWhisperEncoder
 
     def init_audio_module(self, *, vllm_config: VllmConfig, prefix: str = ""):
         # Do not use parameters temporarily
@@ -731,12 +698,6 @@ class MiniCPMOBaseModel(_MiniCPMOBaseModelBase):
         self.audio_encoder_layer = -1
         return model
 
-    def load_weights(self, weights: Iterable[tuple[str, torch.Tensor]]) -> set[str]:
-        loader = AutoWeightsLoader(self)
-        loaded = loader.load_weights(weights, mapper=self.hf_to_vllm_mapper)
-        self._ensure_resampler_device()
-        return loaded
-
     def subsequent_chunk_mask(
         self,
         size: int,
@@ -895,6 +856,60 @@ class MiniCPMOBaseModel(_MiniCPMOBaseModelBase):
             audio_feature_lens=audio_feature_lens,
         )
 
+    def _process_audio_input(
+        self,
+        audio_input: MiniCPMOAudioInputs,
+    ) -> torch.Tensor | list[torch.Tensor]:
+        if audio_input["type"] == "audio_embeds":
+            return audio_input["audio_embeds"]
+
+        assert isinstance(audio_input, MiniCPMOAudioFeatureInputs)
+        return self.get_audio_hidden_states(audio_input)
+
+
+class MiniCPMOBaseModel(MiniCPMOAudioMixin, _MiniCPMOBaseModelBase):
+    """Base mixin class for MiniCPM-O models with audio support."""
+
+    # Unlike the vision-only MiniCPM-V models, audio weights are loaded here.
+    hf_to_vllm_mapper = WeightsMapper(orig_to_new_prefix={"tts": None})
+
+    packed_modules_mapping = {
+        "qkv_proj": [
+            "q_proj",
+            "k_proj",
+            "v_proj",
+        ],
+        "gate_up_proj": [
+            "gate_proj",
+            "up_proj",
+        ],
+    }
+
+    @classmethod
+    def get_placeholder_str(cls, modality: str, i: int) -> str | None:
+        if modality.startswith("image"):
+            return "(<image>./</image>)"
+        if modality.startswith("video"):
+            return "(<video>./</video>)"
+        if modality.startswith("audio"):
+            return "(<audio>./</audio>)"
+
+        raise ValueError("Only image, video or audio modality is supported")
+
+    def __init__(self, *, vllm_config: VllmConfig, prefix: str = ""):
+        super().__init__(vllm_config=vllm_config, prefix=prefix)
+
+        with self._mark_tower_model(vllm_config, "audio"):
+            self.apm = self.init_audio_module(
+                vllm_config=vllm_config, prefix=maybe_prefix(prefix, "apm")
+            )
+
+    def load_weights(self, weights: Iterable[tuple[str, torch.Tensor]]) -> set[str]:
+        loader = AutoWeightsLoader(self)
+        loaded = loader.load_weights(weights, mapper=self.hf_to_vllm_mapper)
+        self._ensure_resampler_device()
+        return loaded
+
     def _parse_and_validate_multimodal_inputs(
         self, **kwargs: object
     ) -> MiniCPMOMultiModalInputs:
@@ -913,16 +928,6 @@ class MiniCPMOBaseModel(_MiniCPMOBaseModelBase):
 
         return modalities
 
-    def _process_audio_input(
-        self,
-        audio_input: MiniCPMOAudioInputs,
-    ) -> torch.Tensor | list[torch.Tensor]:
-        if audio_input["type"] == "audio_embeds":
-            return audio_input["audio_embeds"]
-
-        assert isinstance(audio_input, MiniCPMOAudioFeatureInputs)
-        return self.get_audio_hidden_states(audio_input)
-
     def _process_multimodal_inputs(self, modalities: Mapping[str, object]):
         base_modalities: MiniCPMVMultiModalInputs = {}
         image_input = modalities.get("images")
diff --git a/vllm/model_executor/models/minicpmo5_5.py b/vllm/model_executor/models/minicpmo5_5.py
new file mode 100644
index 0000000000..c15757b69b
--- /dev/null
+++ b/vllm/model_executor/models/minicpmo5_5.py
@@ -0,0 +1,171 @@
+# SPDX-License-Identifier: Apache-2.0
+# SPDX-FileCopyrightText: Copyright contributors to the vLLM project
+"""MiniCPM-o 5.5 multimodal understanding with a Qwen3.5 MoE backbone."""
+
+from collections.abc import Iterable, Mapping
+from functools import cached_property
+
+import torch
+from transformers import MiniCPMV4_6ImageProcessor
+
+from vllm.config import VllmConfig
+from vllm.multimodal import MULTIMODAL_REGISTRY
+from vllm.multimodal.inputs import MultiModalFieldConfig
+
+from .interfaces import MultiModalEmbeddings
+from .minicpmo import (
+    MiniCPMOAudioMixin,
+    MiniCPMODummyInputsBuilder,
+    MiniCPMOMultiModalProcessor,
+    MiniCPMOProcessingInfo,
+    _minicpmo_field_config,
+)
+from .minicpmv import _image_kwargs_from_video
+from .minicpmv4_7 import (
+    MiniCPMV4_7ForConditionalGeneration,
+    MiniCPMV4_7MultiModalProcessor,
+    MiniCPMV4_7ProcessingInfo,
+)
+from .module_mapping import MultiModelKeys
+from .qwen3_5 import Qwen3_5_MoeMixtureOfExperts
+from .utils import WeightsMapper, maybe_prefix
+
+
+class MiniCPMO5_5ImageProcessor(MiniCPMV4_6ImageProcessor):
+    def find_best_resize(self, image_size, scale_resolution, patch_size, **kwargs):
+        # MiniCPM-o 5.5 aligns both dimensions to four patches. The requested
+        # downsampling changes the token count, not the input pixel grid.
+        if "downsample_mode" in kwargs:
+            kwargs["downsample_mode"] = "16x"
+        return super().find_best_resize(
+            image_size, scale_resolution, patch_size, **kwargs
+        )
+
+
+class MiniCPMO5_5ProcessingInfo(MiniCPMOProcessingInfo, MiniCPMV4_7ProcessingInfo):
+    def _get_checkpoint_image_processor(self, **kwargs: object):
+        return self.get_image_processor(**kwargs)
+
+    def get_supported_mm_processor_kwargs(self) -> dict[str, set[str]]:
+        # Video frames go through the same image processor as still images.
+        vision = set(self.get_image_processor().valid_kwargs.__annotations__)
+        return {
+            "images_kwargs": vision,
+            "videos_kwargs": vision,
+            "text_kwargs": set(),
+            "audio_kwargs": {"chunk_input"},
+        }
+
+    def get_mm_max_tokens_per_item(
+        self, seq_len: int, mm_counts: Mapping[str, int]
+    ) -> Mapping[str, int]:
+        return {
+            **super().get_mm_max_tokens_per_item(seq_len, mm_counts),
+            "audio": self.get_max_audio_tokens_per_chunk()
+            * self.get_max_audio_chunks_with_most_features(),
+        }
+
+    @cached_property
+    def _image_processor(self) -> MiniCPMV4_6ImageProcessor:
+        # The vision path expects fused NaViT patches and target_sizes, while
+        # the checkpoint's omni processor returns a nested per-image list.
+        config = self.get_hf_config()
+        return MiniCPMO5_5ImageProcessor(
+            patch_size=config.vision_config.patch_size,
+            scale_resolution=config.slice_config.scale_resolution,
+            max_slice_nums=self.get_image_max_slice_num(),
+            downsample_mode=config.downsample_mode,
+        )
+
+    def get_image_processor(self, **kwargs: object):
+        return self._image_processor
+
+
+class MiniCPMO5_5MultiModalProcessor(
+    MiniCPMOMultiModalProcessor, MiniCPMV4_7MultiModalProcessor[MiniCPMOProcessingInfo]
+):
+    def _get_mm_fields_config(
+        self, hf_inputs, hf_processor_mm_kwargs: Mapping[str, object]
+    ) -> Mapping[str, MultiModalFieldConfig]:
+        fields = _minicpmo_field_config(hf_inputs)
+        fields.update(
+            MiniCPMV4_7MultiModalProcessor[
+                MiniCPMOProcessingInfo
+            ]._get_mm_fields_config(self, hf_inputs, hf_processor_mm_kwargs)
+        )
+        return fields
+
+
+@MULTIMODAL_REGISTRY.register_processor(
+    MiniCPMO5_5MultiModalProcessor,
+    info=MiniCPMO5_5ProcessingInfo,
+    dummy_inputs=MiniCPMODummyInputsBuilder,
+)
+class MiniCPMO5_5(
+    MiniCPMOAudioMixin,
+    MiniCPMV4_7ForConditionalGeneration,
+    Qwen3_5_MoeMixtureOfExperts,
+):
+    # The omni processor uses norm_mean/norm_std, which the device path ignores.
+    supports_mm_device_do_normalize = False
+    packed_modules_mapping = MiniCPMV4_7ForConditionalGeneration.packed_modules_mapping
+    hf_to_vllm_mapper = WeightsMapper(
+        orig_to_new_prefix={
+            "llm.": "language_model.",
+            "vpm.vit_merger.": "vit_merger.",
+            "resampler.": "merger.",
+            "tts.": None,
+        }
+    )
+
+    def __init__(self, *, vllm_config: VllmConfig, prefix: str = ""):
+        self.embed_dim = vllm_config.model_config.hf_text_config.hidden_size
+        super().__init__(vllm_config=vllm_config, prefix=prefix)
+        with self._mark_tower_model(vllm_config, "audio"):
+            self.apm = self.init_audio_module(
+                vllm_config=vllm_config, prefix=maybe_prefix(prefix, "apm")
+            )
+        self.set_moe_parameters()
+
+    @classmethod
+    def get_placeholder_str(cls, modality: str, i: int) -> str | None:
+        if modality.startswith("audio"):
+            return MiniCPMO5_5ProcessingInfo.audio_pattern
+        return MiniCPMV4_7ForConditionalGeneration.get_placeholder_str(modality, i)
+
+    def embed_multimodal(self, **kwargs: object) -> MultiModalEmbeddings:
+        embeddings: list[torch.Tensor] = []
+        for key, value in kwargs.items():
+            if value is None:
+                continue
+            if key in ("audio_features", "audio_embeds"):
+                audio = self._parse_and_validate_audio_input(**kwargs)
+                assert audio is not None
+                embeddings.extend(self._process_audio_input(audio))
+            elif key in ("pixel_values", "image_embeds"):
+                image = self._parse_and_validate_vision_input(**kwargs)
+                assert image is not None
+                embeddings.extend(
+                    self._process_vision_input(image, kwargs.get("use_vit_merger"))
+                )
+            elif key in ("video_pixel_values", "video_embeds"):
+                video = self._parse_and_validate_vision_input(
+                    **_image_kwargs_from_video(kwargs)
+                )
+                assert video is not None
+                embeddings.extend(
+                    self._process_vision_input(
+                        video, kwargs.get("video_use_vit_merger")
+                    )
+                )
+        return embeddings
+
+    def load_weights(self, weights: Iterable[tuple[str, torch.Tensor]]) -> set[str]:
+        return MiniCPMV4_7ForConditionalGeneration.load_weights(self, weights)
+
+    def get_mm_mapping(self) -> MultiModelKeys:
+        return MultiModelKeys.from_string_field(
+            language_model="language_model",
+            connector=["vit_merger", "merger", "audio_projection_layer"],
+            tower_model=["vpm", "apm"],
+        )
diff --git a/vllm/model_executor/models/minicpmv4_6.py b/vllm/model_executor/models/minicpmv4_6.py
index 8f1a3a787e..bf33cdaa9e 100644
--- a/vllm/model_executor/models/minicpmv4_6.py
+++ b/vllm/model_executor/models/minicpmv4_6.py
@@ -58,6 +58,7 @@ from .interfaces import (
     _require_is_multimodal,
 )
 from .minicpmv import (
+    _I,
     _MAX_FRAMES_PER_VIDEO,
     MiniCPMVDummyInputsBuilder,
     MiniCPMVImageEmbeddingInputs,
@@ -69,7 +70,7 @@ from .minicpmv import (
     _image_kwargs_from_video,
 )
 from .module_mapping import MultiModelKeys
-from .qwen3_5 import Qwen3_5ForCausalLM
+from .qwen3_5 import Qwen3_5ForCausalLM, Qwen3_5MoeForCausalLM
 from .utils import (
     AutoWeightsLoader,
     WeightsMapper,
@@ -235,7 +236,7 @@ def _scoped_mm_kwarg(
     return None
 
 
-class MiniCPMV4_6MultiModalProcessor(MiniCPMVMultiModalProcessor):
+class MiniCPMV4_6MultiModalProcessor(MiniCPMVMultiModalProcessor[_I]):
     def _resolve_downsample_mode(
         self,
         mm_kwargs: Mapping[str, object],
@@ -1569,9 +1570,13 @@ class MiniCPMV4_6ForConditionalGeneration(
         # picks up the expected text config when introspecting the hf config.
         with self._mark_language_model(vllm_config):
             saved_model_type = config.model_type
-            config.model_type = "qwen3_5_text"
+            is_moe = (
+                vllm_config.model_config.hf_text_config.model_type == "qwen3_5_moe_text"
+            )
+            text_model = Qwen3_5MoeForCausalLM if is_moe else Qwen3_5ForCausalLM
+            config.model_type = "qwen3_5_moe_text" if is_moe else "qwen3_5_text"
             try:
-                self.language_model = Qwen3_5ForCausalLM(
+                self.language_model = text_model(
                     vllm_config=vllm_config,
                     prefix=maybe_prefix(prefix, "language_model"),
                 )
diff --git a/vllm/model_executor/models/minicpmv4_7.py b/vllm/model_executor/models/minicpmv4_7.py
index 28c2b646f8..c6c57622ae 100644
--- a/vllm/model_executor/models/minicpmv4_7.py
+++ b/vllm/model_executor/models/minicpmv4_7.py
@@ -17,7 +17,7 @@ from vllm.multimodal import MULTIMODAL_REGISTRY
 from vllm.multimodal.inputs import MultiModalFeatureSpec, MultiModalFieldConfig
 from vllm.utils.torch_utils import token_ids_to_tensor
 
-from .minicpmv import MiniCPMVDummyInputsBuilder
+from .minicpmv import _I, MiniCPMVDummyInputsBuilder
 from .minicpmv4_6 import (
     MiniCPMV4_6ForConditionalGeneration,
     MiniCPMV4_6MultiModalProcessor,
@@ -61,7 +61,7 @@ class MiniCPMV4_7ProcessingInfo(MiniCPMV4_6ProcessingInfo):
         return super().get_image_max_slice_num()
 
 
-class MiniCPMV4_7MultiModalProcessor(MiniCPMV4_6MultiModalProcessor):
+class MiniCPMV4_7MultiModalProcessor(MiniCPMV4_6MultiModalProcessor[_I]):
     def _get_mm_fields_config(
         self,
         hf_inputs,
@@ -196,7 +196,7 @@ class MiniCPMV4_7ForConditionalGeneration(MiniCPMV4_6ForConditionalGeneration):
         if (
             not getattr(self, "_uses_canvas_mrope", False)
             or self._canvas_special_ids is None
-            or not mm_features
+            or not any(f.modality in ("image", "video") for f in mm_features)
         ):
             return _sequential_positions(seq_len), 0
 
diff --git a/vllm/model_executor/models/registry.py b/vllm/model_executor/models/registry.py
index 9af5bb8b35..211ac3f5dd 100644
--- a/vllm/model_executor/models/registry.py
+++ b/vllm/model_executor/models/registry.py
@@ -549,6 +549,7 @@ _MULTIMODAL_MODELS = {
         "MiniMaxM3SparseForConditionalGeneration",
     ),
     "MiniCPMO": ("minicpmo", "MiniCPMO"),
+    "MiniCPMO5_5": ("minicpmo5_5", "MiniCPMO5_5"),
     "MiniCPMOcrForConditionalGeneration": (
         "minicpm_ocr",
         "MiniCPMOcrForConditionalGeneration",
diff --git a/vllm/renderers/minicpmo5_5.py b/vllm/renderers/minicpmo5_5.py
new file mode 100644
index 0000000000..91d345f8d1
--- /dev/null
+++ b/vllm/renderers/minicpmo5_5.py
@@ -0,0 +1,22 @@
+# SPDX-License-Identifier: Apache-2.0
+# SPDX-FileCopyrightText: Copyright contributors to the vLLM project
+from typing_extensions import override
+
+from .chat_utils.types import ChatTemplateContentFormat
+from .hf import HfRenderer
+from .params import ChatParams
+
+
+class MiniCPMO5_5Renderer(HfRenderer):
+    """Pass inline media markers to the native MiniCPM-o 5.5 template.
+
+    Its structured content branch expects HF to expand videos into frames
+    before rendering. vLLM expands the video placeholder after rendering.
+    """
+
+    @override
+    def _resolve_content_format(self, params: ChatParams) -> ChatTemplateContentFormat:
+        if params.chat_template is None:
+            given_format = params.chat_template_content_format
+            return "string" if given_format == "auto" else given_format
+        return super()._resolve_content_format(params)
diff --git a/vllm/renderers/registry.py b/vllm/renderers/registry.py
index a0a9eb866f..84221d4080 100644
--- a/vllm/renderers/registry.py
+++ b/vllm/renderers/registry.py
@@ -32,6 +32,7 @@ _VLLM_RENDERERS = {
     "hy_v4": ("hy_v4", "HYV4Renderer"),
     "kimi_audio": ("hf", "HfRenderer"),
     "kimi_k3": ("kimi_k3", "KimiK3Renderer"),
+    "minicpmo5_5": ("minicpmo5_5", "MiniCPMO5_5Renderer"),
     "mistral": ("mistral", "MistralRenderer"),
     "qwen4": ("qwen4", "Qwen4Renderer"),
     "terratorch": ("terratorch", "TerratorchRenderer"),
diff --git a/vllm/tokenizers/registry.py b/vllm/tokenizers/registry.py
index b623a57cbd..10d23203d4 100644
--- a/vllm/tokenizers/registry.py
+++ b/vllm/tokenizers/registry.py
@@ -58,6 +58,7 @@ _VLLM_TOKENIZERS = {
     "hy_v4": ("hf", "CachedHfTokenizer"),
     "kimi_audio": ("kimi_audio", "KimiAudioTokenizer"),
     "kimi_k3": ("hf", "CachedHfTokenizer"),
+    "minicpmo5_5": ("hf", "CachedHfTokenizer"),
     "mistral": ("mistral", "MistralTokenizer"),
     "qwen4": ("hf", "CachedHfTokenizer"),
     # Inkling uses the plain HF tokenizer for token operations; the "inkling"
diff --git a/vllm/transformers_utils/model_arch_config_convertor.py b/vllm/transformers_utils/model_arch_config_convertor.py
index 21bfc79081..25354a5d8d 100644
--- a/vllm/transformers_utils/model_arch_config_convertor.py
+++ b/vllm/transformers_utils/model_arch_config_convertor.py
@@ -644,6 +644,22 @@ class MimoV2ModelArchConfigConvertor(ModelArchConfigConvertorBase):
         _strip_mimo_v2_attention_chunk_size(hf_config, hf_text_config)
 
 
+class MiniCPMOModelArchConfigConvertor(ModelArchConfigConvertorBase):
+    def __init__(
+        self,
+        hf_config: PreTrainedConfig,
+        hf_text_config: PreTrainedConfig,
+        revision: str | None = None,
+    ):
+        super().__init__(hf_config, hf_text_config, revision)
+        # MiniCPM-o 5.5 shares its HF architecture with earlier dense models.
+        if (
+            self.get_architectures() == ["MiniCPMO"]
+            and getattr(hf_config, "text_model_type", None) == "qwen3_5_moe_text"
+        ):
+            hf_config.architectures = ["MiniCPMO5_5"]
+
+
 class Qwen3_5ModelArchConfigConvertor(ModelArchConfigConvertorBase):
     def __init__(
         self,
@@ -898,6 +914,7 @@ MODEL_ARCH_CONFIG_CONVERTORS = {
     "mimo_v2_flash": MimoV2ModelArchConfigConvertor,
     "mimo_v2_mtp": MimoV2MTPModelArchConfigConvertor,
     "mimo_v2_omni_mtp": MimoV2MTPModelArchConfigConvertor,
+    "minicpmo": MiniCPMOModelArchConfigConvertor,
     "moss_audio": MossAudioModelArchConfigConvertor,
     "nemotron-nas": NemotronNasModelArchConfigConvertor,
     "bailing_hybrid_v3_mtp": BailingHybridV3MTPModelArchConfigConvertor,
EASY_VLLM_PATCH_EOF
echo "3238f8fb39a661749f57a434e9c95a6b8554e2d10b97bec66a115d2789a5842e  $TMP" | sha256sum -c - >/dev/null || { echo "[40-mcpo55] FAIL diff digest"; exit 1; }
git apply --whitespace=nowarn "$TMP"
rm -f "$TMP"
# fail-loud 검증: 새 모듈 존재 · 레지스트리·디스패치 배선 · 구문
for f in vllm/model_executor/models/minicpmo5_5.py vllm/renderers/minicpmo5_5.py; do
  [ -s "$f" ] || { echo "[40-mcpo55] FAIL missing $f"; exit 1; }
done
grep -q '"MiniCPMO5_5"' vllm/model_executor/models/registry.py || { echo "[40-mcpo55] FAIL registry"; exit 1; }
grep -q 'MiniCPMOModelArchConfigConvertor' vllm/transformers_utils/model_arch_config_convertor.py || { echo "[40-mcpo55] FAIL convertor"; exit 1; }
grep -q 'class MiniCPMOAudioMixin' vllm/model_executor/models/minicpmo.py || { echo "[40-mcpo55] FAIL audio mixin"; exit 1; }
python3 -m py_compile $(git diff --name-only -- vllm/) vllm/model_executor/models/minicpmo5_5.py vllm/renderers/minicpmo5_5.py
N=$(git status --porcelain -- vllm/ | wc -l)
printf 'applied\tPR#76852+#78475 backport · %s files changed · base v0.36.0\n' "$N" > "$ST"
echo "[40-mcpo55] applied ($N files)"
