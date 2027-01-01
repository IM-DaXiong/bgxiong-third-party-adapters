"""IndexTTS-2.5 offline synthesis."""
from __future__ import annotations

import atexit
from pathlib import Path
import shutil
import sys
import tempfile

from map_infer_kwargs import map_infer_kwargs
from offline_cache import apply_offline_download_guards, resolve_aux_models

ROOT = Path(__file__).resolve().parent
MODEL = "IndexTeam/IndexTTS-2.5"
SLOTS = {"speaker", "emotion"}


def apply_wetext_ascii_import_root() -> None:
    """kaldifst on Windows needs an ASCII path. Use a process-owned copy."""
    if sys.platform != "win32":
        return
    import importlib.util

    spec = importlib.util.find_spec("wetext")
    if spec is None or not spec.submodule_search_locations:
        return
    root = Path(next(iter(spec.submodule_search_locations)))
    if str(root).isascii():
        return
    directory = tempfile.TemporaryDirectory(prefix="bgx-wetext-")
    atexit.register(directory.cleanup)
    shutil.copytree(root, Path(directory.name) / "wetext")
    sys.path.insert(0, directory.name)
    for key in list(sys.modules):
        if key == "wetext" or key.startswith("wetext."):
            del sys.modules[key]


def load(store):
    from patch_torchaudio_save import apply_torchaudio_soundfile_patch

    checkpoints = store / "checkpoints"
    for name in ("config.yaml", "gpt.pth", "codec.pth", "multilingual_zh_ja_yue_char_del.tiktoken"):
        if not (checkpoints / name).is_file():
            raise FileNotFoundError(name)
    aux = resolve_aux_models(store)
    apply_wetext_ascii_import_root()
    apply_torchaudio_soundfile_patch()
    from indextts.infer_v2_5 import IndexTTS2
    apply_offline_download_guards(store, aux)
    return IndexTTS2(cfg_path=str(checkpoints / "config.yaml"), model_dir=str(checkpoints),
                     use_bf16=True, use_qwen_emo=True)


def parameters(body, roles):
    if body.keys() - {"schemaVersion", "text", "mode", "reference", "execution",
                      "language", "rate", "emotionControl", "outputPreference"}:
        raise ValueError("unsupported field")
    mode = body.get("mode", "plain")
    if mode not in ("plain", "reference_clone") or ("reference" in body) != (mode == "reference_clone"):
        raise ValueError("mode mismatch")
    ref = body.get("reference", {})
    if ref and (ref.keys() - {"audio"} or "speaker" not in roles):
        raise ValueError("only speaker audio is supported")
    params = {"text": body["text"]}
    if mode == "reference_clone":
        params["speaker"] = {"audioPath": str(roles["speaker"])}
    if "language" in body:
        lang = body["language"].lower().strip().replace("_", "-")
        params["lang"] = {"zh-cn": "zh", "en-us": "en", "ja-jp": "ja", "es-es": "es"}.get(lang, lang)
    if "rate" in body:
        if body["rate"]["unit"] != "duration_ratio":
            raise ValueError("duration_ratio required")
        params["durationFactor"] = body["rate"]["value"]
    control = body.get("emotionControl", {})
    emo = control.get("mode", "inherit_speaker")
    required = {"none": None, "inherit_speaker": None, "text": "text",
                "audio_reference": "audio", "vector": "vector"}[emo]
    allowed = {"mode", "intervalSilenceMs", "maxTextTokensPerSegment"}
    emotion = {"mode": "inherit_speaker" if emo == "none" else emo}
    if required:
        allowed.update({required, "alpha", "useRandom"})
        if "alpha" in control:
            emotion["alpha"] = control["alpha"]
        if "useRandom" in control:
            emotion["useRandom"] = control["useRandom"]
        if required == "audio":
            emotion["audioPath"] = str(roles["emotion"])
        else:
            emotion[required] = control[required]
    if control.keys() - allowed:
        raise ValueError("unsupported emotion field")
    params["emotion"] = emotion
    params["segmentation"] = {key: control[key] for key in
                              ("intervalSilenceMs", "maxTextTokensPerSegment") if key in control}
    result = map_infer_kwargs(params, ROOT, ROOT / "assets/default_spk_zh.wav")
    result.pop("_emo_vector_raw", None)
    result.pop("_emo_vector_normalized", None)
    return result


def sample_rate(_model):
    return 22050


def render(model, kwargs):
    with tempfile.TemporaryDirectory(prefix="bgx-index-") as directory:
        path = Path(directory) / "speech.wav"
        model.infer(output_path=str(path), **kwargs)
        return path.read_bytes()
