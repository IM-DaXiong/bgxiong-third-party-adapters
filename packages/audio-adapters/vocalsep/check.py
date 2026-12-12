"""Build the guest and verify it using an explicitly prepared SDK runtime."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parent
PROJECT = ROOT / "adapter"


def build(runtime):
    subprocess.run(["cargo", "build", "--release", "--offline", "--locked", "--target", "wasm32-wasip2"], cwd=PROJECT, check=True)
    artifact = PROJECT / "target/wasm32-wasip2/release/bgx_vocal_separation.wasm"
    caps = json.loads((PROJECT / "src/capabilities.json").read_bytes())
    version = tomllib.loads((PROJECT / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    manifest = json.loads((PROJECT / "manifest.json").read_bytes())
    if (version != manifest["version"] or caps["pluginVersion"] != version
            or caps["pluginId"] != manifest["pluginId"]):
        raise ValueError("Adapter identity mismatch")
    digest = hashlib.sha256(artifact.read_bytes()).hexdigest()
    if digest != manifest["artifactSha256"]:
        raise ValueError(f"Unreviewed guest hash {digest}")
    with tempfile.TemporaryDirectory() as temp:
        folder = Path(temp)
        for file in ("manifest.json", "manifest.sha256"):
            shutil.copyfile(PROJECT / file, folder / file)
        shutil.copyfile(artifact, folder / "adapter.wasm")
        subprocess.run([runtime / "bgx-adapter-v2.exe", "check", "--sdk", runtime / "adapter-sdk-v2",
                        "--worker", runtime / "adapter-sdk-v2/bgx-adapter-v2-worker.exe",
                        "--project", folder], check=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--runtime", type=Path, required=True)
    build(parser.parse_args().runtime.resolve())
