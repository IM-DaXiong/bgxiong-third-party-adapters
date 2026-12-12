"""Assemble the checked SDK output without reconstructing its manifest."""
import hashlib
import json
import shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parent
REPO = ROOT.parents[2]
PLUGIN = "local.bgx.media-relay"


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    manifest = json.loads((ROOT / "manifest.json").read_bytes())
    caps = json.loads((ROOT / "src/capabilities.json").read_bytes())
    version = manifest["version"]
    if (manifest["pluginId"] != PLUGIN or caps["pluginId"] != PLUGIN
            or caps["pluginVersion"] != version or version != "0.1.2"
            or manifest["artifactSha256"] != digest(ROOT / "adapter.wasm")):
        raise ValueError("Build identity mismatch")
    hashes = {name: sha for sha, name in
              (line.split() for line in (ROOT / "manifest.sha256").read_text().splitlines())}
    if hashes != {name: digest(ROOT / name) for name in ["manifest.json", "adapter.wasm"]}:
        raise ValueError("Run SDK build and check first")
    envelope = json.loads((ROOT / "installation/adapter-install.template.json").read_bytes())
    envelope["manifestSha256"] = hashes["manifest.json"]
    output = REPO / "artifacts/current" / PLUGIN / version
    output.mkdir(parents=True, exist_ok=False)
    package = output / "package"
    package.mkdir()
    for name in [*hashes, "manifest.sha256"]:
        shutil.copyfile(ROOT / name, package / name)
    shutil.copyfile(REPO / "LICENSE", output / "LICENSE")
    shutil.copyfile(ROOT / "README.zh-CN.md", output / "README.md")
    (output / "adapter-install.json").write_bytes(
        (json.dumps(envelope, ensure_ascii=False, indent=2) + "\n").encode())
    print(PLUGIN, version, hashes["manifest.json"])


if __name__ == "__main__":
    main()
