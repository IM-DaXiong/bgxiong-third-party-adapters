"""Route torchaudio.save to soundfile — torchcodec on Windows needs FFmpeg shared DLLs.

IndexTTS (infer_v2 / infer_v2_5) calls::

    wav = torch.clamp(32767 * wav, -32767.0, 32767.0)
    torchaudio.save(path, wav.type(torch.int16), sample_rate)
    # no bits_per_sample

Native torchaudio.save(int16) writes PCM_16. This patch must match that contract:
never write IEEE FLOAT with int16-scale peaks (causes full-scale clip in ffmpeg).
"""

from __future__ import annotations

import logging
import os
from typing import Any, Tuple, Union

import numpy as np
import soundfile as sf
import torch

log = logging.getLogger("indextts-sidecar.patch_torchaudio_save")

_INT16_MAX = 32767.0


def _layout_to_channels_last(data: np.ndarray, channels_first: bool) -> np.ndarray:
    if data.ndim == 1:
        return data
    if data.ndim == 2:
        return data.T if channels_first else data
    raise ValueError(f"Expected 1D or 2D tensor, got {data.ndim}D")


def _wants_pcm16(kwargs: dict[str, Any]) -> bool:
    if kwargs.get("bits_per_sample") == 16:
        return True
    enc = kwargs.get("encoding")
    if enc is None:
        return False
    return str(enc).upper() in ("PCM_S16", "PCM_S", "PCM_16")


def prepare_pcm16_array(
    src: torch.Tensor,
    channels_first: bool = True,
    **kwargs: Any,
) -> Tuple[np.ndarray, str, float]:
    """Convert tensor to int16 numpy (channels-last) for PCM_16 WAV write.

    Returns (array, dtype_label, peak_abs_before_quantize).
    """
    t = src.detach().cpu()
    dtype_label = str(t.dtype).replace("torch.", "")
    force_pcm16 = _wants_pcm16(kwargs)

    if t.dtype in (torch.int16, torch.int32, torch.int64, torch.int8, torch.uint8):
        if t.dtype != torch.int16:
            t = t.clamp(-_INT16_MAX, _INT16_MAX).to(torch.int16)
        data = t.numpy()
        peak = float(np.max(np.abs(data.astype(np.float64)))) if data.size else 0.0
        return _layout_to_channels_last(data, channels_first), dtype_label, peak

    # floating / other: measure peak in float domain
    f = t.float()
    peak = float(f.abs().max().item()) if f.numel() else 0.0
    arr = _layout_to_channels_last(f.numpy(), channels_first)

    if peak > 1.0 or force_pcm16:
        # IndexTTS scale (32767 * wav) or explicit PCM_S16 request
        scaled = np.clip(arr, -_INT16_MAX, _INT16_MAX)
        if peak <= 1.0 and force_pcm16:
            scaled = np.clip(arr * _INT16_MAX, -_INT16_MAX, _INT16_MAX)
        return scaled.astype(np.int16), dtype_label, peak

    # peak in [-1, 1]: soundfile PCM_16 scales from float
    return arr.astype(np.float32), dtype_label, peak


def save_with_soundfile(
    uri: Union[str, os.PathLike],
    src: torch.Tensor,
    sample_rate: int,
    channels_first: bool = True,
    **kwargs: Any,
) -> None:
    data, dtype_label, peak = prepare_pcm16_array(src, channels_first, **kwargs)
    subtype = "PCM_16"
    log.info(
        "torchaudio.save via soundfile path=%s dtype=%s peak=%.4f subtype=%s sr=%s",
        uri,
        dtype_label,
        peak,
        subtype,
        sample_rate,
    )
    sf.write(str(uri), data, sample_rate, subtype=subtype)


def apply_torchaudio_soundfile_patch() -> None:
    import torchaudio

    torchaudio.save = save_with_soundfile  # type: ignore[assignment]
    torchaudio.save_with_torchcodec = save_with_soundfile  # type: ignore[attr-defined]
