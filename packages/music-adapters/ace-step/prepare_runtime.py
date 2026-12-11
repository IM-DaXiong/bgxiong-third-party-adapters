"""Prepare a new ACE-Step runtime from explicitly supplied, verified offline resources."""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import shutil
import subprocess
import tempfile
import zipfile

SOURCE = Path(__file__).resolve().parent
ARCHIVES = {
    "ace-wheelhouse-cu128": ("acestep-wheelhouse-windows-x64-1.5.0.zip", "wheelhouse"),
    "ace-turbo-checkpoints": ("acestep-checkpoints-openbox-1.5.0.zip", "checkpoints"),
}


def verify(path: Path, entry: dict) -> None:
    if path.stat().st_size != int(entry["byteLength"]):
        raise ValueError(f"Unexpected resource length: {path.name}")
    with path.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    if digest != entry["sha256"]:
        raise ValueError(f"Unexpected resource digest: {path.name}")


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


def prepare(python: Path, archives: Path, base: Path | None, output: Path, xl_sft: Path | None = None) -> None:
    if output.exists():
        raise FileExistsError(f"Use a new managed runtime directory: {output}")
    subprocess.run([python, "-c", "import sys; assert sys.version_info[:2] == (3,12)"], check=True)
    entries = json.loads((SOURCE / "resources.json").read_bytes())["resources"]
    verified = {}
    for entry in entries:
        if entry["kind"] == "zip":
            filename, _ = ARCHIVES[entry["id"]]
            path = archives / filename
        else:
            target = PurePosixPath(entry["target"])
            model_root = {"acestep-v15-base": base, "acestep-v15-xl-sft": xl_sft}[target.parent.name]
            if model_root is None:
                continue
            path = model_root / target.name
        verify(path, entry)
        verified[entry["id"]] = path

    with tempfile.TemporaryDirectory(dir=output.parent, prefix=".ace-runtime-") as temporary:
        stage = Path(temporary)
        resources = stage / "resources"
        for entry in entries:
            path = verified.get(entry["id"])
            if path is None:
                continue
            if entry["kind"] == "zip":
                unpack(path, resources / ARCHIVES[entry["id"]][1])
            else:
                target = resources / entry["target"]
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(path, target)
                verify(target, entry)
        (stage / "companion").mkdir()
        for name in ("start-sidecar.ps1", "server.py"):
            shutil.copyfile(SOURCE / "companion" / name, stage / "companion" / name)
        subprocess.run([python, "-m", "venv", stage / "venv"], check=True)
        exe = stage / "venv/Scripts/python.exe"
        subprocess.run([exe, "-m", "pip", "--disable-pip-version-check", "install",
                        "--no-index", "--find-links", resources / "wheelhouse",
                        "torch==2.7.1+cu128", "torchvision==0.22.1+cu128",
                        "torchaudio==2.7.1+cu128", "ace-step==1.5.0"], check=True)
        subprocess.run([exe, "-c", "import torch; assert torch.cuda.is_available(); import acestep.api_server"],
                       check=True, env={**os.environ, "PYTHONUTF8":"1", "HF_HUB_OFFLINE":"1",
                                         "TRANSFORMERS_OFFLINE":"1"})
        (stage / "resources.json").write_text(json.dumps({"schemaVersion":1,"resources":[
            {"id":e["id"],"sha256":e["sha256"]} for e in entries if e["id"] in verified
        ]}, indent=2) + "\n", encoding="utf-8")
        stage.rename(output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("python", "archives", "output"):
        parser.add_argument(f"--{option}", type=Path, required=True)
    parser.add_argument("--base", type=Path)
    parser.add_argument("--xl-sft", type=Path)
    args = parser.parse_args()
    prepare(args.python.resolve(), args.archives.resolve(), args.base.resolve() if args.base else None, args.output.resolve(), args.xl_sft)
