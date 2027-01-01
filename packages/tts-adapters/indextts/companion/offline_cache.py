"""Read-only validation of the prepared IndexTTS Hub cache."""
from __future__ import annotations

import os
from pathlib import Path



# Hub repo key -> (flat dest name, required relative files inside snapshot)
_HUB_SPECS: tuple[tuple[str, str, tuple[str, ...]], ...] = (
    (
        "models--facebook--w2v-bert-2.0",
        "w2v-bert-2.0",
        ("preprocessor_config.json", "model.safetensors"),
    ),
    (
        "models--funasr--campplus",
        "campplus_cn_common.bin",
        ("campplus_cn_common.bin",),
    ),
    (
        "models--nvidia--bigvgan_v2_22khz_80band_256x",
        "bigvgan",
        ("config.json", "bigvgan_generator.pt"),
    ),
)


def resolve_aux_models(store: Path) -> dict[str, str]:
    """Resolve existing flat files or the exact signed archive layout without materializing copies."""
    flat = store / "checkpoints/hf_cache"
    repo = store / "hf_home/hub"
    paths = {}
    for key, (name, target, required) in zip(("w2v_bert", "campplus", "bigvgan"), _HUB_SPECS):
        path = flat / target
        if not path.exists():
            path = repo / name / "snapshots/local"
            if key == "campplus":
                path /= target
        items = [path] if key == "campplus" else [path / item for item in required]
        if not all(item.is_file() and item.stat().st_size > 0 for item in items):
            raise FileNotFoundError("Missing IndexTTS auxiliary model: " + key)
        paths[key] = str(path)
    return paths


def apply_offline_download_guards(store: Path, aux_paths: dict[str, str]) -> None:
    """The engine looks up missing flat paths through this hook. Never download."""
    import indextts.utils.model_download as md

    hub = store / "hf_home/hub"
    os.environ.update(HF_HUB_CACHE=str(hub), HF_HOME=str(hub.parent),
                      HF_HUB_OFFLINE="1", TRANSFORMERS_OFFLINE="1", MODELSCOPE_OFFLINE="1")

    def _deny(*_args, **_kwargs):
        raise RuntimeError("IndexTTS offline mode: model downloads are disabled")

    def _resolve(checkpoints):
        if Path(checkpoints) != store / "checkpoints":
            raise ValueError("Unexpected IndexTTS cache location")
        return dict(aux_paths)

    md.ensure_models_available = _resolve
    md.snapshot_download = _deny
    if hasattr(md, "_download_single_file"):
        md._download_single_file = _deny
