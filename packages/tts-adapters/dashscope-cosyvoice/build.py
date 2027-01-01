"""Build a development-only V2 package from one staged SDK. No signing or publishing."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
import tomllib
import zipfile

HERE = Path(__file__).resolve().parent
SHARED = runpy.run_path(str(HERE.parent / "build-seed-audio.py"))
load, write = SHARED["load"], SHARED["write"]
PLUGIN = "local.bgx.dashscope-cosyvoice"
VERSION = tomllib.loads((HERE / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
OPERATIONS = {
    "std/speech.synthesize": (3, "语音合成"),
    "std/speech.voices.list": (2, "列出系统音色"),
    "std/speech.voice.get": (1, "查询专属音色"),
    "std/speech.voice.delete": (1, "删除专属音色"),
}


def contract(sdk, models):
    spec = load(sdk / "profiles/speech-v1/fixtures/capability.json")
    spec["modelIds"] = list(models)
    spec["operations"] = [op for op in spec["operations"]
                          if OPERATIONS.get(op["id"], (None,))[0] == op["version"]]
    if len(spec["operations"]) != len(OPERATIONS):
        raise ValueError("Required speech operations are not available in the selected SDK")
    for op in spec["operations"]:
        op["label"] = OPERATIONS[op["id"]][1]
        op["mediaSlots"] = []
        op["outputSlots"] = [slot for slot in op["outputSlots"] if slot["role"] == "audio"]
    key = f"https://bgxiong.local/vendor-adapter/v2/{PLUGIN}/configuration.schema.json"
    schema = json.dumps({
        "$schema": "https://json-schema.org/draft/2020-12/schema", "$id": key, "type": "object",
        "properties": {"endpointBaseUrl": {"type": "string", "pattern": "^https://"}},
        "additionalProperties": False,
    }, separators=(",", ":"))
    ref = {"id": key, "digest": hashlib.sha256(schema.encode()).hexdigest()}
    spec["configurationSchema"] = ref
    spec["schemas"].append({**ref, "schemaJson": schema})
    return {"schemaVersion": 2, "pluginId": PLUGIN, "pluginVersion": VERSION, "capabilityContracts": [spec]}


def bundle(models):
    voices = load(HERE / "src/voices.json")
    if len({v["id"] for v in voices}) != len(voices) or any(set(v["models"]) - set(models) for v in voices):
        raise ValueError("Duplicate voice or unknown model")
    rows = []
    for model in models:
        presets = [{"name": v["labelZh"], **v} for v in voices if model in v["models"]]
        speech = {
            "schemaVersion": 1,
            "modes": [{"mode": mode, "support": "supported" if mode == "plain" else "unsupported"}
                      for mode in ("plain", "voice_design", "reference_clone", "voice_enroll")],
            "fields": [{"pointer": key, "support": "supported"} for key in ("/text", "/voiceId", "/instruction")],
            "requirements": [{"mode": "plain", "field": "/voiceId", "reason": "model_requires_voice"}],
            "outputMimeTypes": ["audio/mpeg"],
        }
        row = {"modelId": model, "speech": speech}
        if presets:
            row["voiceCatalog"] = {"voices": presets, "tags": []}
        rows.append(row)
    return {"models": rows}


def check_sources(sdk, generate=False):
    models = load(HERE / "model-presentation.json")
    caps = contract(sdk, models)
    for path, data in [(HERE / "src/capabilities.json", caps), (HERE / "tts-bundle.json", bundle(models))]:
        if generate:
            write(path, data)
        if load(path) != data:
            raise ValueError(f"Stale generated file: {path.name}")
    return caps


def build(args):
    sdk = args.batch / "source"
    args.cli = args.batch / "runtime/bgx-adapter-v2.exe"
    args.worker = args.batch / "runtime/adapter-sdk-v2/bgx-adapter-v2-worker.exe"
    caps = check_sources(sdk, args.write_contracts)
    if args.contracts_only:
        return
    os.environ["CARGO_NET_OFFLINE"] = "true"
    envelope = load(HERE / "installation/adapter-install.template.json")
    with tempfile.TemporaryDirectory(prefix="dashscope-cosyvoice-") as tmp:
        stage = Path(tmp)
        project = stage / "project"
        project.mkdir()
        shutil.copytree(HERE / "src", project / "src")
        shutil.copyfile(HERE / "Cargo.lock", project / "Cargo.lock")
        (project / "Cargo.toml").write_bytes((HERE / "Cargo.toml").read_bytes().replace(
            b"../../../../bgxiong-adapter-sdk/templates/rust/vendor-sdk", b"vendor-sdk"))
        shutil.copytree(sdk / "templates/rust/vendor-sdk", project / "vendor-sdk")
        write(project / "manifest.json", {
            "schemaVersion": 2, "pluginId": PLUGIN, "version": VERSION,
            "displayName": "阿里百炼 · 千问音频 3.0 与 CosyVoice",
            "protocolRange": {"min": 2, "max": 2}, "requiredFeatures": [], "optionalFeatures": [],
            "language": "rust", "entry": "adapter.wasm", "artifactSha256": "0" * 64,
            "publisherId": None, "publisherKeyId": None,
            "requestedCapabilities": {
                "endpointPolicy": ["userConfigurable"], "networkHosts": [], "allowPrivateNetwork": False,
                "auth": ["bearer"], "mediaSlots": ["audio", "file"], "stateBytes": 0, "embeddedHeaders": [],
            },
            "limits": {"memoryBytes": 536870912, "fuel": 5000000000,
                       "wallMs": 900000, "outputBytes": 33554432},
        })
        run = SHARED["run"]
        try:
            run(args.cli, "build", "--sdk", sdk, "--project", project)
        except subprocess.CalledProcessError:
            log = project / ".bgx-sdk/logs/build.log"
            if log.is_file():
                print(log.read_text(encoding="utf-8", errors="replace")[-6000:])
            raise
        check = (args.cli, "check", "--sdk", args.worker.parent, "--worker", args.worker, "--project")
        run(*check, project)
        install = stage / "install"
        install.mkdir()
        package = install / "package"
        run(args.cli, "pack", "--sdk", sdk, "--project", project, "--out", package)
        run(*check, package)
        envelope["manifestSha256"] = hashlib.sha256((package / "manifest.json").read_bytes()).hexdigest()
        write(install / "adapter-install.json", envelope)
        for name in ("tts-bundle.json", "model-presentation.json"):
            shutil.copyfile(HERE / name, install / name)
        shutil.copyfile(HERE / "README.md", install / "README.txt")
        shutil.copyfile(HERE.parents[2] / "LICENSE", install / "LICENSE")
        SHARED["check_caps"](args, stage, envelope["hostConfig"], caps)
        if args.candidate:
            target = HERE / "target" / f"{PLUGIN}-{VERSION}.zip"
            target.parent.mkdir(exist_ok=True)
            with zipfile.ZipFile(target, "w", compression=zipfile.ZIP_DEFLATED) as archive:
                for path in sorted(install.rglob("*")):
                    if path.is_file():
                        archive.write(path, path.relative_to(install).as_posix())
            print(target, hashlib.sha256(target.read_bytes()).hexdigest())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--batch", type=lambda p: Path(p).resolve(strict=True), required=True,
                        help="SDK artifact directory containing source/ and runtime/")
    parser.add_argument("--write-contracts", action="store_true")
    parser.add_argument("--contracts-only", action="store_true")
    parser.add_argument("--candidate", action="store_true", help="write only to the local target directory")
    build(parser.parse_args())
