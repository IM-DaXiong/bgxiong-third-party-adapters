"""Seed-VC 44.1kHz singing-only companion entry (L04 / P05)."""
from __future__ import annotations

import argparse
import hashlib
import json
import pathlib
import sys
from typing import Any

PLUGIN_ID = "local.singing.seed-vc"
PLUGIN_VERSION = "1.0.0"
OPERATION_ID = "std/singing.convert"
SINGING_CONFIG_FILE = "config_dit_mel_seed_uvit_whisper_base_f0_44k.yml"
SINGING_WEIGHTS_FILE = "DiT_seed_v2_uvit_whisper_base_f0_44k_bigvgan_pruned_ft_ema_v2.pth"


def build_params(
    semi_tone_shift: int = 0,
    diffusion_steps: int = 25,
    inference_cfg_rate: float = 0.7,
) -> dict[str, Any]:
    return {
        "plugin_id": PLUGIN_ID,
        "plugin_version": PLUGIN_VERSION,
        "operation_id": OPERATION_ID,
        "sample_rate": 44100,
        "f0_condition": True,
        "auto_f0_adjust": False,
        "semi_tone_shift": int(semi_tone_shift),
        "diffusion_steps": max(4, min(100, int(diffusion_steps))),
        "inference_cfg_rate": float(inference_cfg_rate),
    }


def verify_singing_weights(weights_dir: str | pathlib.Path) -> dict[str, Any]:
    root = pathlib.Path(weights_dir)
    missing = [
        name
        for name in (SINGING_CONFIG_FILE, SINGING_WEIGHTS_FILE)
        if not (root / name).is_file()
    ]
    if missing:
        raise FileNotFoundError(
            f"SINGING_WEIGHTS_MISSING_NO_SPEECH_FALLBACK:{','.join(missing)} (dir={root})"
        )
    ckpt = root / SINGING_WEIGHTS_FILE
    return {
        "pluginId": PLUGIN_ID,
        "pluginVersion": PLUGIN_VERSION,
        "operationId": OPERATION_ID,
        "sampleRateHz": 44100,
        "f0Condition": True,
        "configPath": str(root / SINGING_CONFIG_FILE),
        "checkpointPath": str(ckpt),
        "checkpointBytes": ckpt.stat().st_size,
    }


def run_seed_vc(
    source_wav: str,
    reference_wav: str,
    weights_dir: str | pathlib.Path,
    output_wav: str,
    semi_tone_shift: int = 0,
    diffusion_steps: int = 25,
    inference_cfg_rate: float = 0.7,
) -> dict[str, Any]:
    weights = verify_singing_weights(weights_dir)
    params = build_params(semi_tone_shift, diffusion_steps, inference_cfg_rate)
    if not pathlib.Path(source_wav).is_file():
        raise FileNotFoundError(f"SOURCE_AUDIO_MISSING:{source_wav}")
    if not pathlib.Path(reference_wav).is_file():
        raise FileNotFoundError(f"REFERENCE_AUDIO_MISSING:{reference_wav}")

    try:
        import seed_vc_wrapper  # type: ignore[import-not-found]
    except ImportError as exc:
        raise RuntimeError(
            "RUNTIME_NOT_INSTALLED: 未检测到 Seed-VC 44.1kHz Python 推理环境（seed_vc_wrapper），请先完成运行环境部署"
        ) from exc

    runner = getattr(seed_vc_wrapper, "convert_singing_44k", None)
    if runner is None:
        raise RuntimeError("RUNTIME_INCOMPATIBLE: seed_vc_wrapper 缺少 convert_singing_44k 入口")

    actual_sr = runner(
        source_wav=source_wav,
        reference_wav=reference_wav,
        config_path=weights["configPath"],
        checkpoint_path=weights["checkpointPath"],
        output_wav=output_wav,
        f0_condition=True,
        auto_f0_adjust=False,
        semi_tone_shift=params["semi_tone_shift"],
        diffusion_steps=params["diffusion_steps"],
        inference_cfg_rate=params["inference_cfg_rate"],
    )
    if actual_sr != 44100:
        raise RuntimeError(f"SAMPLE_RATE_MISMATCH: expected 44100Hz, got {actual_sr}")

    out_path = pathlib.Path(output_wav)
    if not out_path.is_file() or out_path.stat().st_size == 0:
        raise RuntimeError("OUTPUT_INVALID: Seed-VC 未生成有效音频文件")

    h = hashlib.sha256()
    with pathlib.Path(weights["checkpointPath"]).open("rb") as fh:
        for chunk in iter(lambda: fh.read(256 * 1024), b""):
            h.update(chunk)
    return {
        "pluginId": PLUGIN_ID,
        "pluginVersion": PLUGIN_VERSION,
        "operationId": OPERATION_ID,
        "sampleRateHz": 44100,
        "f0Condition": True,
        "autoF0Adjust": False,
        "semiToneShift": params["semi_tone_shift"],
        "outputWav": str(out_path),
        "checkpointSha256": h.hexdigest(),
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Seed-VC 44.1kHz singing companion")
    parser.add_argument("--weights-dir", required=True)
    parser.add_argument("--health", action="store_true")
    parser.add_argument("--source-wav")
    parser.add_argument("--reference-wav")
    parser.add_argument("--output-wav")
    parser.add_argument("--semi-tone-shift", type=int, default=0)
    args = parser.parse_args(argv)
    try:
        if args.health:
            info = verify_singing_weights(args.weights_dir)
            info["ready"] = True
            print(json.dumps(info, ensure_ascii=False))
            return 0
        if not (args.source_wav and args.reference_wav and args.output_wav):
            raise ValueError("source-wav, reference-wav, and output-wav are required")
        receipt = run_seed_vc(
            args.source_wav,
            args.reference_wav,
            args.weights_dir,
            args.output_wav,
            semi_tone_shift=args.semi_tone_shift,
        )
        print(json.dumps(receipt, ensure_ascii=False))
        return 0
    except Exception as exc:
        print(json.dumps({"error": str(exc)}, ensure_ascii=False), file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
