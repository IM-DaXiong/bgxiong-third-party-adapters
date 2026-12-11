"""Provision the verified ACE-Step distribution from online or offline model snapshots."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile

from companion.model_resources import load_components, verify_file
from prepare_runtime import BOOTSTRAP, prepare


DISTRIBUTION = Path(__file__).resolve().parent
CATALOG = DISTRIBUTION / "resources.json"
BOOTSTRAP_WHEELS = {"requests", "certifi", "charset_normalizer", "idna", "urllib3", "filelock"}


def prepare_snapshots(archive: Path, library: Path, names: list[str]) -> None:
    # Only the downloader's small dependencies are needed before the engine exists.
    with tempfile.TemporaryDirectory(dir=archive.parent, prefix=".ace-download-tools-") as temp:
        wheels = Path(temp)
        with zipfile.ZipFile(archive) as zipped:
            for entry in zipped.infolist():
                name = Path(entry.filename).name
                if name.endswith(".whl") and name.split("-", 1)[0] in BOOTSTRAP_WHEELS:
                    (wheels / name).write_bytes(zipped.read(entry))
        packages = wheels / "packages"
        subprocess.run([sys.executable, "-I", "-m", "pip", "--disable-pip-version-check", "install",
                        "--ignore-installed", "--no-index", "--find-links", wheels, "--target", packages,
                        "requests", "filelock"], check=True)
        subprocess.run([sys.executable, "-s", "-X", "utf8", DISTRIBUTION / "prepare_models.py", "--library", library,
                        *(arg for name in names for arg in ("--model", name))],
                       check=True, env={**os.environ, "PYTHONPATH": str(packages), "PYTHONNOUSERSITE": "1"})


def main() -> None:
    components = load_components(CATALOG)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--library", required=True, type=Path)
    parser.add_argument("--archives", required=True, type=Path)
    parser.add_argument("--runtime", required=True, type=Path)
    parser.add_argument("--model", action="append", choices=components, default=[])
    parser.add_argument("--all", action="store_true")
    parser.add_argument("--offline", action="store_true")
    args = parser.parse_args()
    names = list(components) if args.all else list(dict.fromkeys((*BOOTSTRAP, *args.model)))
    manifest = json.loads(CATALOG.read_bytes())
    resource = next(item for item in manifest["resources"] if item["id"] == "ace-wheelhouse-cu128")
    archive = args.archives / "acestep-wheelhouse-windows-x64-1.5.0.zip"
    if not args.offline or not args.runtime.exists():
        verify_file(archive, resource)
    if not args.offline:
        prepare_snapshots(archive, args.library, names)
    if args.runtime.exists():
        python = args.runtime / "venv/Scripts/python.exe"
        subprocess.run([python, "-E", "-s", "-X", "utf8", DISTRIBUTION / "prepare_runtime.py",
                        "--model-library", args.library, "--add-to-runtime", args.runtime,
                        *(arg for name in names for arg in ("--model", name))], check=True)
    else:
        wheel, = (DISTRIBUTION / "companion").glob("ace_step-*.whl")
        prepare(Path(sys.executable), args.archives, args.runtime, args.library,
                wheel, None, tuple(names), distribution=DISTRIBUTION)


if __name__ == "__main__":
    main()
