"""Startup checks for an already prepared, isolated Breeze resource set. No installation."""
from __future__ import annotations

import importlib.metadata
import json
import os
from pathlib import Path
import re
import sys


def pinned_packages(lock: Path) -> dict[str, str]:
    packages = {}
    for row in lock.read_text(encoding="utf-8-sig").splitlines():
        name, eq, version = row.strip().partition("==")
        if not eq or not version or normalize(name) in packages:
            raise ValueError("invalid Breeze dependency lock")
        packages[normalize(name)] = version
    if not packages:
        raise ValueError("empty Breeze dependency lock")
    return packages


def normalize(name):
    return re.sub("[-_.]+", "-", name).lower()


def check_packages(lock: Path, packages: Path) -> None:
    found = {normalize(p.name): p.version for p in
             importlib.metadata.distributions(path=[str(packages)]) if p.name}
    missing = [key for key, version in pinned_packages(lock).items() if found.get(key) != version]
    if missing:
        raise RuntimeError("Breeze dependency version mismatch: " + ", ".join(missing))


def check_files(root: Path, required: list[str]) -> None:
    for name in required:
        path = root / name
        if not path.is_file() or not path.resolve().is_relative_to(root.resolve()) or not path.stat().st_size:
            raise FileNotFoundError("Missing Breeze resource: " + name)


def configure() -> tuple[Path, str]:
    """Bind state to this installation only. A catalog probe does not execute this entry."""
    runtime = Path(__file__).resolve().parent
    store = Path(os.environ["BGX_TTS_STORE_ROOT"])
    instance = os.environ["BGX_MANAGED_INSTANCE_ID"]
    if not store.is_absolute() or store.name != "resources" or not instance.strip():
        raise RuntimeError("Missing managed resource binding")
    if not 0 < int(os.environ["BGX_TTS_SIDECAR_PORT"]) < 65536:
        raise RuntimeError("Invalid managed port")
    if sys.version_info[:2] != (3, 12) or not Path(sys.executable).resolve().is_relative_to(
        (store / "python").resolve()
    ):
        raise RuntimeError("Breeze needs the selected Python resource")
    check_packages(runtime / "requirements.lock.txt", Path(sys.executable).parent / "Lib/site-packages")
    checks = json.loads((runtime / "required-files.json").read_bytes())
    for target, required in checks.items():
        check_files(store / target, required)
    # The selected store is authoritative. Do not inherit a model override, user
    # site, or a different application's SoX executable.
    os.environ.pop("BGX_BREEZE_CHECKPOINTS", None)
    safe_path = [store / "sox", Path(sys.executable).parent]
    if os.environ.get("SystemRoot"):
        safe_path.append(Path(os.environ["SystemRoot"]) / "System32")
    os.environ.update(HF_HUB_OFFLINE="1", TRANSFORMERS_OFFLINE="1", MODELSCOPE_OFFLINE="1",
                      PATH=os.pathsep.join(map(str, safe_path)))
    state = store.parent / "state"
    state.mkdir(exist_ok=True)
    if state.resolve().parent != store.parent.resolve():
        raise RuntimeError("Invalid Breeze state binding")
    return state, instance
