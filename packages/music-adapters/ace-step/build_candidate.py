"""Build and check the Windows x64 ACE-Step music candidate."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

SOURCE = Path(__file__).resolve().parent
PLUGIN = "local.music.acestep"
VERSION = "1.0.7"


def sha(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def write(path: Path, value) -> None:
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")


def build(sdk: Path, output: Path) -> None:
    repo = SOURCE.parents[2]
    standalone = repo.parent / "bgxiong-adapter-sdk"
    source_commit = subprocess.check_output(
        ["git", "-C", standalone, "rev-parse", "HEAD"], text=True
    ).strip()
    receipt = sdk / "build-receipt.json"
    build_id = json.loads(receipt.read_bytes())
    if build_id["dirty"] or build_id["sourceCommit"] != source_commit:
        raise ValueError("The standalone SDK source and build receipt differ")
    sdk_status = subprocess.check_output(["git", "-C", standalone, "status", "--porcelain"], text=True)
    if sdk_status.strip():
        raise ValueError("The standalone SDK source has working changes")
    if output.exists():
        raise FileExistsError(output)
    subprocess.run(["cargo", "build", "--offline", "--locked", "--release",
                    "--target", "wasm32-wasip2"], cwd=SOURCE / "adapter", check=True)
    cli = sdk / "runtime/bgx-adapter-v2.exe"
    runtime_sdk = sdk / "runtime/adapter-sdk-v2"
    worker = runtime_sdk / "bgx-adapter-v2-worker.exe"
    with tempfile.TemporaryDirectory(prefix=".ace-step-build-", dir=output.parent) as stage:
        root = Path(stage)
        runtime_package = root / "package"
        runtime_package.mkdir()
        wasm = runtime_package / "adapter.wasm"
        shutil.copyfile(SOURCE / "adapter/target/wasm32-wasip2/release/bgx_acestep_music.wasm", wasm)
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
        for name in ("server.py", "start-sidecar.ps1", "quality_bridge.py", "quality-fields.json", "model_resources.py"):
            source = SOURCE / "companion" / name
            target = root / "companion" / name
            target.parent.mkdir(exist_ok=True)
            shutil.copyfile(source, target)
            inventory.append({"path":target.relative_to(root).as_posix(),
                              "sha256":sha(target),"byteLength":str(target.stat().st_size)})
        write(root / "companion-files.json", {"schemaVersion":1,"files":inventory})
        resources = json.loads((SOURCE / "resources.json").read_bytes())["resources"]
        entries = [
            {"id":item["id"],"version":"1.5.0","kind":"dependency" if item["id"]=="ace-wheelhouse-cu128" else "model",
             "sha256":item["sha256"],"byteLength":item["byteLength"],
             "source":{"kind":"download","url":item["source"]}}
            for item in resources
        ]
        required = [item["id"] for item in resources if item["kind"] == "zip"]
        def model_files(model):
            return [item["id"] for item in resources
                    if item.get("target", "").startswith(f"checkpoints/{model}/")]
        write(root / "local-runtime.json", {
            "schemaVersion":1,"packageId":PLUGIN,"version":VERSION,"displayName":"ACE-Step 1.5",
            "adapter":{"path":"package/adapter.wasm","sha256":sha(wasm)},
            "runtimes":[{"id":"ace-step-win-x64","version":VERSION,"os":"windows","arch":"x86_64",
                         "code":{"path":"companion-files.json","sha256":sha(root/"companion-files.json")},
                         "executable":{"source":"code","path":"companion/start-sidecar.ps1"},
                         "pythonAbi":"cp312","concurrency":1,"device":"gpu","cancel":"none",
                         "readinessTimeoutMs":180000,"resourceIds":required}],
            "models":[{"modelId":"acestep-v15-turbo","runtimeId":"ace-step-win-x64","resourceIds":required},
                      {"modelId":"acestep-v15-base","runtimeId":"ace-step-win-x64",
                       "resourceIds":required+model_files("acestep-v15-base")},
                      {"modelId":"acestep-v15-xl-sft","runtimeId":"ace-step-win-x64",
                       "resourceIds":required+model_files("acestep-v15-xl-sft")}],
            "resources":entries,
        })
        shutil.copyfile(SOURCE / "resources.json", root / "resources.json")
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
    args = parser.parse_args()
    build(args.sdk_build.resolve(), args.output.resolve())
