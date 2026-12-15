"""SoulX-Singer-SVC local companion entry (L03 / P05)."""
from __future__ import annotations

import argparse
import hashlib
import json
import pathlib
import sys
from typing import Any

PLUGIN_ID = "local.singing.soulx"
PLUGIN_VERSION = "1.0.0"
OPERATION_ID = "std/singing.convert"
REQUIRED_FILES = ("config.yaml", "model-svc.pt")


def build_svc_plan(
    source_wav: str,
    reference_wav: str,
    pitch_shift: int = 0,
    auto_shift: bool = False,
) -> dict[str, Any]:
    if auto_shift and pitch_shift != 0:
        raise ValueError("auto_shift and explicit pitch_shift are mutually exclusive")
    return {
        "plugin_id": PLUGIN_ID,
        "plugin_version": PLUGIN_VERSION,
        "operation_id": OPERATION_ID,
        "source_wav": source_wav,
        "reference_wav": reference_wav,
        "pitch_shift": pitch_shift,
        "auto_shift": auto_shift,
        "separate_reference_f0": True,
        "applied_shift_semitones": pitch_shift if not auto_shift else None,
    }


def _sha256_file(path: pathlib.Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(256 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def verify_svc_weights(weights_dir: str | pathlib.Path) -> dict[str, Any]:
    root = pathlib.Path(weights_dir)
    missing = [name for name in REQUIRED_FILES if not (root / name).is_file()]
    if missing:
        raise FileNotFoundError(
            f"WEIGHTS_MISSING:{OPERATION_ID}:{','.join(missing)} (dir={root})"
        )
    ckpt = root / "model-svc.pt"
    return {
        "pluginId": PLUGIN_ID,
        "pluginVersion": PLUGIN_VERSION,
        "operationId": OPERATION_ID,
        "weightsDir": str(root),
        "configPath": str(root / "config.yaml"),
        "checkpointPath": str(ckpt),
        "checkpointBytes": ckpt.stat().st_size,
    }


def health_probe(weights_dir: str | pathlib.Path) -> dict[str, Any]:
    info = verify_svc_weights(weights_dir)
    info["ready"] = True
    return info


def run_svc(
    source_wav: str,
    reference_wav: str,
    weights_dir: str | pathlib.Path,
    output_wav: str,
    pitch_shift: int = 0,
    auto_shift: bool = False,
) -> dict[str, Any]:
    plan = build_svc_plan(source_wav, reference_wav, pitch_shift, auto_shift)
    weights = verify_svc_weights(weights_dir)
    if not pathlib.Path(source_wav).is_file():
        raise FileNotFoundError(f"SOURCE_AUDIO_MISSING:{source_wav}")
    if not pathlib.Path(reference_wav).is_file():
        raise FileNotFoundError(f"REFERENCE_AUDIO_MISSING:{reference_wav}")

    try:
        import soulx_singer  # type: ignore[import-not-found]
    except ImportError as exc:
        raise RuntimeError(
            "RUNTIME_NOT_INSTALLED: 未检测到 SoulX-Singer Python 推理环境（soulx_singer），请先完成运行环境部署"
        ) from exc

    runner = getattr(soulx_singer, "run_svc", None)
    if runner is None:
        raise RuntimeError("RUNTIME_INCOMPATIBLE: soulx_singer 缺少 run_svc 入口")

    runner(
        source_wav=source_wav,
        reference_wav=reference_wav,
        config_path=weights["configPath"],
        checkpoint_path=weights["checkpointPath"],
        output_wav=output_wav,
        pitch_shift=pitch_shift,
        auto_shift=auto_shift,
    )
    out_path = pathlib.Path(output_wav)
    if not out_path.is_file() or out_path.stat().st_size == 0:
        raise RuntimeError("OUTPUT_INVALID: SoulX-Singer SVC 未生成有效音频文件")

    return {
        "pluginId": PLUGIN_ID,
        "pluginVersion": PLUGIN_VERSION,
        "operationId": OPERATION_ID,
        "outputWav": str(out_path),
        "checkpointSha256": _sha256_file(pathlib.Path(weights["checkpointPath"])),
        "plan": plan,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="SoulX-Singer SVC companion")
    parser.add_argument("--weights-dir", required=True)
    parser.add_argument("--health", action="store_true")
    parser.add_argument("--source-wav")
    parser.add_argument("--reference-wav")
    parser.add_argument("--output-wav")
    parser.add_argument("--pitch-shift", type=int, default=0)
    parser.add_argument("--auto-shift", action="store_true")
    args = parser.parse_args(argv)
    try:
        if args.health:
            print(json.dumps(health_probe(args.weights_dir), ensure_ascii=False))
            return 0
        if not (args.source_wav and args.reference_wav and args.output_wav):
            raise ValueError("source-wav, reference-wav, and output-wav are required")
        receipt = run_svc(
            args.source_wav,
            args.reference_wav,
            args.weights_dir,
            args.output_wav,
            pitch_shift=args.pitch_shift,
            auto_shift=args.auto_shift,
        )
        print(json.dumps(receipt, ensure_ascii=False))
        return 0
    except Exception as exc:
        print(json.dumps({"error": str(exc)}, ensure_ascii=False), file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
