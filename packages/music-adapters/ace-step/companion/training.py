"""Run an isolated, explicitly configured ACE-Step adapter training job."""

import argparse
import hashlib
import json
import math
import os
from pathlib import Path

from dataset import load_verified_dataset, training_path_root
from runtime_models import RuntimeModels


class TrainingState(dict):
    """Expose an isolated worker's stop request to the pinned trainer."""

    def __init__(self, stop_file: Path):
        super().__init__(should_stop=False)
        self.stop_file = stop_file

    def get(self, key, default=None):
        if key == "should_stop" and self.stop_file.is_file():
            return True
        return super().get(key, default)


def train(runtime: Path, dataset: Path, output: Path, model: str, kind: str, epochs: int, device: str) -> None:
    os.environ.update(HF_HUB_OFFLINE="1", TRANSFORMERS_OFFLINE="1")
    from acestep import api_server
    from acestep.training.configs import LoKRConfig, LoRAConfig, TrainingConfig
    from acestep.training.trainer import LoKRTrainer, LoRATrainer

    snapshots = RuntimeModels(runtime)
    snapshots.require(model)
    snapshots.install(api_server)
    os.environ["ACESTEP_CHECKPOINTS_DIR"] = str(snapshots.weights)
    builder = load_verified_dataset(dataset)
    if output.is_relative_to(dataset.parent) or any(output.is_relative_to(Path(sample.audio_path).parent)
                                                    for sample in builder.samples):
        raise ValueError("Training output must be separate from the dataset and audio inputs")
    handler = api_server.AceStepHandler()
    status, ready = handler.initialize_service(project_root=str(snapshots.weights.parent), config_path=model,
        device=device, use_flash_attention=False, compile_model=False, offload_to_cpu=False)
    if not ready:
        raise RuntimeError(status)
    output.mkdir(parents=True, exist_ok=False)
    tensors = output / "tensors"
    artifacts = output / "weights"
    state = TrainingState(output / "stop")
    paths, status = builder.preprocess_to_tensors(handler, str(tensors), preprocess_mode=kind, progress_callback=print)
    if len(paths) != len(builder.samples):
        raise RuntimeError(status)
    config = TrainingConfig(output_dir=str(artifacts), max_epochs=epochs, save_every_n_epochs=1,
        batch_size=1, gradient_accumulation_steps=1, num_workers=0, pin_memory=False,
        persistent_workers=False, warmup_steps=0, mixed_precision="fp32" if device == "cpu" else "bf16")
    trainer = (LoRATrainer(handler, LoRAConfig(), config) if kind == "lora"
               else LoKRTrainer(handler, LoKRConfig(), config))
    with training_path_root(output), (output / "training.jsonl").open("w", encoding="utf8") as log:
        for step, loss, message in trainer.train_from_preprocessed(str(tensors), training_state=state):
            if not math.isfinite(loss):
                raise RuntimeError("Training returned a non-finite loss")
            log.write(json.dumps({"step": step, "loss": loss, "message": message}, ensure_ascii=False) + "\n")
            log.flush()
            if message.startswith("❌"):
                raise RuntimeError(message)
    if state.get("should_stop"):
        (output / "cancelled.json").write_text(json.dumps({"status": "cancelled", "kind": kind,
            "modelId": model, "revision": snapshots.components[model]["revision"]}) + "\n", encoding="utf8")
        return
    weights = []
    for path in artifacts.rglob("*.safetensors"):
        with path.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        weights.append({"path": path.relative_to(output).as_posix(), "sha256": digest})
    if not weights:
        raise RuntimeError("Training did not produce adapter weights")
    (output / "receipt.json").write_text(json.dumps({
        "kind": kind, "modelId": model, "device": device, "samples": len(paths),
        "revision": snapshots.components[model]["revision"], "epochs": epochs, "weights": weights,
    }, indent=2) + "\n", encoding="utf8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("runtime", "dataset", "output"):
        parser.add_argument(f"--{key}", required=True, type=Path)
    parser.add_argument("--model", required=True)
    parser.add_argument("--kind", choices=("lora", "lokr"), required=True)
    parser.add_argument("--epochs", type=int, required=True)
    parser.add_argument("--device", choices=("cpu", "cuda"), default="cuda")
    args = parser.parse_args()
    if args.epochs < 1:
        parser.error("--epochs must be positive")
    train(args.runtime.resolve(), args.dataset.resolve(), args.output.resolve(),
          args.model, args.kind, args.epochs, args.device)
