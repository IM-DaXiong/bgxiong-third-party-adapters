"""Prepare an unregistered Breeze upgrade candidate. Never run an installer or alter the 1.0.8 tree."""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
SOURCE = HERE.parent
sys.path.insert(0, str(SOURCE.parent / "local-tts-common"))
import build as common
from offline import pinned_packages

SDK = common.SDK
VERSION = "1.1.0"
SOURCE_VERSION = "1.0.8"
PLUGIN = "local.tts.breeze"
MODEL = "BreezeBlue/Breeze-TTS-2"
TARGET = HERE / "target"
read, write, digest = common.read, common.write, common.digest


def once(source, old, new):
    if source.count(old) != 1:
        raise ValueError("Breeze source changed, review the candidate projection: " + old[:55])
    return source.replace(old, new)


def capabilities():
    caps = read(SOURCE / "adapter/src/capabilities.json")
    if caps["pluginId"] != PLUGIN or caps["pluginVersion"] != SOURCE_VERSION:
        raise ValueError("review source release before upgrading")
    caps["pluginVersion"] = VERSION
    contract, = caps["capabilityContracts"]
    operation, = contract["operations"]
    if operation["version"] != 1 or contract["modelIds"] != [MODEL]:
        raise ValueError("unexpected source operation")
    contract["schemas"] = []

    def schema(name):
        text = (SDK / f"profiles/speech-v1/{name}.schema.json").read_text(encoding="utf8")
        ref = dict(id=json.loads(text)["$id"], digest=hashlib.sha256(text.encode()).hexdigest())
        contract["schemas"].append(dict(ref, schemaJson=text))
        return ref

    schema("synthesize.input")
    schema("descriptor")
    contract["configurationSchema"] = schema("configuration")
    operation.update(version=3, inputSchema=schema("synthesize-v3.input"),
                     outputSchema=schema("synthesize-v2.output"), resumeSchema=schema("resume"))
    return caps


def guest(stage: Path):
    # Build an independent crate in the candidate staging tree. Keep the audited
    # generation, receipt, probe, query and cancellation code byte-for-byte.
    src = SOURCE / "adapter"
    (stage / "src").mkdir(parents=True)
    for name in ("Cargo.toml", "Cargo.lock"):
        text = (src / name).read_text(encoding="utf8")
        text = once(text, f'name = "bgx-breeze-speech"\nversion = "{SOURCE_VERSION}"',
                    f'name = "bgx-breeze-speech"\nversion = "{VERSION}"')
        if name == "Cargo.toml":
            text = once(text, "../../../../../bgxiong-adapter-sdk/sdk/rust",
                        (SDK / "sdk/rust").as_posix())
        (stage / name).write_text(text, encoding="utf8", newline="\n")
    caps = capabilities()
    write(stage / "src/capabilities.json", caps)
    shutil.copyfile(src / "src/durable.rs", stage / "src/durable.rs")
    body = (src / "src/lib.rs").read_text(encoding="utf8")
    dispatch = "                finish(&request, synthesize(host, &request, &input))"
    guard = (HERE / "submit_guard.rs").read_text(encoding="utf8")
    body = once(body, dispatch,
                "                if let Err(e) = validate_contract(&input) { return failure(&request, e); }\n"
                + dispatch)
    body += "\n" + guard
    (stage / "src/lib.rs").write_text(body, encoding="utf8", newline="\n")
    tests = (src / "src/tests.rs").read_text(encoding="utf8")
    tests = once(tests, '"operationVersion":1', '"operationVersion":3')
    tests = once(tests, '"inputSchemaDigest":"a".repeat(64)',
                 '"inputSchemaDigest":capabilities()["capabilityContracts"][0]["operations"][0]["inputSchema"]["digest"]')
    tests = tests.replace("http://localhost", "http://127.0.0.1:21000")
    tests = once(tests, "        let accepted = synthesize(", "        assert!(validate_contract(&submit).is_ok());\n        let accepted = synthesize(")
    (stage / "src/tests.rs").write_text(tests, encoding="utf8", newline="\n")


