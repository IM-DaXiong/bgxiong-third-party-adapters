"""Build the local Windows development candidate. No signing or publishing."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import tempfile
import zipfile

from host_config import host_config
from check import ROOT, PROJECT, build
from companion.inference import MODELS

COMPANION = ROOT / "companion"
LOCK = "requirements-win-cu128.lock"


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def write_json(path, value):
    path.write_bytes((json.dumps(value, ensure_ascii=False, indent=2) + "\n").encode())


def wheels(directories):
    available = {}
    for directory in directories:
        for file in directory.glob("*.whl"):
            name, version, _ = file.name.split("-", 2)
            key = name.lower().replace("_", "-") + "==" + version
            if key in available and digest(file) != digest(available[key]):
                raise ValueError("Ambiguous wheel " + key)
            available[key] = file
    return [available[line.lower().replace("_","-")] for line in
            (COMPANION / LOCK).read_text(encoding="ascii").splitlines()]


def archive(root, relative, files):
    path = root / relative
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=path.parent) as tmp:
        candidate = Path(tmp) / path.name
        with zipfile.ZipFile(candidate, "x") as out:
            for file in sorted(files, key=lambda f: f.name):
                info = zipfile.ZipInfo(file.name)
                info.file_size = file.stat().st_size
                with file.open("rb") as stream, out.open(info, "w") as target:
                    shutil.copyfileobj(stream, target, 1024 * 1024)
        sha = digest(candidate)
        if path.exists():
            if digest(path) != sha:
                raise FileExistsError(path)
        else:
            candidate.rename(path)
    return {"relativePath":relative, "sha256":sha, "bytes":path.stat().st_size,
            "requiredFiles":sorted(f.name for f in files)}


def package(args):
    build(args.sdk.resolve())
    manifest = json.loads((PROJECT / "manifest.json").read_bytes())
    plugin, version = manifest["pluginId"], manifest["version"]
    if plugin != "local.audio.vocalsep" or not re.fullmatch(r"\d+\.\d+\.\d+", version):
        raise ValueError("Unexpected development package")
    dest = ROOT.parents[2] / "artifacts/current" / plugin / version
    if dest.exists():
        raise FileExistsError(dest)
    base = f"runtimes/managed-speech/{plugin}/{version}"
    runtime, store = base + "/runtime", base + "/store"
    files = [COMPANION / name for name in ("start-sidecar.ps1", "sidecar_server.py", "inference.py", LOCK)]
    models = [args.models / name for name in MODELS.values()]
    models += [f.with_suffix(".yaml") for f in models]
    models += [args.models / name for name in ("download_checks.json","mdx_model_data.json","vr_model_data.json")]
    artifacts = []
    for name, target, inputs in (("runtime", runtime, files), ("models", store+"/models", models),
                                 ("wheels", store+"/wheels", wheels(args.wheels))):
        relative = f"managed-speech/{plugin}/{version}/{plugin}-{version}-{name}.zip"
        record = archive(args.offline, relative, inputs)
        artifacts.append(dict(record, id=name, target=target))
        print(name, record["bytes"], record["sha256"], flush=True)
    config = dict(schemaVersion=1, version=version, pluginId=plugin, pluginVersion=version,
                  adapterSha256=manifest["artifactSha256"], runtimeRoot=runtime, storeRoot=store,
                  managedPython="runtimes/python/3.12.13-20260310/python.exe",
                  launcher="start-sidecar.ps1", hostConfig=base+"/host-config.speechManaged.json",
                  dependencyRequirements=runtime+"/"+LOCK, dependencyMarker=runtime+"/.venv/.installed",
                  dependencyPython=runtime+"/.venv/Scripts/python.exe", artifacts=artifacts)
    envelope = dict(schemaVersion=1, packageDirectory="adapter-pack",
                    manifestSha256=digest(PROJECT / "manifest.json"), authentication={"source":"none"},
                    managedMediaProbe=False, hostConfig=host_config("http://127.0.0.1:18771", "catalog-only"))
    dest.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dest.parent) as tmp:
        staging = Path(tmp) / version
        guest = staging / "adapter-pack"
        guest.mkdir(parents=True)
        for name in ("manifest.json", "manifest.sha256"):
            shutil.copyfile(PROJECT / name, guest / name)
        shutil.copyfile(PROJECT / "target/wasm32-wasip2/release/bgx_vocal_separation.wasm", guest / "adapter.wasm")
        shutil.copyfile(ROOT / "prepare-resources.ps1", staging / "prepare-resources.ps1")
        write_json(staging / "provisioning.json", config)
        write_json(staging / "adapter-install.json", envelope)
        staging.rename(dest)
    print(dest)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    for arg in ("sdk", "offline", "models"):
        parser.add_argument("--"+arg, type=Path, required=True)
    parser.add_argument("--wheels", nargs="+", type=Path, required=True)
    package(parser.parse_args())
