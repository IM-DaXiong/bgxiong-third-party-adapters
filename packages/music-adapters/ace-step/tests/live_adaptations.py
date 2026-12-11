"""Replay an identical request before, during and after each trained adapter."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "companion"))
from runtime_models import RuntimeModels


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def exercise(runtime, lora, lokr, output, device):
    os.environ.update(HF_HUB_OFFLINE="1", TRANSFORMERS_OFFLINE="1")
    from acestep import api_server
    from acestep.inference import GenerationConfig, GenerationParams, generate_music

    snapshots = RuntimeModels(runtime)
    snapshots.install(api_server)
    model = "acestep-v15-turbo"
    checkpoint = snapshots.require(model) / "model.safetensors"
    checkpoint_sha = sha256(checkpoint)
    os.environ["ACESTEP_CHECKPOINTS_DIR"] = str(snapshots.weights)
    handler = api_server.AceStepHandler()
    status, ready = handler.initialize_service(
        project_root=str(snapshots.weights.parent), config_path=model, device=device,
        use_flash_attention=False, compile_model=False, offload_to_cpu=device == "cuda",
        offload_dit_to_cpu=device == "cuda",
    )
    if not ready:
        raise RuntimeError(status)

    output.mkdir(parents=True)
    results = {"modelId": model, "checkpointSha256": checkpoint_sha, "device": device, "cases": {}}

    def render(name):
        case = output / name
        case.mkdir()
        params = GenerationParams(caption="Sparse acoustic piano waltz", lyrics="[Instrumental]",
                                  duration=8, bpm=90, timesignature="3", seed=4242, thinking=False,
                                  use_cot_caption=False, use_cot_metas=False, use_cot_language=False)
        config = GenerationConfig(batch_size=1, use_random_seed=False, seeds=[4242], audio_format="wav")
        result = generate_music(handler, None, params, config, save_dir=str(case))
        if not result.success or len(result.audios) != 1:
            raise RuntimeError(result.status_message)
        audio = Path(result.audios[0]["path"])
        results["cases"][name] = {"adapter": handler.get_lora_status(),
                                  "audio": audio.relative_to(output).as_posix(), "sha256": sha256(audio)}
        (output / "receipt.json").write_text(json.dumps(results, indent=2) + "\n", encoding="utf8")

    def check(message):
        if not message.startswith("✅"):
            raise RuntimeError(message)

    render("base")
    for kind, training in (("lora", lora), ("lokr", lokr)):
        receipt = json.loads((training / "receipt.json").read_bytes())
        if receipt["modelId"] != model or receipt["kind"] != kind:
            raise ValueError("Training result has a different base or adapter type")
        [final] = [item for item in receipt["weights"] if item["path"].startswith("weights/final/")]
        weights = training / final["path"]
        if sha256(weights) != final["sha256"]:
            raise ValueError("Trained weights differ from the receipt")
        check(handler.load_lora(str(weights if kind == "lokr" else weights.parent)))
        try:
            check(handler.set_use_lora(True))
            check(handler.set_lora_scale(0.6))
            status = handler.get_lora_status()
            if not status["loaded"] or not status["active"] or status["scale"] != 0.6:
                raise RuntimeError("Adapter load or weight change was not applied")
            render(kind)
        finally:
            check(handler.unload_lora())
        if handler.get_lora_status()["loaded"]:
            raise RuntimeError("Adapter remained attached to the engine")
        render(f"after-{kind}")
    if sha256(checkpoint) != checkpoint_sha:
        raise RuntimeError("Base checkpoint changed")
    results["checkpointUnchanged"] = True
    (output / "receipt.json").write_text(json.dumps(results, indent=2) + "\n", encoding="utf8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("runtime", "lora", "lokr", "output"):
        parser.add_argument(f"--{key}", type=Path, required=True)
    parser.add_argument("--device", choices=("cpu", "cuda"), default="cuda")
    arguments = parser.parse_args()
    exercise(arguments.runtime.resolve(), arguments.lora.resolve(), arguments.lokr.resolve(),
             arguments.output.resolve(), arguments.device)
