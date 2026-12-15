"""SoulX-Singer relyrics companion entry (L05 / P05). Separate from SVC; never uses SVC to fake relyrics."""
from __future__ import annotations

import hashlib
import pathlib
from typing import Any

from .score import build_lyric_score_map

PLUGIN_ID = "local.singing.soulx"
PLUGIN_VERSION = "1.0.0"
OPERATION_ID = "std/singing.relyrics"
REQUIRED_FILES = ("config.yaml", "model.pt")


def prepare_relyrics_request(notes: list[dict], new_syllables: list[str]) -> dict[str, Any]:
    return {
        "plugin_id": PLUGIN_ID,
        "plugin_version": PLUGIN_VERSION,
        "operation": OPERATION_ID,
        "score": build_lyric_score_map(notes, new_syllables),
    }


def verify_relyrics_weights(weights_dir: str | pathlib.Path) -> dict[str, Any]:
    root = pathlib.Path(weights_dir)
    missing = [name for name in REQUIRED_FILES if not (root / name).is_file()]
    if missing:
        raise FileNotFoundError(
            f"WEIGHTS_MISSING:{OPERATION_ID}:{','.join(missing)} (dir={root})"
        )
    ckpt = root / "model.pt"
    return {
        "pluginId": PLUGIN_ID,
        "pluginVersion": PLUGIN_VERSION,
        "operationId": OPERATION_ID,
        "weightsDir": str(root),
        "configPath": str(root / "config.yaml"),
        "checkpointPath": str(ckpt),
        "checkpointBytes": ckpt.stat().st_size,
    }


def run_relyrics(
    notes: list[dict],
    new_syllables: list[str],
    reference_wav: str,
    weights_dir: str | pathlib.Path,
    output_wav: str,
) -> dict[str, Any]:
    req = prepare_relyrics_request(notes, new_syllables)
    weights = verify_relyrics_weights(weights_dir)
    if not pathlib.Path(reference_wav).is_file():
        raise FileNotFoundError(f"REFERENCE_AUDIO_MISSING:{reference_wav}")

    try:
        import soulx_singer  # type: ignore[import-not-found]
    except ImportError as exc:
        raise RuntimeError(
            "RUNTIME_NOT_INSTALLED: 未检测到 SoulX-Singer Python 推理环境（soulx_singer），请先完成运行环境部署"
        ) from exc

    runner = getattr(soulx_singer, "run_relyrics", None)
    if runner is None:
        raise RuntimeError("RUNTIME_INCOMPATIBLE: soulx_singer 缺少 run_relyrics 入口")

    runner(
        score=req["score"],
        reference_wav=reference_wav,
        config_path=weights["configPath"],
        checkpoint_path=weights["checkpointPath"],
        output_wav=output_wav,
    )
    out_path = pathlib.Path(output_wav)
    if not out_path.is_file() or out_path.stat().st_size == 0:
        raise RuntimeError("OUTPUT_INVALID: SoulX-Singer 改词重唱未生成有效音频文件")

    h = hashlib.sha256()
    with pathlib.Path(weights["checkpointPath"]).open("rb") as fh:
        for chunk in iter(lambda: fh.read(256 * 1024), b""):
            h.update(chunk)
    return {
        "pluginId": PLUGIN_ID,
        "pluginVersion": PLUGIN_VERSION,
        "operationId": OPERATION_ID,
        "outputWav": str(out_path),
        "checkpointSha256": h.hexdigest(),
    }