def server():
    # Retain all HTTP routes, including batch, upload leases and durable submission.
    # Replace only the pre-v2 downloader, startup binding and mutable directories.
    text = (SOURCE / "companion/sidecar_server.py").read_text(encoding="utf8")
    text = once(text, "import uvicorn",
                "from offline import configure\nSTATE, INSTANCE = configure()\n\nimport uvicorn")
    text = text[:text.index("def _resolve_shared_dir")] + (
        'BOOTSTRAP_JSONL = STATE / "sidecar.bootstrap.jsonl"\n'
    ) + text[text.index('HOST = "127.0.0.1"'):]
    text = once(text, 'TMP_REF_DIR = RUNTIME_ROOT / "tmp_refs"', 'TMP_REF_DIR = STATE / "tmp_refs"')
    text = text[:text.index("if str(SHARED_DIR)")] + (
        "from bgx_sidecar_common import append_bootstrap\n"
    ) + text[text.index("from breeze_runtime import"):]
    text = text[:text.index("def load_manifest()")] + text[text.index("def _env_runtime_options()"):]
    text = text[:text.index("    try:\n        await loop.run_in_executor(None, bootstrap_artifacts)")] + (
        text[text.index("    try:\n        await loop.run_in_executor(None, load_model)"):]
    )
    text = once(text, 'Jobs(RUNTIME_ROOT / "jobs-v1"', 'Jobs(STATE / "jobs-v1"')
    text = once(text, '"modelLoaded": ready,', '"modelLoaded": ready,\n        "instanceId": INSTANCE,')
    text = once(text, 'os.environ.get("BGX_TTS_SIDECAR_PORT", "18200")', 'os.environ["BGX_TTS_SIDECAR_PORT"]')
    text = text.replace('version="1.0.0"', f'version="{VERSION}"').replace(
        '"version": "1.0.0"', f'"version": "{VERSION}"')
    compile(text, "server.py", "exec")
    return text


def source_artifacts():
    legacy = read(SOURCE / "provisioning.json")
    if (legacy["pluginId"], legacy["pluginVersion"]) != (PLUGIN, SOURCE_VERSION):
        raise ValueError("unexpected original resource set")
    original = {a["id"]: a for a in legacy["artifacts"]}
    # The new code inventory is contained in the adapter package. Do not route
    # installations to the previous bootstrap archive or its PowerShell scripts.
    layout = {
        "python": ("python", "runtime", "3.12.13-20260310"),
        "dependencies": ("wheelhouse", "dependency", "1.0.1"),
        "sox": ("sox", "dependency", "14.4.2-1"),
        "model": ("checkpoints", "model", "3e28c515-1"),
    }
    if set(original) != set(layout) | {"runtime"}:
        raise ValueError("review original resource inventory")
    rows, checks = [], {}
    for name, (target, kind, version) in layout.items():
        a = original[name]
        if not a["url"].startswith("https://") or int(a["bytes"]) <= 0:
            raise ValueError("invalid archived resource identity")
        rows.append(dict(id=target, kind=kind, version=version, sha256=a["sha256"],
                         byteLength=str(a["bytes"]),source={"kind":"download", "url":a["url"]}))
        prefix = a["stripRoot"] + "/" if a["stripRoot"] else ""
        checks[target] = [prefix + key for key in a["requiredFiles"]]
    return rows, checks


def companion(root, checks):
    source = SOURCE / "companion"
    root.mkdir()
    inventory = read(source / "files.json")
    for item in inventory["files"]:
        key = item["path"]
        if not (key.startswith("upstream/") or key in {
            "durable_jobs.py", "request_map.py", "breeze_runtime.py",
            "requirements.lock.txt", "upstream-snapshot.json",
        }):
            continue
        target = root / key
        if not target.resolve().is_relative_to(root.resolve()) or (source / key).is_symlink():
            raise ValueError("invalid source path")
        # Some historical text assets were archived with CRLF. Reconstruct only
        # the exact form authenticated by the original file inventory.
        raw = (source / key).read_bytes()
        lf = raw.replace(b"\r\n", b"\n")
        variants = (raw, lf, lf.replace(b"\n", b"\r\n"))
        data = next((v for v in variants if hashlib.sha256(v).hexdigest() == item["sha256"]), None)
        if data is None or str(len(data)) != item["byteLength"]:
            raise ValueError("unexpected original content: " + key)
        target.parent.mkdir(exist_ok=True, parents=True)
        target.write_bytes(data)
    # Host offline pip consumes the actual lock, not just the top-level packages.
    lock = root / "requirements.lock.txt"
    pinned_packages(lock)
    (root / "requirements.txt").write_text(lock.read_text(encoding="utf-8-sig"),
                                           encoding="utf8",newline="\n")
    shutil.copyfile(HERE / "offline.py", root / "offline.py")
    common_text = (source / "_shared/bgx_sidecar_common.py").read_text(encoding="utf8")
    (root / "bgx_sidecar_common.py").write_text(common_text[:common_text.index("def make_remote_progress_fn")],
                                                encoding="utf8", newline="\n")
    (root / "server.py").write_text(server(), encoding="utf8", newline="\n")
    write(root / "required-files.json", checks)
    inventory = dict(schemaVersion=1,files=[
        dict(path=f.relative_to(root).as_posix(), sha256=digest(f), byteLength=str(f.stat().st_size))
        for f in sorted(root.rglob("*")) if f.is_file()])
    write(root / "files.json", inventory)
    return inventory


