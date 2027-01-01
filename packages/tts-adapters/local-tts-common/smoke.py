"""Exercise SDK submit against a local installed store, or Piper's explicit transport fixture."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import time
import urllib.request
import uuid
import wave

from build import PACKAGES, SDK, TARGET, ENGINES, read, write

HIDDEN = getattr(subprocess, "CREATE_NO_WINDOW", 0)


def submit(stage, pack, name, origin, instance, sdk, body, media):
    cli = sdk / "bgx-adapter-v2.exe"
    worker = sdk / "bgx-adapter-v2-worker.exe"
    workspace = stage / "workspace"
    package = stage / "package"
    package.mkdir()
    for filename in ("adapter.wasm", "manifest.json", "manifest.sha256"):
        shutil.copyfile(pack / filename, package / filename)
    subprocess.run([cli, "workspace-create", "--workspace", workspace], check=True)
    binding = "speech-managed"
    config = {
        "bindingId": binding, "bindingRevision": 1, "configurationRef": binding,
        "configuration": dict(schemaVersion=1, origin=origin, instanceId=instance, credentialSlot="none"),
        "trust": dict(publishers=[], revokedPlugins=[], revokedVersions=[], revokedKeys=[],
                      denylistedHosts=[], isFresh=False, supportedFeatures=[]),
        "network": dict(origins=[origin], allowPrivate=True, allowEmbeddedAuthorization=False,
                        deniedHosts=[], deniedNetworks=[]),
        "mediaTtlMs": 600000, "media": [], "credentials": [], "probe": None,
        "transport": dict(handshakeTimeoutMs=5000, writeTimeoutMs=5000, shutdownTimeoutMs=5000,
                          cancelGraceMs=100),
    }
    cap = read(PACKAGES / name / "adapter/src/capabilities.json")["capabilityContracts"][0]
    op = cap["operations"][0]
    payload = dict(schemaVersion=2, modelId=cap["modelIds"][0], capabilityKey=cap["capabilityKey"],
                   operationId=op["id"], operationVersion=op["version"],
                   inputSchemaDigest=op["inputSchema"]["digest"], configuration=config["configuration"],
                   input=body, media=[], uploads=[])
    for key, source in media.items():
        path = workspace / f"inputs/{key}.wav"
        path.parent.mkdir(exist_ok=True)
        shutil.copyfile(source, path)
        config["media"].append(dict(id=key, kind="audio", path=str(path)))
        payload["media"].append(dict(id=key, kind="audio", handle="pending", mime="audio/x-wav",
                                     fileName=hashlib.sha256(path.read_bytes()).hexdigest()+".wav",
                                     byteLength=str(path.stat().st_size)))
    invocation = dict(protocolVersion=2, operation="submit", profileId=binding, capabilitySlot="speech",
                      requestId="speech.test", budgetMs=600000, payloadJson=json.dumps(payload),
                      bindingId=binding, negotiatedVersion=2, enabledFeatures=[])
    write(stage/"config.json", config)
    write(stage/"invoke.json", invocation)
    receipt = workspace / "receipts/result.json"
    subprocess.run([cli, "submit", "--sdk", sdk, "--worker", worker, "--package", package,
                    "--config", stage/"config.json", "--input", stage/"invoke.json", "--output", receipt,
                    "--workspace", workspace], check=True)
    result = read(receipt)
    if "error" in result:
        raise RuntimeError(result["error"])
    data = json.loads(result["dataJson"])
    output, = data["outputs"]
    assert output["role"] == "audio" and data["appliedParams"] == body
    audio = workspace / "objects" / output["media"]["fileName"]
    assert audio.stat().st_size == int(output["media"]["byteLength"])
    with wave.open(str(audio), "rb") as wav:
        assert wav.getnframes() > 0
        print(name, wav.getnframes(), wav.getframerate(), audio)


def main(args):
    name = args.engine
    cap = read(PACKAGES / name / "adapter/src/capabilities.json")
    pack = args.out.resolve() / cap["pluginId"] / cap["pluginVersion"] / "adapter-pack"
    spec = read(PACKAGES / name / "plugin.json")
    instance = uuid.uuid4().hex
    stage = TARGET / "acceptance" / f"{name}-{instance}"
    stage.mkdir(parents=True)
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    origin = f"http://127.0.0.1:{port}"
    cmd = [pack/"companion"/spec["entry"]]
    if args.fixture and name == "piper":
        store = stage / "fixture"
        store.mkdir()
        subprocess.run(["rustc", "--edition=2021", Path(__file__).with_name("piper_fixture.rs"),
                        "-o", store/"piper.exe"], check=True)
        write(store/"voices.json", {"voices":{"test":"测试.onnx"}})
        (store/"测试.onnx").write_bytes(b"fixture")
        print("Testing Piper transport only. No real model is involved.")
    else:
        if args.fixture or args.store is None:
            raise ValueError("Provide an installed --store or select piper --fixture")
        store = args.store.resolve(strict=True)
    if spec["executable"]["source"] == "resource":
        cmd.insert(0, args.python.resolve(strict=True))
    env = dict(os.environ, BGX_TTS_STORE_ROOT=str(store), BGX_TTS_SIDECAR_PORT=str(port),
               BGX_MANAGED_INSTANCE_ID=instance, PYTHONDONTWRITEBYTECODE="1", CUDA_VISIBLE_DEVICES="-1",
               HF_HUB_OFFLINE="1", TRANSFORMERS_OFFLINE="1", MODELSCOPE_OFFLINE="1",
               OMP_NUM_THREADS="4", MKL_NUM_THREADS="4")
    print("Test stage", stage, flush=True)
    with (stage/"server.log").open("wb") as log:
        proc = subprocess.Popen(cmd, env=env, cwd=stage, stdout=log, stderr=subprocess.STDOUT,
                                creationflags=HIDDEN)
        try:
            probe = urllib.request.build_opener(urllib.request.ProxyHandler({}))
            deadline = time.monotonic()+900
            while True:
                if proc.poll() is not None or time.monotonic() > deadline:
                    raise RuntimeError(f"Companion failed to start. Check {stage/'server.log'}")
                try:
                    with probe.open(origin+"/health", timeout=2) as response:
                        info = json.load(response)
                    if info["instanceId"] == instance and info["modelLoaded"]:
                        break
                except OSError:
                    pass
                time.sleep(0.5)
            body = dict(schemaVersion=1, text="你好，比格熊。", mode="plain")
            media = {}
            if args.fixture:
                body.update(voiceId="test")
            if args.reference:
                body.update(mode="reference_clone", reference={"audio": {"mediaId": "ref"}})
                media["ref"] = args.reference
                if name == "indextts":
                    body.update(emotionControl=dict(mode="audio_reference", audio={"mediaId":"emo"}))
                    media["emo"] = args.reference
            submit(stage, pack, name, origin, instance, args.sdk.resolve(), body, media)
            if name == "piper":
                assert proc.wait(timeout=10) == 0
        finally:
            if proc.poll() is None:
                proc.terminate()
                proc.wait(timeout=20)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine", choices=ENGINES)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--sdk", type=Path, default=SDK/"target/debug")
    parser.add_argument("--store", type=Path)
    parser.add_argument("--python", type=Path)
    parser.add_argument("--reference", type=Path)
    parser.add_argument("--fixture", action="store_true")
    main(parser.parse_args())
