"""Build and verify both Seed Audio installable packages from the shared SDK contract."""

import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
PROFILES = {
    "10": ("seed-audio-1.0", "openspeech.bytedance.com", "custom-header",
           {"std/speech.synthesize": 3, "std/speech.voice.enroll": 3}),
    "15": ("doubao-seed-audio-1-5-261128", "ark.cn-beijing.volces.com", "bearer",
           {"std/speech.synthesize": 3, "std/speech.separate": 2,
            "std/speech.dub": 2, "std/speech.voice.enroll": 3, "std/speech.voice.delete": 1,
            "std/speech.voices.list": 2, "std/speech.voice.get": 1}),
}


def load(path):
    return json.loads(path.read_text(encoding="utf-8"))


def write(path, value):
    path.write_bytes((json.dumps(value, ensure_ascii=False, indent=2) + "\n").encode())


def run(*args, cwd=None):
    subprocess.run([str(arg) for arg in args], cwd=cwd, check=True)


def capabilities(project, sdk, model, plugin, version, operations):
    contract = load(sdk / "profiles/speech-v1/fixtures/capability.json")
    contract["modelIds"] = [model]
    # These guests use a fixed provider origin. The linked account may add
    # endpointBaseUrl to the binding without changing the adapter's inputs.
    config_schema_id = f"https://bgxiong.local/vendor-adapter/v2/{plugin}/configuration.schema.json"
    config_schema = json.dumps({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": config_schema_id,
        "type": "object",
        "properties": {"endpointBaseUrl": {"type": "string", "pattern": "^https://"}},
        "additionalProperties": False,
    }, indent=2) + "\n"
    config_ref = {"id": config_schema_id, "digest": hashlib.sha256(config_schema.encode()).hexdigest()}
    contract["configurationSchema"] = config_ref
    contract["schemas"].append({**config_ref, "schemaJson": config_schema})
    contract["operations"] = [op for op in contract["operations"]
                              if operations.get(op["id"]) == op["version"]]
    if len(contract["operations"]) != len(operations):
        raise ValueError("SDK lacks the required Seed Audio operation versions")
    formats = {
        "std/speech.synthesize": ["raw_audio", "subtitle_srt"] if plugin.endswith("-10")
            else ["raw_audio", "subtitle_srt", "subtitle_jsonl"],
        "std/speech.separate": ["raw_audio"],
        "std/speech.dub": ["raw_audio", "subtitle_srt", "subtitle_jsonl",
                           "source_subtitle_srt", "source_subtitle_jsonl"],
    }
    for operation in contract["operations"]:
        operation["outputSlots"].extend({
            "role": role, "kind": "file", "minCount": 0,
            "maxCount": 6 if operation["id"] == "std/speech.separate" else 1,
        } for role in formats.get(operation["id"], []))
    write(project / "src/capabilities.json", {
        "schemaVersion": 2, "pluginId": plugin, "pluginVersion": version,
        "capabilityContracts": [contract],
    })


def build(args, code):
    model, origin, auth, operations = PROFILES[code]
    source = HERE / f"seed-audio-{code}"
    plugin = f"local.bgx.seed-audio-{code}"
    version = tomllib.loads((source / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    destination = ROOT / "artifacts/current" / plugin / version
    if destination.exists():
        raise FileExistsError(f"Version already exists: {destination}")
    capabilities(source, args.sdk, model, plugin, version, operations)
    generated = source / "vendor-sdk/sdk/rust/src/generated.rs"
    shutil.copyfile(args.sdk / "sdk/rust/src/generated.rs", generated)
    with tempfile.TemporaryDirectory(prefix=f"seed-audio-{code}-") as staging:
        stage = Path(staging)
        project = stage / "project"
        project.mkdir()
        for name in ("Cargo.toml", "Cargo.lock"):
            shutil.copyfile(source / name, project / name)
        for name in ("src", "vendor-sdk"):
            shutil.copytree(source / name, project / name)
        shutil.copytree(HERE / "seed-audio-common", stage / "seed-audio-common")
        envelope = load(source / "installation/adapter-install.template.json")
        origins = envelope["hostConfig"]["network"]["origins"]
        envelope["hostConfig"]["configuration"] = {}
        write(project / "manifest.json", {
            "schemaVersion": 2, "pluginId": plugin, "version": version,
            "displayName": f"豆包 Seed Audio {code[0]}.{code[1]}",
            "protocolRange": {"min": 2, "max": 2}, "requiredFeatures": [],
            "optionalFeatures": [], "language": "rust", "entry": "adapter.wasm",
            "artifactSha256": "0" * 64, "publisherId": None, "publisherKeyId": None,
            "requestedCapabilities": {
                "endpointPolicy": ["staticHosts"],
                "networkHosts": [item.removeprefix("https://") for item in origins],
                "allowPrivateNetwork": False, "auth": [auth],
                "mediaSlots": ["audio", "image", "file"] + (["video"] if code == "15" else []),
                "stateBytes": 0, "embeddedHeaders": [],
            },
            "limits": {"memoryBytes": 536870912, "fuel": 5000000000,
                       "wallMs": 900000, "outputBytes": 33554432},
        })
        try:
            run(args.cli, "build", "--sdk", args.sdk, "--project", project)
        except subprocess.CalledProcessError:
            log = project / ".bgx-sdk/logs/build.log"
            if log.is_file():
                print(log.read_text(encoding="utf-8", errors="replace")[-12000:])
            raise
        checked_sdk = stage / "sdk"
        shutil.copytree(args.sdk, checked_sdk)
        checked_worker = checked_sdk / args.worker.name
        shutil.copyfile(args.worker, checked_worker)
        run(args.cli, "check", "--sdk", checked_sdk, "--worker", checked_worker, "--project", project)
        install = stage / "install"
        install.mkdir()
        package = install / "package"
        run(args.cli, "pack", "--sdk", args.sdk, "--project", project, "--out", package)
        envelope["manifestSha256"] = hashlib.sha256((package / "manifest.json").read_bytes()).hexdigest()
        write(install / "adapter-install.json", envelope)
        for name in ("tts-bundle.json", "model-presentation.json"):
            shutil.copyfile(source / name, install / name)
        shutil.copyfile(source / "README.md", install / "README.txt")
        shutil.copyfile(ROOT / "LICENSE", install / "LICENSE")
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copytree(install, destination)
    print(f"{plugin}@{version}: {destination}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sdk", required=True, type=lambda value: Path(value).resolve(strict=True))
    parser.add_argument("--cli", required=True, type=lambda value: Path(value).resolve(strict=True))
    parser.add_argument("--worker", required=True, type=lambda value: Path(value).resolve(strict=True))
    parser.add_argument("--model", choices=PROFILES, action="append")
    args = parser.parse_args()
    for code in args.model or PROFILES:
        build(args, code)


if __name__ == "__main__":
    main()
