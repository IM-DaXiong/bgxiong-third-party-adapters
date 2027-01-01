#!/usr/bin/env python3
"""Map HTTP synthesize request -> IndexTTS2.infer() kwargs (SSOT · 2.5)."""

from __future__ import annotations

import re
from pathlib import Path
from typing import Any

EMO_VECTOR_ORDER = [
    "happy",
    "angry",
    "sad",
    "afraid",
    "disgusted",
    "melancholic",
    "surprised",
    "calm",
]

EMO_VECTOR_BIAS = [0.9375, 0.875, 1.0, 1.0, 0.9375, 0.9375, 0.6875, 0.5625]
EMO_VECTOR_SUM_CAP = 0.8

SUPPORTED_LANGS = {"zh", "en", "ja", "es", "ar"}
DURATION_FACTOR_MIN = 0.5
DURATION_FACTOR_MAX = 2.0

_CJK_RE = re.compile(r"[\u4e00-\u9fff]")
_HIRAGANA_RE = re.compile(r"[\u3040-\u309f]")
_KATAKANA_RE = re.compile(r"[\u30a0-\u30ff]")
_ARABIC_RE = re.compile(r"[\u0600-\u06ff]")
_SPANISH_MARKS_RE = re.compile(r"[¿¡ñáéíóúüÑÁÉÍÓÚÜ]")


class MapError(ValueError):
    pass


def normalize_emo_vec(emo_vector: list[float], apply_bias: bool = True) -> list[float]:
    vec = [float(x) for x in emo_vector]
    if apply_bias:
        vec = [v * b for v, b in zip(vec, EMO_VECTOR_BIAS)]
    emo_sum = sum(vec)
    if emo_sum > EMO_VECTOR_SUM_CAP:
        scale = EMO_VECTOR_SUM_CAP / emo_sum
        vec = [v * scale for v in vec]
    return vec


def infer_lang_from_text(text: str) -> str:
    if _ARABIC_RE.search(text):
        return "ar"
    if _HIRAGANA_RE.search(text) or _KATAKANA_RE.search(text):
        return "ja"
    if _CJK_RE.search(text):
        return "zh"
    if _SPANISH_MARKS_RE.search(text):
        return "es"
    return "en"


def normalize_lang(raw: str | None, text: str) -> str:
    if raw is None or not str(raw).strip():
        return infer_lang_from_text(text)
    lang = str(raw).strip().lower()
    if lang in ("auto", "default"):
        return infer_lang_from_text(text)
    if lang in SUPPORTED_LANGS:
        return lang
    raise MapError(f"不支持的 lang: {raw}（支持 zh/en/ja/es/ar 或 auto）")


def map_infer_kwargs(
    body: dict[str, Any],
    runtime_root: Path,
    default_speaker: Path,
) -> dict[str, Any]:
    text = str(body.get("text") or "").strip()
    if not text:
        raise MapError("text 不能为空")

    speaker = body.get("speaker") or {}
    audio_path = str(speaker.get("audioPath") or "").strip()
    if not audio_path:
        audio_path = str(default_speaker)
    spk_path = Path(audio_path)
    if not spk_path.is_file():
        raise MapError(f"说话人参考音不存在: {spk_path}")

    lang = normalize_lang(body.get("lang"), text)

    duration_factor = body.get("durationFactor")
    if duration_factor is None:
        duration = 1.0
    else:
        duration = float(duration_factor)
        if duration < DURATION_FACTOR_MIN or duration > DURATION_FACTOR_MAX:
            raise MapError(
                f"durationFactor 须在 {DURATION_FACTOR_MIN}–{DURATION_FACTOR_MAX} 之间"
            )

    kwargs: dict[str, Any] = {
        "spk_audio_prompt": str(spk_path),
        "text": text,
        "lang": lang.upper(),
        "duration_factor": duration,
    }

    emotion = body.get("emotion") or {}
    mode = str(emotion.get("mode") or "inherit_speaker").strip()

    seg = body.get("segmentation") or {}
    if seg.get("intervalSilenceMs") is not None:
        kwargs["interval_silence"] = int(seg["intervalSilenceMs"])
    if seg.get("maxTextTokensPerSegment") is not None:
        kwargs["max_text_tokens_per_segment"] = int(seg["maxTextTokensPerSegment"])

    if mode == "inherit_speaker":
        return kwargs

    if mode == "text":
        emo_text = str(emotion.get("text") or "").strip()
        if not emo_text:
            raise MapError("emotion.mode=text 需要 emotion.text")
        kwargs["use_emo_text"] = True
        kwargs["emo_text"] = emo_text
    elif mode == "audio_reference":
        emo_path = str(emotion.get("audioPath") or "").strip()
        if not emo_path:
            raise MapError("emotion.mode=audio_reference 需要 emotion.audioPath")
        if not Path(emo_path).is_file():
            raise MapError(f"情感参考音不存在: {emo_path}")
        kwargs["emo_audio_prompt"] = emo_path
    elif mode == "vector":
        vector = emotion.get("vector")
        if not isinstance(vector, list) or len(vector) != 8:
            raise MapError("emotion.mode=vector 需要 8 维 vector")
        raw = [float(x) for x in vector]
        kwargs["emo_vector"] = normalize_emo_vec(raw, apply_bias=True)
        kwargs["_emo_vector_raw"] = raw
        kwargs["_emo_vector_normalized"] = list(kwargs["emo_vector"])
    else:
        raise MapError(f"不支持的 emotion.mode: {mode}")

    alpha = emotion.get("alpha")
    if alpha is not None:
        kwargs["emo_alpha"] = float(alpha)

    if emotion.get("useRandom") is not None:
        kwargs["use_random"] = bool(emotion["useRandom"])

    return kwargs
