"""Register trained ACE-Step weights and attach one adapter for one queued task."""

import argparse
from contextlib import contextmanager
import hashlib
import json
from pathlib import Path
import re
import shutil
import tempfile

from model_resources import verify_file
from runtime_models import RuntimeModels


def _file_record(path):
    with path.open("rb") as stream:
        return {"name": path.name, "byteLength": path.stat().st_size,
                "sha256": hashlib.file_digest(stream, "sha256").hexdigest()}


def _identity(record):
    return hashlib.sha256(json.dumps(record, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


def register(runtime, training):
    models = RuntimeModels(runtime)
    trained = json.loads((training / "receipt.json").read_bytes())
    model = trained["modelId"]
    checkpoint = models.require(model)
    kind = trained["kind"]
    layouts = {"lora": ("weights/final/adapter/adapter_model.safetensors", "adapter_config.json"),
               "lokr": ("weights/final/lokr_weights.safetensors", None)}
    relative, config = layouts[kind]
    weights = training / relative
    [export] = [item for item in trained["weights"] if item["path"] == relative]
    files = [_file_record(weights)]
    if files[0]["sha256"] != export["sha256"]:
        raise ValueError("Trained adapter differs from the export receipt")
    if config:
        files.append(_file_record(weights.with_name(config)))
    revision = models.components[model]["revision"]
    if trained.get("revision") != revision:
        raise ValueError("Training receipt must identify the exact base revision")
    record = {"schemaVersion": 1, "modelId": checkpoint.name, "revision": revision, "kind": kind, "files": files}
    identity = _identity(record)
    store = runtime / "resources/adaptations"
    store.mkdir(parents=True, exist_ok=True)
    destination = store / identity
    if not destination.exists():
        with tempfile.TemporaryDirectory(dir=store, prefix=".adaptation-") as temporary:
            stage = Path(temporary) / identity
            stage.mkdir()
            for entry in files:
                target = stage / entry["name"]
                shutil.copyfile(weights.with_name(entry["name"]), target)
                verify_file(target, entry)
            (stage / "adaptation.json").write_text(json.dumps(record, indent=2) + "\n", encoding="utf8")
            try:
                stage.rename(destination)
            except OSError:
                if not destination.is_dir():
                    raise
    verify_registered(runtime, identity, model)
    return identity


def verify_registered(runtime, identity, model):
    if not re.fullmatch(r"[0-9a-f]{64}", identity):
        raise ValueError("Invalid ACE-Step adaptation ID")
    models = RuntimeModels(runtime)
    models.require(model)
    store = (runtime / "resources/adaptations").resolve(strict=True)
    directory = (store / identity).resolve(strict=True)
    if directory.parent != store or directory.name != identity:
        raise ValueError("ACE-Step adaptation directory is outside its store")
    record = json.loads((directory / "adaptation.json").read_bytes())
    if _identity(record) != identity or record["modelId"] != model or record["revision"] != models.components[model]["revision"]:
        raise ValueError("ACE-Step adaptation does not match the requested base revision")
    filenames = {"lora": {"adapter_model.safetensors", "adapter_config.json"}, "lokr": {"lokr_weights.safetensors"}}
    if {entry["name"] for entry in record["files"]} != filenames[record["kind"]]:
        raise ValueError("Unsupported ACE-Step adapter layout")
    for entry in record["files"]:
        path = (directory / entry["name"]).resolve(strict=True)
        if path.parent != directory:
            raise ValueError("ACE-Step adaptation file is outside its registered directory")
        verify_file(path, entry)
    return directory if record["kind"] == "lora" else directory / "lokr_weights.safetensors"


@contextmanager
def for_job(handler, path, scale):
    def check(message):
        if not message.startswith("✅"):
            raise RuntimeError(message)

    def invalidate():
        # The next task must initialize a clean handler before using this model again.
        handler.model = None
        handler._base_decoder = None
        handler._release_system_memory()

    def unload():
        if handler.get_lora_status()["loaded"]:
            try:
                from peft import PeftModel

                decoder = handler.model.decoder
                backup = handler._base_decoder
                if isinstance(decoder, PeftModel):
                    # get_base_model() leaves injected PEFT layers in the decoder.
                    # Unload the tuner without merging before restoring the base state.
                    handler.model.decoder = decoder.unload()
                check(handler.unload_lora())
                state = handler.get_lora_status()
                current = handler.model.decoder.state_dict()
                if state["loaded"] or state["adapters"] or backup.keys() != current.keys():
                    raise RuntimeError("ACE-Step did not restore the original decoder")
                handler._base_decoder = None
            except Exception:
                invalidate()
                raise

    unload()
    try:
        if path is not None:
            try:
                check(handler.load_lora(str(path)))
            except Exception:
                invalidate()
                raise
            check(handler.set_use_lora(scale > 0))
            check(handler.set_lora_scale(scale))
            status = handler.get_lora_status()
            if not status["loaded"] or status["active"] != (scale > 0) or status["scale"] != scale:
                raise RuntimeError("ACE-Step did not apply the requested adaptation and weight")
        yield
    finally:
        unload()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runtime", type=Path, required=True)
    parser.add_argument("--training", type=Path, required=True)
    args = parser.parse_args()
    print(register(args.runtime.resolve(), args.training.resolve()))
