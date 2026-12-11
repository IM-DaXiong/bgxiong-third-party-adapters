"""Prepare a new ACE-Step runtime from explicitly supplied, verified offline resources."""
import argparse
import json
import os
from pathlib import Path, PurePosixPath
import shutil
import subprocess
import tempfile
import zipfile

from companion.model_resources import load_components, resource_id, stage_checkpoint, unique_blobs, verify_checkpoint, verify_file

SOURCE = Path(__file__).resolve().parent
COMPANION_FILES = (
    "start-sidecar.ps1", "server.py", "quality_bridge.py", "quality-fields.json",
    "generation-models.json", "model_resources.py", "runtime_models.py", "results.py", "dataset.py", "training.py",
    "adaptations.py",
)
BOOTSTRAP = ("acestep-v15-turbo", "vae", "Qwen3-Embedding-0.6B")

def write_official_examples(archive: Path, engine: dict, destination: Path) -> None:
    verify_file(archive, {"byteLength": archive.stat().st_size, "sha256": engine["sourceArchiveSha256"]})
    prefix = f"ACE-Step-1.5-{engine['sourceCommit']}/examples"
    with zipfile.ZipFile(archive) as source:
        examples = {}
        for mode in ("simple_mode", "text2music"):
            pattern = f"{prefix}/{mode}/example_"
            examples[mode] = [json.loads(source.read(name)) for name in sorted(source.namelist())
                              if name.startswith(pattern) and name.endswith(".json")]
            if not examples[mode]:
                raise ValueError(f"No official examples for {mode}")
    destination.write_text(json.dumps(examples, ensure_ascii=False, indent=2) + "\n",
                           encoding="utf8", newline="\n")


def unpack(archive: Path, destination: Path) -> None:
    with zipfile.ZipFile(archive) as zipped:
        seen = set()
        for member in zipped.infolist():
            relative = PurePosixPath(member.filename)
            parts = relative.parts
            name = relative.as_posix().casefold()
            if (relative.is_absolute() or not parts or any(
                part in (".", "..") or part.endswith((".", " ")) or any(c in part for c in ':\\*?<>|"')
                for part in parts
            ) or name in seen):
                raise ValueError(f"Unsafe or duplicate resource member: {member.filename}")
            seen.add(name)
        zipped.extractall(destination)


def extend_runtime(runtime: Path, model_library: Path, model_ids: tuple[str, ...]) -> None:
    from filelock import FileLock

    catalog = runtime / "companion/model-catalog.json"
    components = load_components(catalog)
    manifest = json.loads(catalog.read_bytes())
    receipt_path = runtime / "resources.json"
    checkpoints = runtime / "resources/checkpoints"
    with FileLock(runtime / ".prepare-models.lock", timeout=0):
        receipt = json.loads(receipt_path.read_bytes())
        if receipt.get("engine") != manifest["engine"]:
            raise ValueError("Installed ACE-Step engine differs from its model catalog")
        existing = {item["id"]: item for item in receipt["resources"]}
        updated = dict(receipt["checkpointRevisions"])
        for name in dict.fromkeys(model_ids):
            component = components[name]
            destination = checkpoints / name
            if destination.exists():
                verify_checkpoint(destination, component)
            else:
                snapshot = model_library / name / component["revision"]
                with tempfile.TemporaryDirectory(dir=checkpoints, prefix=".model-") as staging:
                    staged = Path(staging)
                    stage_checkpoint(snapshot, staged, component, {}, blob_store=model_library / ".blobs")
                    (staged / name).rename(destination)
            updated[name] = component["revision"]
            for entry in component["files"]:
                identity = resource_id(entry)
                existing[identity] = {"id": identity, "sha256": entry["sha256"]}
        receipt.update(checkpointRevisions=updated, resources=list(existing.values()))
        with tempfile.TemporaryDirectory(dir=runtime, prefix=".receipt-") as staging:
            staged = Path(staging) / receipt_path.name
            staged.write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf8")
            staged.replace(receipt_path)


