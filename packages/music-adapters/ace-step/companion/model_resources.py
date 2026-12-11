"""Verify checkpoint directories and count the physical bytes needed to prepare them."""

import hashlib
import json
import os
import shutil
from pathlib import Path


def load_components(resources: Path) -> dict:
    catalog = json.loads(resources.read_bytes())["modelCatalog"]
    components = {entry["id"]: entry for entry in catalog["components"]}
    if len(components) != len(catalog["components"]):
        raise ValueError("Duplicate checkpoint identity")
    return components


def resource_id(entry: dict) -> str:
    return f"ace-model-{entry['sha256']}"


def verify_file(path: Path, entry: dict) -> None:
    if path.stat().st_size != int(entry["byteLength"]):
        raise ValueError(f"Unexpected resource length: {path}")
    with path.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    if digest != entry["sha256"]:
        raise ValueError(f"Unexpected resource digest: {path}")


def indexed_shards(index: Path) -> set[str]:
    mapping = json.loads(index.read_bytes()).get("weight_map")
    if not isinstance(mapping, dict) or not mapping:
        raise ValueError(f"Invalid checkpoint weight map: {index}")
    shards = set()
    for shard in mapping.values():
        if not isinstance(shard, str) or any(char in shard for char in "/\\:") or not shard.endswith(".safetensors"):
            raise ValueError(f"Invalid shard in checkpoint index: {index}")
        shards.add(shard)
    return shards


def verify_checkpoint(directory: Path, component: dict, *, verify_bytes=True) -> None:
    files = {}
    for entry in component["files"]:
        relative = Path(entry["path"]).relative_to(component["id"])
        if relative.is_absolute() or ".." in relative.parts or relative in files:
            raise ValueError(f"Invalid or duplicate checkpoint path: {entry['path']}")
        files[relative] = entry
        path = directory / relative
        if verify_bytes:
            verify_file(path, entry)
        elif path.stat().st_size != int(entry["byteLength"]):
            raise ValueError(f"Unexpected resource length: {path}")

    for name in files:
        if not name.name.endswith(".safetensors.index.json"):
            continue
        for shard in indexed_shards(directory / name):
            relative = name.parent / shard
            if relative not in files:
                raise ValueError(f"Unlisted checkpoint shard: {directory / relative}")


def unique_blobs(components) -> dict:
    blobs = {}
    for component in components:
        for entry in component["files"]:
            digest = entry["sha256"]
            previous = blobs.setdefault(digest, entry)
            if int(previous["byteLength"]) != int(entry["byteLength"]):
                raise ValueError(f"Inconsistent size for checkpoint blob: {digest}")
    return blobs


def stage_checkpoint(source: Path, checkpoints: Path, component: dict, blobs: dict,
                     *, blob_store: Path | None = None) -> None:
    """Place a verified snapshot into an unpublished runtime staging directory."""
    verify_checkpoint(source, component, verify_bytes=False)
    for entry in component["files"]:
        relative = Path(entry["path"])
        incoming = source / relative.relative_to(component["id"])
        target = checkpoints / relative
        digest = entry["sha256"]
        if target.is_file():
            verify_file(target, entry)
        else:
            target.parent.mkdir(parents=True, exist_ok=True)
            # Upstream reads model code and metadata from the runtime tree.
            # Give these mutable paths their own verified copy.
            if target.suffix != ".safetensors":
                shutil.copyfile(incoming, target)
                verify_file(target, entry)
                continue
            cached = blobs.get(digest)
            if cached is None:
                managed = blob_store / digest if blob_store is not None else None
                linked = False
                if managed is not None and managed.is_file() and incoming.samefile(managed):
                    try:
                        os.link(managed, target)
                        linked = True
                    except OSError:
                        pass
                if not linked:
                    shutil.copyfile(incoming, target)
                verify_file(target, entry)
            else:
                os.link(cached, target)
        if target.suffix == ".safetensors":
            blobs[digest] = target
    verify_checkpoint(checkpoints / component["id"], component, verify_bytes=False)
