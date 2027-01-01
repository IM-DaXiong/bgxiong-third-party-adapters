"""VoxCPM2 mapping and offline inference."""
import io
from pathlib import Path

MODEL = "openbmb/VoxCPM2"
SLOTS = {"speaker"}
BASE = {"schemaVersion", "text", "mode", "execution", "outputPreference", "voiceDesign",
        "emotionControl", "reference", "extensions"}


def load(store):
    from voxcpm import VoxCPM

    root = store / "checkpoints"
    if not all((root / name).is_file() for name in ("config.json", "model.safetensors", "audiovae.pth")):
        raise FileNotFoundError("Missing VoxCPM2 checkpoints")
    return VoxCPM.from_pretrained(str(root), load_denoiser=False, local_files_only=True)


def parameters(body, roles):
    if body.keys() - BASE:
        raise ValueError("unsupported field")
    text = body["text"].strip()
    mode = body.get("mode", "plain")
    ref = body.get("reference")
    design = body.get("voiceDesign")
    emo = body.get("emotionControl", {})
    if emo.keys() - {"mode", "text"} or emo.get("mode", "none") not in ("none", "inherit_speaker", "text"):
        raise ValueError("unsupported emotion")
    if mode not in ("plain", "voice_design", "reference_clone"):
        raise ValueError("unknown mode")
    if (ref is not None) != (mode == "reference_clone") or (design is not None and mode != "voice_design"):
        raise ValueError("mode mismatch")
    if emo.get("mode") == "text" and not emo.get("text", "").strip():
        raise ValueError("emotion text")
    if "text" in emo and emo.get("mode") != "text":
        raise ValueError("emotion mode mismatch")
    settings = {"cfgValue": 2.0, "inferenceTimesteps": 10, "denoiseReference": False}
    seen = set()
    for extension in body.get("extensions", []):
        key, value = extension["key"], extension["value"]
        if extension["namespace"] != "local.tts.voxcpm" or key not in settings or key in seen:
            raise ValueError("unknown or duplicate extension")
        if key == "cfgValue" and type(value) not in (float, int):
            raise ValueError("cfgValue")
        if key == "inferenceTimesteps" and (type(value) is not int or value < 1):
            raise ValueError("inferenceTimesteps")
        if key == "denoiseReference" and type(value) is not bool:
            raise ValueError("denoiseReference")
        settings[key] = value
        seen.add(key)
    result = {"text": text, "cfg_value": settings["cfgValue"],
              "inference_timesteps": settings["inferenceTimesteps"], "denoise": settings["denoiseReference"]}
    style = emo.get("text", "").strip()
    if mode == "voice_design":
        design = design or {}
        if design.keys() - {"controlPrompt"}:
            raise ValueError("unsupported voice design field")
        style = "，".join(dict.fromkeys(filter(None, (design.get("controlPrompt", "").strip(), style))))
    if mode == "reference_clone":
        if ref.keys() - {"audio", "styleControl", "promptText"}:
            raise ValueError("unknown reference field")
        audio = roles["speaker"]
        if not Path(audio).is_file():
            raise ValueError("reference missing")
        result["reference_wav_path"] = str(audio)
        transcript = ref.get("promptText", "").strip()
        if transcript:
            result.update(prompt_wav_path=str(audio), prompt_text=transcript)
        # The original engine gives an explicit text emotion precedence over style.
        style = style or ref.get("styleControl", "").strip()
    if style:
        result["text"] = f"({style}){text}"
    return result


def sample_rate(model):
    return int(model.tts_model.sample_rate)


def render(model, kwargs):
    import soundfile as sf

    wav = model.generate(**kwargs)
    buf = io.BytesIO()
    sf.write(buf, wav, sample_rate(model), format="WAV")
    return buf.getvalue()