def prepare(
    python: Path,
    archives: Path,
    output: Path,
    model_library: Path,
    engine_wheel: Path,
    engine_source: Path | None,
    model_ids: tuple[str, ...] = (),
    *, distribution: Path | None = None,
) -> None:
    if output.exists():
        raise FileExistsError(f"Use a new managed runtime directory: {output}")
    subprocess.run([python, "-c", "import sys; assert sys.version_info[:2] == (3,12)"], check=True)
    resource_file = (distribution or SOURCE) / "resources.json"
    manifest = json.loads(resource_file.read_bytes())
    wheelhouse = next(entry for entry in manifest["resources"] if entry["id"] == "ace-wheelhouse-cu128")
    archive = archives / "acestep-wheelhouse-windows-x64-1.5.0.zip"
    components = load_components(resource_file)
    selected = [components[name] for name in dict.fromkeys((*BOOTSTRAP, *model_ids))]
    blobs = unique_blobs(selected)
    for component in selected:
        snapshot = model_library / component["id"] / component["revision"]
        verify_checkpoint(snapshot, component, verify_bytes=False)
    verify_file(archive, wheelhouse)
    verify_file(engine_wheel, {"byteLength": engine_wheel.stat().st_size, "sha256": manifest["engine"]["wheelSha256"]})

    with tempfile.TemporaryDirectory(dir=output.parent, prefix=".ace-runtime-") as temporary:
        stage = Path(temporary)
        resources = stage / "resources"
        unpack(archive, resources / "wheelhouse")
        staged_blobs = {}
        for component in selected:
            snapshot = model_library / component["id"] / component["revision"]
            stage_checkpoint(snapshot, resources / "checkpoints", component, staged_blobs,
                             blob_store=model_library / ".blobs")
        (stage / "companion").mkdir()
        examples = stage / "companion/examples.json"
        if distribution is not None:
            shutil.copyfile(distribution / "companion/examples.json", examples)
        else:
            write_official_examples(engine_source, manifest["engine"], examples)
        for name in COMPANION_FILES:
            shutil.copyfile((distribution or SOURCE) / "companion" / name, stage / "companion" / name)
        shutil.copyfile(resource_file, stage / "companion/model-catalog.json")
        locked_wheel = stage / "companion" / engine_wheel.name
        shutil.copyfile(engine_wheel, locked_wheel)
        subprocess.run([python, "-m", "venv", stage / "venv"], check=True)
        exe = stage / "venv/Scripts/python.exe"
        subprocess.run([exe, "-m", "pip", "--disable-pip-version-check", "install",
                        "--no-index", "--find-links", resources / "wheelhouse",
                        "torch==2.7.1+cu128", "torchvision==0.22.1+cu128",
                        "torchaudio==2.7.1+cu128", locked_wheel], check=True)
        subprocess.run([exe, "-c", "import torch; assert torch.cuda.is_available(); import acestep.api_server"],
                       check=True, env={**os.environ, "PYTHONUTF8":"1", "HF_HUB_OFFLINE":"1",
                                         "TRANSFORMERS_OFFLINE":"1"})
        receipt = {
            "schemaVersion": 1,
            "engine": manifest["engine"],
            "checkpointRevisions": {model["id"]: model["revision"] for model in selected},
            "resources": [
                {"id": wheelhouse["id"], "sha256": wheelhouse["sha256"]},
                *({"id": resource_id(entry), "sha256": entry["sha256"]} for entry in blobs.values()),
            ],
        }
        (stage / "resources.json").write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
        stage.rename(output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--model-library", type=Path, required=True)
    for option in ("python", "archives", "engine-wheel", "engine-source"):
        parser.add_argument(f"--{option}", type=Path)
    target = parser.add_mutually_exclusive_group(required=True)
    target.add_argument("--output", type=Path)
    target.add_argument("--add-to-runtime", type=Path)
    components = load_components(SOURCE / "resources.json")
    choices = parser.add_mutually_exclusive_group()
    choices.add_argument("--model", action="append", default=[], dest="model_ids", choices=components)
    choices.add_argument("--all", action="store_true")
    args = parser.parse_args()
    selected = tuple(components) if args.all else tuple(args.model_ids)
    if args.add_to_runtime:
        if not selected:
            parser.error("Select at least one model to add")
        extend_runtime(args.add_to_runtime.resolve(), args.model_library.resolve(), selected)
    else:
        if not all((args.python, args.archives, args.engine_wheel, args.engine_source)):
            parser.error("--output requires --python, --archives, --engine-wheel and --engine-source")
        prepare(args.python.resolve(), args.archives.resolve(), args.output.resolve(), args.model_library.resolve(),
                args.engine_wheel.resolve(), args.engine_source.resolve(), selected)