def build(out, sdk_runtime):
    cli = sdk_runtime / "bgx-adapter-v2.exe"
    sdk = sdk_runtime / "adapter-sdk-v2"
    worker = sdk / "bgx-adapter-v2-worker.exe"
    root = out / PLUGIN / VERSION
    pack = root / "adapter-pack"
    pack.mkdir(parents=True)
    stage = TARGET / "guest" / out.name
    guest(stage)
    cargo = ["--locked", "--offline", "--manifest-path", stage/"Cargo.toml", "--target-dir", TARGET/"rust"]
    subprocess.run(["cargo","test",*cargo],check=True)
    subprocess.run(["cargo","build",*cargo,"--release","--target","wasm32-wasip2"],check=True)
    wasm = pack/"adapter.wasm"
    shutil.copyfile(TARGET / "rust/wasm32-wasip2/release/bgx_breeze_speech.wasm", wasm)
    manifest = read(SOURCE / "adapter/manifest.json")
    manifest.update(version=VERSION, artifactSha256=digest(wasm))
    write(pack/"manifest.json",manifest)
    inventory = "".join(f"{digest(pack / name)} {name}\n" for name in ("adapter.wasm","manifest.json"))
    (pack/"manifest.sha256").write_text(inventory,encoding="ascii",newline="\n")
    resources, checks = source_artifacts()
    files = companion(pack/"companion", checks)
    bundle = read(SOURCE / "tts-bundle.json")
    runtime, = bundle["runtimes"]
    model, = bundle["models"]
    bundle.update(version=VERSION, resources=resources, adapter={"path":wasm.name,"sha256":digest(wasm)})
    runtime.update(version=VERSION, executable=dict(source="resource",resourceId="python",path="python/python.exe"),
                   args=["-E","-s","-B","server.py"], resourceIds=["python","wheelhouse","sox"],
                   code=dict(path="companion/files.json",sha256=digest(pack/"companion/files.json")),
                   defaultProfile="gpu",profiles=[{"id":"gpu"}],device="gpu",cancel="request",
                   concurrency=1, readinessTimeoutMs=900000)
    model["resourceIds"] = ["checkpoints"]
    model["speech"]["runtimeProfiles"] = [{"id":"gpu"}]
    common.validate(bundle,files)
    write(pack/"tts-bundle.json",bundle)
    doc = common.provisioning(bundle,"resident",VERSION)
    write(root/"provisioning.json",doc)
    shutil.copyfile(root/"provisioning.json",out/f"{PLUGIN}-{VERSION}.provisioning.json")
    shutil.copyfile(SOURCE.parents[2]/"LICENSE",root/"LICENSE")
    result = subprocess.run([cli,"check","--sdk",sdk,"--worker",worker,"--project",pack],
                            capture_output=True, text=True,encoding="utf8")
    if result.returncode:
        raise RuntimeError(result.stdout+result.stderr)
    write(out / "package-check.json", json.loads(result.stdout))
    # This evidence is deliberately outside the installable package. Suspension
    # must also be enforced by the signed catalog and host.
    write(out/"candidate.json",dict(pluginId=PLUGIN,version=VERSION,suspendNewInstall=True,
                                    releaseEligible=False,artifactSha256=digest(wasm),
                                    cliSha256=digest(cli),workerSha256=digest(worker),
                                    provisioningSha256=digest(root/"provisioning.json")))
    print(PLUGIN,VERSION,digest(wasm))


if __name__ == "__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out",type=Path,required=True)
    parser.add_argument("--sdk-runtime",type=Path,required=True)
    args=parser.parse_args()
    build(args.out.resolve(), args.sdk_runtime.resolve())
