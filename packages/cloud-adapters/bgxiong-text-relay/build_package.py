"""Assemble the checked SDK output without reconstructing its manifest."""
import argparse
import hashlib
import json
import shutil
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent
REPO = ROOT.parents[2]
PLUGIN = "local.bgx.text-relay"


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--sync-schema", action="store_true",
                        help="Refresh the embedded input schema before SDK build; do not package")
    args = parser.parse_args()
    manifest = json.loads((ROOT / "manifest.json").read_bytes())
    caps_file = ROOT / "src/capabilities.json"
    caps = json.loads(caps_file.read_bytes())
    cargo = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf8"))["package"]
    lock = tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf8"))
    version = manifest["version"]
    if (manifest["pluginId"] != PLUGIN or caps["pluginId"] != PLUGIN
            or caps["pluginVersion"] != version or cargo["version"] != version
            or [p["version"] for p in lock["package"] if p["name"] == cargo["name"]] != [version]):
        raise ValueError("Build identity mismatch")
    contract, = caps["capabilityContracts"]
    op, = contract["operations"]
    schema = json.loads((ROOT / "schemas/input.schema.json").read_bytes())
    resource, = (s for s in contract["schemas"] if s["id"] == schema["$id"])
    encoded = json.dumps(schema, ensure_ascii=False, separators=(",", ":"))
    sha = hashlib.sha256(encoded.encode()).hexdigest()
    if args.sync_schema:
        resource.update(schemaJson=encoded, digest=sha)
        op["inputSchema"] = {"id": schema["$id"], "digest": sha}
        caps_file.write_bytes((json.dumps(caps, ensure_ascii=False, indent=2) + "\n").encode())
        print(PLUGIN, version, sha)
        return
    if (resource["schemaJson"] != encoded or resource["digest"] != sha
            or op["inputSchema"] != {"id": schema["$id"], "digest": sha}
            or manifest["artifactSha256"] != digest(ROOT / "adapter.wasm")):
        raise ValueError("Schema or WASM mismatch")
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
