from pathlib import Path

MODELS = {
    "model_melband_kim_vocals": "vocals_mel_band_roformer.ckpt",
    "model_bs_roformer_viperx_1297": "model_bs_roformer_ep_317_sdr_12.9755.ckpt",
}


def infer(models: Path, folder: Path, source: Path, model: str, quality: str):
    from audio_separator.separator import Separator

    engine = Separator(model_file_dir=str(models), output_dir=str(folder), output_format="WAV")
    engine.load_model(model_filename=MODELS[model])
    if quality == "fine":
        # MDXC resolves its overlap from model metadata only during load.
        overlap = engine.model_instance.overlap
        if not isinstance(overlap, int) or overlap < 1:
            raise RuntimeError("Unknown MDXC overlap")
        engine.model_instance.overlap = overlap * 2
    engine.separate(str(source), custom_output_names={
        "Vocals": "vocals", "Instrumental": "instrumental", "Other": "instrumental"
    })


if __name__ == "__main__":
    import sys
    models, folder, source, model, quality = sys.argv[1:]
    infer(Path(models), Path(folder), Path(source), model, quality)
