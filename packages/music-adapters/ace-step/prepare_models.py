"""Prepare revision-locked ACE-Step models in a Windows development model library."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import re
import shutil
import tempfile
import time
from urllib.parse import quote

from filelock import FileLock
import requests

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


def resume_offset(part: Path, size: int) -> int:
    if not part.exists():
        return 0
    length = part.stat().st_size
    return length if length <= size else 0


def transfer(url: str, part: Path, size: int) -> None:
    offset = resume_offset(part, size)
    if offset == size:
        return
    headers = {"Accept-Encoding": "identity"}
    if offset:
        headers["Range"] = f"bytes={offset}-"
    with requests.get(url, headers=headers, stream=True, timeout=(15, 90)) as response:
        response.raise_for_status()
        if response.status_code == 206:
            match = re.fullmatch(r"bytes (\d+)-(\d+)/(\d+)", response.headers.get("Content-Range", ""))
            if not match or tuple(map(int, match.groups())) != (offset, size - 1, size):
                raise ValueError("Server returned an unexpected byte range")
        elif response.status_code == 200:
            # A server ignoring Range must replace the partial file from byte zero.
            offset = 0
        else:
            raise ValueError(f"Unexpected download status: {response.status_code}")
        with part.open("ab" if offset else "wb") as stream:
            length = offset
            for chunk in response.iter_content(chunk_size=1024 * 1024):
                length += len(chunk)
                if length > size:
                    raise ValueError("Server returned extra resource bytes")
                stream.write(chunk)
    if length != size:
        raise ValueError("Resource transfer ended before the declared size")


def download_blob(store: Path, entry: dict, component: dict) -> None:
    digest = entry["sha256"]
    target = store / digest
    part = target.with_suffix(".part")
    size = int(entry["byteLength"])
    if part.exists() and part.stat().st_size == size and not valid_blob(part, entry):
        part.unlink()
    remote = quote(entry["remotePath"], safe="/")
    reference = f"{component['repo']}/resolve/{component['revision']}/{remote}"
    failure = None
    for attempt in range(3):
        for mirror in component["mirrors"]:
            try:
                offset = resume_offset(part, size)
                transfer(f"{mirror}/{reference}?download=true&offset={offset}&attempt={attempt}", part, size)
                if not valid_blob(part, entry):
                    part.unlink()
                    raise ValueError("Resource differs from the pinned SHA-256")
                part.replace(target)
                print(f"Verified {entry['path']} ({size} bytes)", flush=True)
                return
            except requests.RequestException as error:
                status = error.response.status_code if error.response is not None else None
                failure = f"{type(error).__name__}, HTTP status {status}" if status else type(error).__name__
            except ValueError as error:
                failure = str(error)
        time.sleep(attempt + 1)
    raise ValueError(f"Could not fetch {entry['path']}: {failure}")


def install_snapshot(library: Path, store: Path, component: dict, snapshot_ready: set[str]) -> None:
    destination = snapshot_path(library, component)
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=destination.parent, prefix=".checkpoint-") as stage:
        staging = Path(stage)
        for entry in component["files"]:
            relative = Path(entry["path"]).relative_to(component["id"])
            path = staging / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            os.link(store / entry["sha256"], path)
        verify_checkpoint(staging, component, verify_bytes=False)
        if destination.exists():
            # Replace damaged files only. Existing verified paths keep their inode.
            for entry in component["files"]:
                if entry["path"] in snapshot_ready:
                    continue
                relative = Path(entry["path"]).relative_to(component["id"])
                target = destination / relative
                target.parent.mkdir(parents=True, exist_ok=True)
                (staging / relative).replace(target)
            verify_checkpoint(destination, component, verify_bytes=False)
        else:
            staging.rename(destination)


def prepare(library: Path, components: list[dict], *, plan: bool, workers: int) -> None:
    library.mkdir(parents=True, exist_ok=True)
    with FileLock(library / ".prepare.lock", timeout=0):
        prepare_locked(library, components, plan=plan, workers=workers)


def prepare_locked(library: Path, components: list[dict], *, plan: bool, workers: int) -> None:
    store = library / ".blobs"
    blobs = unique_blobs(components)
    owners = {}
    local = {}
    verified_snapshots = set()
    for component in components:
        snapshot = snapshot_path(library, component)
        for entry in component["files"]:
            digest = entry["sha256"]
            owners.setdefault(digest, component)
            source = snapshot / Path(entry["path"]).relative_to(component["id"])
            if valid_blob(source, entry):
                local.setdefault(digest, source)
                verified_snapshots.add(entry["path"])

    reusable = {digest for digest, entry in blobs.items() if valid_blob(store / digest, entry)}
    missing = set(blobs).difference(local, reusable)
    # Space must also suffice if a server restarts a partial download, or its SHA is wrong.
    required = sum(int(blobs[digest]["byteLength"]) for digest in missing)
    available = shutil.disk_usage(library).free
    print(json.dumps({
        "components": len(components),
        "uniqueBytes": sum(int(entry["byteLength"]) for entry in blobs.values()),
        "bytesToDownload": sum(int(blobs[digest]["byteLength"])
            - resume_offset((store / digest).with_suffix(".part"), int(blobs[digest]["byteLength"]))
            for digest in missing),
        "requiredAdditionalBytes": required,
        "availableBytes": available,
    }), flush=True)
    if plan:
        return
    if available < required:
        raise ValueError(f"Insufficient space in {library}: need {required}, have {available}")
    store.mkdir(exist_ok=True)
    for digest, path in local.items():
        if digest not in reusable:
            target = store / digest
            with tempfile.TemporaryDirectory(dir=store, prefix=".reuse-") as stage:
                link = Path(stage) / digest
                os.link(path, link)
                link.replace(target)
    with ThreadPoolExecutor(max_workers=workers) as executor:
        downloads = [executor.submit(download_blob, store, blobs[digest], owners[digest])
                     for digest in sorted(missing, key=lambda digest: int(blobs[digest]["byteLength"]))]
        for download in downloads:
            download.result()
    for component in components:
        install_snapshot(library, store, component, verified_snapshots)


if __name__ == "__main__":
    components = load_components(CATALOG)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--library", type=Path, required=True)
    selection = parser.add_mutually_exclusive_group(required=True)
    selection.add_argument("--model", action="append", choices=components)
    selection.add_argument("--all", action="store_true")
    parser.add_argument("--plan", action="store_true")
    parser.add_argument("--workers", type=int, choices=range(1, 5), default=2)
    args = parser.parse_args()
    names = list(components) if args.all else list(dict.fromkeys(args.model))
    prepare(args.library.resolve(), [components[name] for name in names], plan=args.plan, workers=args.workers)
