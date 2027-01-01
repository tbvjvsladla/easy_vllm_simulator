# mcpo55-c0-bringup_patch.py — 모델구동 런타임 패치 (+1 슬롯 · serve 시점 · owner vllm-recipe-explorer)
#
# model : openbmb/MiniCPM-o-5_5 @ 22e33b1e · vLLM 0.36.0 + PR#76852/#78475 자체 이식(sm12x 변종 이미지)
# what  : MiniCPM-o 오디오 파서의 리샘플러를 torchaudio → soxr 로 바꾼다. 파서는 원본 그대로 만들고
#         `audio_resampler` 한 칸만 교체한다(원본 get_data_parser 를 감싼다 — 업스트림 인자가 늘어도 따라간다).
# why   : vLLM 0.36.0 MiniCPMOProcessingInfo.get_data_parser 는 audio_resample_method 를 넘기지 않아 기본값
#         "torchaudio" 를 쓴다(vllm/multimodal/parse.py MultiModalDataParser.__init__). NGC 26.09 torch(2.14.0a0)
#         에는 맞는 torchaudio 가 없다 → 오디오 입력이 500 "No module named 'torchaudio'"(camp-26123121 Stage 3).
#         soxr 는 vLLM 이 extras["audio"] 로 선언한 백엔드이고 post 빌드 패치 50-audio-extras.sh 가 설치한다.
#         같은 선택의 선례: vllm/model_executor/models/phi4mm.py 가 audio_resample_method="scipy" 를 쓴다.
# safety: site-init safe — 최상위에서 vllm·transformers·torch 를 import 하지 않는다. 대상 모듈이 import 될 때
#         한 번만 거는 lazy meta-path finder 다. 대상이 import 되지 않는 모델에는 아무 일도 일어나지 않는다.
# carry : policy:RUNTIME_PATCH_NO_CARRY_FORWARD — 이 모델×이 이미지 전용. 다른 모델·버전으로 옮기지 않는다.
import importlib.abc
import importlib.util
import sys

_TARGET = "vllm.model_executor.models.minicpmo"
_METHOD = "soxr"


def _apply(module):
    info = module.MiniCPMOProcessingInfo
    original = info.get_data_parser
    if getattr(original, "_easy_vllm_resampler", None) == _METHOD:
        return

    def get_data_parser(self):
        parser = original(self)
        from vllm.multimodal.audio import AudioResampler

        held = parser.audio_resampler
        parser.audio_resampler = AudioResampler(target_sr=held.target_sr, method=_METHOD)
        return parser

    get_data_parser._easy_vllm_resampler = _METHOD
    info.get_data_parser = get_data_parser
    sys.stderr.write(
        "[mcpo55_patch] MiniCPMOProcessingInfo.get_data_parser: audio resampler torchaudio → %s\n" % _METHOD
    )


class _Finder(importlib.abc.MetaPathFinder):
    def find_spec(self, name, path=None, target=None):
        if name != _TARGET:
            return None
        sys.meta_path.remove(self)
        spec = importlib.util.find_spec(name)
        if spec is None or spec.loader is None:
            return spec
        exec_original = spec.loader.exec_module

        def exec_module(module):
            exec_original(module)
            _apply(module)

        spec.loader.exec_module = exec_module
        return spec


if _TARGET in sys.modules:
    _apply(sys.modules[_TARGET])
else:
    sys.meta_path.insert(0, _Finder())
