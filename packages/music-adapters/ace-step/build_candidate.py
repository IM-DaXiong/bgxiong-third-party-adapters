"""Build and check the Windows x64 ACE-Step music candidate."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from urllib.parse import quote

from companion.model_resources import load_components, resource_id
from prepare_runtime import BOOTSTRAP, COMPANION_FILES, write_official_examples

SOURCE = Path(__file__).resolve().parent
PLUGIN = "local.music.acestep"
VERSION = "1.0.16"


def sha(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def write(path: Path, value) -> None:
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")


def compile_adapter(sdk_source: Path, destination: Path) -> None:
    target = SOURCE / "adapter/target"
    target.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".locked-sdk-", dir=target) as temporary:
        build = Path(temporary)
        for directory in ("adapter", "companion"):
            shutil.copytree(SOURCE / directory, build / directory,
                            ignore=shutil.ignore_patterns("target", "__pycache__"))
        shutil.copyfile(SOURCE / "resources.json", build / "resources.json")
        manifest = build / "adapter/Cargo.toml"
        text = manifest.read_text(encoding="utf8")
        relative = "../../../../../bgxiong-adapter-sdk"
        if text.count(relative) != 2:
            raise ValueError("ACE-Step SDK path dependencies changed")
        sdk_path = json.dumps(sdk_source.as_posix())[1:-1]
        manifest.write_text(text.replace(relative, sdk_path), encoding="utf8")
        environment = {**os.environ, "BGX_ACE_STEP_SDK_SOURCE": str(sdk_source), "CARGO_TARGET_DIR": str(target)}
        subprocess.run(["cargo", "build", "--offline", "--locked", "--release",
                        "--target", "wasm32-wasip2"], cwd=manifest.parent, env=environment, check=True)
        shutil.copyfile(target / "wasm32-wasip2/release/bgx_acestep_music.wasm", destination)


def build(sdk: Path, output: Path, engine_wheel: Path, engine_source: Path) -> None:
    repo = SOURCE.parents[2]
    standalone = repo.parent / "bgxiong-adapter-sdk"
    source_commit = subprocess.check_output(
        ["git", "-C", standalone, "rev-parse", "HEAD"], text=True
    ).strip()
    receipt = sdk / "build-receipt.json"
    build_id = json.loads(receipt.read_bytes())
    if build_id["dirty"] or build_id["sourceCommit"] != source_commit:
        raise ValueError("The standalone SDK source and build receipt differ")
    verifier = repo.parent / "bgxiong-ai-story/scripts/adapter-sdk-dependency.py"
    verified = json.loads(subprocess.check_output([sys.executable, verifier, "--inspect-artifact", sdk]))
    if output.exists():
        raise FileExistsError(output)
    resource_file = SOURCE / "resources.json"
    manifest = json.loads(resource_file.read_bytes())
    if sha(engine_wheel) != manifest["engine"]["wheelSha256"]:
        raise ValueError("Engine wheel does not match the locked upstream build")
    cli = Path(verified["cli"])
    runtime_sdk = sdk / "runtime/adapter-sdk-v2"
    worker = runtime_sdk / "bgx-adapter-v2-worker.exe"
    with tempfile.TemporaryDirectory(prefix=".ace-step-build-", dir=output.parent) as stage:
        root = Path(stage)
        runtime_package = root / "package"
        runtime_package.mkdir()
        wasm = runtime_package / "adapter.wasm"
        compile_adapter(Path(verified["sourceRoot"]), wasm)
        write(runtime_package / "manifest.json", {
            "schemaVersion":2,"pluginId":PLUGIN,"displayName":"ACE-Step 1.5",
            "version":VERSION,"protocolRange":{"min":2,"max":2},"requiredFeatures":[],
            "optionalFeatures":[],"language":"rust","entry":"adapter.wasm",
            "artifactSha256":sha(wasm),"publisherId":None,"publisherKeyId":None,
            "requestedCapabilities":{"endpointPolicy":["userConfigurable","allowPrivateNetwork"],
                "networkHosts":[],"allowPrivateNetwork":True,"auth":["none"],"mediaSlots":["audio"],
                "stateBytes":0,"embeddedHeaders":[]},
            "limits":{"memoryBytes":33554432,"fuel":100000000,"wallMs":180000,"outputBytes":2097152},
        })
        (runtime_package / "manifest.sha256").write_text(
            "".join(f"{sha(path)} {path.name}\n" for path in sorted(runtime_package.iterdir())),
            encoding="ascii", newline="\n"
        )
        check = subprocess.run([cli, "check", "--sdk", runtime_sdk, "--worker", worker,
                                "--project", runtime_package], capture_output=True, check=False)
        if check.returncode:
            raise RuntimeError(check.stdout.decode("utf-8") + check.stderr.decode("utf-8"))
        write(root / "sdk-check.json", json.loads(check.stdout))
        inventory = []
        sources = {name: SOURCE / "companion" / name for name in COMPANION_FILES}
        sources.update({"model-catalog.json": resource_file, engine_wheel.name: engine_wheel})
        sources = {f"companion/{name}": path for name, path in sources.items()}
        sources.update({name: SOURCE / name for name in
                        ("prepare_models.py", "prepare_runtime.py", "provision.py", "resources.json")})
        for name, source in sources.items():
            target = root / name
            target.parent.mkdir(exist_ok=True)
            shutil.copyfile(source, target)
            inventory.append({"path":target.relative_to(root).as_posix(),
                              "sha256":sha(target),"byteLength":str(target.stat().st_size)})
        examples = root / "companion/examples.json"
        write_official_examples(engine_source, manifest["engine"], examples)
        inventory.append({"path":examples.relative_to(root).as_posix(), "sha256":sha(examples),
                          "byteLength":str(examples.stat().st_size)})
        write(root / "companion-files.json", {"schemaVersion":1,"files":inventory})
        wheelhouse = next(entry for entry in manifest["resources"] if entry["id"] == "ace-wheelhouse-cu128")
        resources = {wheelhouse["id"]: {
            "id": wheelhouse["id"], "version": "1.5.0", "kind": "dependency",
            "sha256": wheelhouse["sha256"], "byteLength": wheelhouse["byteLength"],
            "source": {"kind": "download", "url": wheelhouse["source"]},
        }}
        components = load_components(resource_file)
        for component in components.values():
            for entry in component["files"]:
                identity = resource_id(entry)
                path = quote(entry["remotePath"], safe="/")
                url = f"{component['mirrors'][0]}/{component['repo']}/resolve/{component['revision']}/{path}"
                resources.setdefault(identity, {
                    "id": identity, "version": "1.5.0", "kind": "model",
                    "sha256": entry["sha256"], "byteLength": str(entry["byteLength"]),
                    "source": {"kind": "download", "url": url},
                })
        required = list(dict.fromkeys([
            wheelhouse["id"], *(resource_id(entry) for name in BOOTSTRAP for entry in components[name]["files"]),
        ]))
        write(root / "local-runtime.json", {
            "schemaVersion":1,"packageId":PLUGIN,"version":VERSION,"displayName":"ACE-Step 1.5",
            "adapter":{"path":"package/adapter.wasm","sha256":sha(wasm)},
            "runtimes":[{"id":"ace-step-win-x64","version":VERSION,"os":"windows","arch":"x86_64",
                         "code":{"path":"companion-files.json","sha256":sha(root/"companion-files.json")},
                         "executable":{"source":"code","path":"companion/start-sidecar.ps1"},
                         "pythonAbi":"cp312","concurrency":1,"device":"gpu","cancel":"none",
                         "readinessTimeoutMs":180000,"resourceIds":required}],
            "models":[{"modelId":component["id"],"runtimeId":"ace-step-win-x64",
                       "resourceIds":[resource_id(entry) for entry in component["files"]]}
                      for component in components.values() if component["kind"] != "dependency"],
            "resources":list(resources.values()),
        })
        shutil.copyfile(repo / "LICENSE", root / "LICENSE")
        shutil.copyfile(SOURCE / "README.md", root / "README.md")
        write(root / "build-receipt.json", {
            "schemaVersion":1,"pluginId":PLUGIN,"version":VERSION,
            "sdkSourceCommit":source_commit,"sdkReceiptSha256":sha(receipt),
            "adapterSha256":sha(wasm),"localRuntimeSha256":sha(root / "local-runtime.json"),
        })
        (root / "SHA256SUMS.txt").write_text("".join(
            f"{sha(path)}  {path.relative_to(root).as_posix()}\n"
            for path in sorted(root.rglob("*")) if path.is_file()
        ), encoding="ascii", newline="\n")
        root.rename(output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sdk-build", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--engine-wheel", type=Path, required=True)
    parser.add_argument("--engine-source", type=Path, required=True)
    args = parser.parse_args()
    build(args.sdk_build.resolve(), args.output.resolve(), args.engine_wheel.resolve(), args.engine_source.resolve())
