"""Prepare revision-locked ACE-Step models from host-verified local blobs."""

import argparse
import json
import os
from pathlib import Path
import shutil
import tempfile

from filelock import FileLock

from companion.model_resources import load_components, unique_blobs, verify_checkpoint, verify_file

CATALOG = Path(__file__).with_name("resources.json")


def snapshot_path(library: Path, component: dict) -> Path:
    return library / component["id"] / component["revision"]


def valid_blob(path: Path, entry: dict) -> bool:
    try:
        verify_file(path, entry)
    except (FileNotFoundError, ValueError):
        return False
    return True


def install_snapshot(library: Path, store: Path, component: dict, snapshot_ready: set[str]) -> None:
    destination = snapshot_path(library, component)
    existing = destination.is_dir()
    pending = [entry for entry in component["files"] if not existing or entry["path"] not in snapshot_ready]
    if not pending:
        return
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=destination.parent, prefix=".checkpoint-") as stage:
        staging = Path(stage)
        for entry in pending:
            relative = Path(entry["path"]).relative_to(component["id"])
            path = staging / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            os.link(store / entry["sha256"], path)
        if existing:
            # Replace damaged files only. Existing verified paths keep their inode.
            for entry in pending:
                relative = Path(entry["path"]).relative_to(component["id"])
                target = destination / relative
                target.parent.mkdir(parents=True, exist_ok=True)
                (staging / relative).replace(target)
            verify_checkpoint(destination, component, verify_bytes=False)
        else:
            verify_checkpoint(staging, component, verify_bytes=False)
            staging.rename(destination)


def prepare(library: Path, components: list[dict], *, plan: bool, workers: int) -> None:
    library.mkdir(parents=True, exist_ok=True)
    with FileLock(library / ".prepare.lock", timeout=0):
        prepare_locked(library, components, plan=plan, workers=workers)


def prepare_locked(library: Path, components: list[dict], *, plan: bool, workers: int) -> None:
    del workers
    store = library / ".blobs"
    blobs = unique_blobs(components)
    local = {}
    verified_snapshots = set()
    for component in components:
        snapshot = snapshot_path(library, component)
        for entry in component["files"]:
            digest = entry["sha256"]
            source = snapshot / Path(entry["path"]).relative_to(component["id"])
            if valid_blob(source, entry):
                local.setdefault(digest, source)
                verified_snapshots.add(entry["path"])

    reusable = {digest for digest, entry in blobs.items() if valid_blob(store / digest, entry)}
    missing = set(blobs).difference(local, reusable)
    required = sum(int(blobs[digest]["byteLength"]) for digest in missing)
    available = shutil.disk_usage(library).free
    print(json.dumps({
        "components": len(components),
        "uniqueBytes": sum(int(entry["byteLength"]) for entry in blobs.values()),
        "bytesToDownload": required,
        "requiredAdditionalBytes": required,
        "availableBytes": available,
    }), flush=True)
    if plan:
        return
    if available < required:
        raise ValueError(f"Insufficient space in {library}: need {required}, have {available}")
    if missing:
        names = ", ".join(sorted(blobs[digest]["path"] for digest in missing))
        raise ValueError(f"Local model blobs missing: {names}")
    store.mkdir(exist_ok=True)
    for digest, path in local.items():
        if digest not in reusable:
            target = store / digest
            with tempfile.TemporaryDirectory(dir=store, prefix=".reuse-") as stage:
                link = Path(stage) / digest
                os.link(path, link)
                link.replace(target)
    ready = set(reusable) | set(local)
    pending_components = {component["id"]: component for component in components}

    def register_ready():
        for identity, component in list(pending_components.items()):
            if all(entry["sha256"] in ready for entry in component["files"]):
                install_snapshot(library, store, component, verified_snapshots)
                del pending_components[identity]

    register_ready()
    if pending_components:
        raise ValueError("Local model snapshots incomplete")


if __name__ == "__main__":
    components = load_components(CATALOG)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--library", type=Path, required=True)
    selection = parser.add_mutually_exclusive_group(required=True)
    selection.add_argument("--model", action="append", choices=components)
    selection.add_argument("--all", action="store_true")
    parser.add_argument("--plan", action="store_true")
    parser.add_argument("--workers", type=int, default=2)
    args = parser.parse_args()
    if args.workers < 1:
        parser.error("--workers must be positive")
    names = list(components) if args.all else list(dict.fromkeys(args.model))
    prepare(args.library.resolve(), [components[name] for name in names], plan=args.plan, workers=args.workers)
