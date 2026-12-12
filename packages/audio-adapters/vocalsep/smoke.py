"""Exercise the real CLI, worker, Wasm, loopback transport and temporary WAV results.
Default mode uses generated WAV fixtures. Use --models and --python for real inference.
"""
import hashlib
import json
import shutil
import socket
import subprocess
import argparse
import math
import struct
import tempfile
import threading
import time
import wave
from pathlib import Path

import uvicorn

from companion.sidecar_server import MODELS, application

ROOT = Path(__file__).resolve().parent


def audio(path):
    with wave.open(str(path), "wb") as f:
        f.setparams((2, 2, 44100, 0, "NONE", "NONE"))
        f.writeframes(b"".join(struct.pack("<hh",int(9000*math.sin(i*220*math.tau/44100)),
                              int(7000*math.sin(i*330*math.tau/44100))) for i in range(44100*3)))


def exercise(runtime, root, model, quality, backing, models=None, python=None):
    if not models:
        models = root
        (root / MODELS[model]).touch()
    calls = []

    def split(store, folder, source, name, mode):
        calls.append((name, mode))
        if python:
            subprocess.run([python, "-B", ROOT / "companion/inference.py", store, folder, source, name, mode],
                           check=True, timeout=400, cwd=folder)
            return
        audio(folder / "vocals.wav")
        audio(folder / "instrumental.wav")
        with (folder / "instrumental.wav").open("r+b") as stem:
            stem.seek(44)
            stem.write(b"\x01")

    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
        server = uvicorn.Server(uvicorn.Config(application(models, split), access_log=False, log_level="warning"))
        thread = threading.Thread(target=server.run, kwargs={"sockets":[sock]}, daemon=True)
        thread.start()
        try:
            for _ in range(100):
                if server.started:
                    break
                time.sleep(.05)
            assert server.started
            submit(runtime, root, model, quality, backing, f"http://127.0.0.1:{port}")
            assert calls == [(model, quality)]
        finally:
            server.should_exit = True
            thread.join(10)


def submit(runtime, root, model, quality, backing, origin):
    folder = root / "package"
    folder.mkdir()
    project = ROOT / "adapter"
    for file in ("manifest.json", "manifest.sha256"):
        shutil.copyfile(project / file, folder / file)
    shutil.copyfile(project / "target/wasm32-wasip2/release/bgx_vocal_separation.wasm", folder / "adapter.wasm")
    caps = json.loads((project / "src/capabilities.json").read_bytes())
    op = caps["capabilityContracts"][0]["operations"][0]
    work = root / "work"
    subprocess.run([runtime/"bgx-adapter-v2.exe","workspace-create","--workspace",work],check=True)
    (work / "inputs").mkdir(exist_ok=True)
    media = work / "inputs/source.wav"
    audio(media)
    instance = {"schemaVersion":1,"origin":origin,"instanceId":"local","credentialSlot":"none"}
    config = {
        "bindingId":"speech-managed","bindingRevision":1,"configurationRef":"speech-managed","configuration":instance,
        "trust":{"publishers":[],"revokedPlugins":[],"revokedVersions":[],"revokedKeys":[],"denylistedHosts":[],"isFresh":False,"supportedFeatures":[]},
        "network":{"origins":[origin],"allowPrivate":True,"allowEmbeddedAuthorization":False,"deniedHosts":[],"deniedNetworks":[]},
        "credentials":[],"mediaTtlMs":600000,"transport":{"handshakeTimeoutMs":5000,"writeTimeoutMs":5000,"shutdownTimeoutMs":5000,"cancelGraceMs":100},
        "probe":None,"media":[{"id":"source","kind":"audio","path":str(media)}],
    }
    payload = {
        "schemaVersion":2,"modelId":model,"capabilityKey":"audio.synthesize","operationId":op["id"],"operationVersion":3,
        "inputSchemaDigest":op["inputSchema"]["digest"],"configuration":instance,
        "input":{"schemaVersion":1,"source":{"mediaId":"source"},"quality":quality,"outputInstrumental":backing},
        "media":[{"id":"source","kind":"audio","handle":"pending","mime":"audio/x-wav","fileName":hashlib.sha256(media.read_bytes()).hexdigest()+".wav","byteLength":str(media.stat().st_size)}],
        "uploads":[],
    }
    invocation = {"protocolVersion":2,"operation":"submit","profileId":"speech-managed","capabilitySlot":"speech",
                  "requestId":"separation.test","budgetMs":600000,"payloadJson":json.dumps(payload),
                  "bindingId":"speech-managed","negotiatedVersion":2,"enabledFeatures":[]}
    for file, data in [("invocation.json",invocation),("config.json",config)]:
        (root / file).write_text(json.dumps(data),encoding="utf-8")
    output = work / "receipts/result.json"
    outcome = subprocess.run([runtime / "bgx-adapter-v2.exe","submit","--sdk",runtime/"adapter-sdk-v2",
                    "--worker",runtime/"adapter-sdk-v2/bgx-adapter-v2-worker.exe","--package",folder,
                    "--config",root/"config.json","--input",root/"invocation.json","--output",output,
                    "--workspace",work],check=False)
    outcome.check_returncode()
    result = json.loads(output.read_bytes())
    assert "error" not in result, result.get("error")
    outputs = json.loads(result["dataJson"])["outputs"]
    assert sorted(x["role"] for x in outputs)==(["instrumental","vocals"] if backing else ["vocals"])
    for item in outputs:
        path = work/"objects"/item["media"]["fileName"]
        assert path.is_file() and path.stat().st_size == int(item["media"]["byteLength"])
        with wave.open(str(path),"rb") as wav:
            assert wav.getnframes() == 3 * wav.getframerate()
    print("PASS",model,quality,backing,len(outputs),"stems",flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("runtime",type=Path)
    parser.add_argument("--models",type=Path)
    parser.add_argument("--python",type=Path)
    args = parser.parse_args()
    if bool(args.models) != bool(args.python):
        parser.error("Supply both --models and --python for inference")
    for model in MODELS:
        for quality in ("standard", "fine"):
            for backing in (False, True):
                with tempfile.TemporaryDirectory() as tmp:
                    exercise(args.runtime.resolve(),Path(tmp),model,quality,backing,
                             args.models.resolve() if args.models else None,
                             args.python.resolve() if args.python else None)
