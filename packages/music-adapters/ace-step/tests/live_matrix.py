"""Run the six music operations against the compiled SDK and an isolated ACE-Step runtime."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import time
from urllib.request import urlopen


def write(path, data):
    path.write_text(json.dumps(data), encoding="utf-8")


def exercise(args):
    sdk = args.sdk_build.resolve()
    work = args.work.resolve()
    runtime = args.runtime.resolve()
    project = args.candidate.resolve()
    if not (runtime / "companion/server.py").read_bytes() == (project / "companion/server.py").read_bytes():
        raise ValueError("Installed companion differs from the candidate")
    work.mkdir()
    workspace = work / "workspace"
    cli = sdk / "runtime/bgx-adapter-v2.exe"
    native_runtime = sdk / "runtime/adapter-sdk-v2"
    worker = native_runtime / "bgx-adapter-v2-worker.exe"
    subprocess.run([cli, "workspace-create", "--workspace", workspace], check=True)
    source = workspace / "source.wav"
    shutil.copyfile(args.source.resolve(), source)
    with source.open("rb") as stream:
        source_name = hashlib.file_digest(stream, "sha256").hexdigest() + ".wav"
    with socket.socket() as local:
        local.bind(("127.0.0.1", 0))
        port = local.getsockname()[1]
    origin = f"http://127.0.0.1:{port}"
    instance = "sdk-music-matrix"
    env = os.environ.copy()
    env.update(BGX_MANAGED_INSTANCE_ID=instance, BGX_TTS_SIDECAR_PORT=str(port),
               PYTHONUTF8="1", ACESTEP_OFFLOAD_TO_CPU="true", ACESTEP_OFFLOAD_DIT_TO_CPU="true")
    configuration = {"schemaVersion":1,"origin":origin,"instanceId":instance,"credentialSlot":"none"}
    host = dict(
        bindingId="ace-proof", bindingRevision=1, configurationRef="isolated-runtime", configuration=configuration,
        trust={"publishers":[],"revokedPlugins":[],"revokedVersions":[],"revokedKeys":[],"denylistedHosts":[],
               "isFresh":False,"supportedFeatures":[]},
        network={"origins":[origin],"allowPrivate":True,"allowEmbeddedAuthorization":False,"deniedHosts":[],"deniedNetworks":[]},
        credentials=[], mediaTtlMs=600000, probe=None,
        transport={"handshakeTimeoutMs":5000,"writeTimeoutMs":5000,"shutdownTimeoutMs":5000,"cancelGraceMs":100},
    )

    def dispatch(operation, request_id, body, original=None):
        invocation = {"protocolVersion":2,"operation":operation,"profileId":"ace-proof","bindingId":"ace-proof",
                      "capabilitySlot":"generic","requestId":request_id,"budgetMs":180000,"negotiatedVersion":2,
                      "enabledFeatures":[],"payloadJson":json.dumps(body)}
        incoming = work / f"{request_id}.json"
        config = work / f"{request_id}.host.json"
        write(incoming, invocation)
        write(config, {**host, "media":[{"id":"source","path":str(source),"kind":"audio"}] if body.get("media") else []})
        response = workspace / "receipts" / f"{request_id}.json"
        response.parent.mkdir(exist_ok=True)
        command = [cli, operation, "--sdk", native_runtime, "--worker", worker, "--package", project / "package",
                   "--workspace", workspace, "--config", config, "--input", incoming, "--output", response]
        if original:
            command += ["--request-id", original]
        outcome = subprocess.run(command, capture_output=True, encoding="utf-8", timeout=200)
        if outcome.returncode:
            raise RuntimeError(outcome.stdout + outcome.stderr)
        envelope = json.loads(response.read_bytes())
        if "error" in envelope:
            raise RuntimeError(envelope["error"])
        return json.loads(envelope["dataJson"])

    cases = [
        ("generate", "turbo", {"prompt":"Soft harp","instrumental":True,"durationSec":8}),
        ("cover", "turbo", {"prompt":"Soft harp","durationSec":8}),
        ("repaint", "turbo", {"prompt":"Solo soft piano","startSec":1,"endSec":5}),
        ("extract", "base", {"tracks":["keyboard"]}),
        ("lego", "base", {"tracks":["bass"],"prompt":"Soft jazz"}),
        ("complete", "base", {"tracks":["bass","drums"],"prompt":"Soft jazz"}),
    ]
    results = {}
    with (work / "runtime.log").open("w", encoding="utf-8") as log:
        process = subprocess.Popen([str(runtime / "venv/Scripts/python.exe"), str(runtime / "companion/server.py")],
                                   cwd=runtime, env=env, stdout=log, stderr=subprocess.STDOUT)
        try:
            deadline = time.monotonic() + 180
            while time.monotonic() < deadline:
                if process.poll() is not None:
                    raise RuntimeError("Runtime stopped. See runtime.log")
                try:
                    with urlopen(origin + "/managed-health", timeout=2) as reply:
                        ready = json.load(reply)
                        if ready["modelLoaded"] and ready["instanceId"] == instance:
                            break
                except OSError:
                    pass
                time.sleep(2)
            else:
                raise TimeoutError("Runtime did not become ready")
            for name, model, parameters in cases:
                if args.operation is not None and name != args.operation:
                    continue
                try:
                    identity = {"modelId":f"acestep-v15-{model}","capabilityKey":"music.generate",
                                "operationId":f"std/music.{name}","operationVersion":1}
                    profile = sdk / f"source/profiles/music-v1/{name}.input.schema.json"
                    media = []
                    if name != "generate":
                        media.append({"id":"source","kind":"audio","handle":"explicit-source",
                                      "mime":"audio/x-wav","fileName":source_name,"byteLength":str(source.stat().st_size)})
                        parameters["sourceAudio"] = "source"
                    accepted = dispatch("submit", name, {
                        **identity,"schemaVersion":2,"configuration":configuration,"media":media,"uploads":[],
                        "inputSchemaDigest":hashlib.sha256(profile.read_bytes()).hexdigest(),
                        "input":{"schemaVersion":1,"outputFormat":"wav",**parameters},
                    })
                    print(name, "accepted", accepted["vendorTaskId"], flush=True)
                    deadline = time.monotonic() + 210
                    attempt = 0
                    while time.monotonic() < deadline:
                        data = dispatch("query", f"{name}-{attempt}", {
                            **identity,"schemaVersion":2,"configuration":configuration,
                            "vendorTaskId":accepted["vendorTaskId"],"resumeToken":accepted["resumeToken"]
                        }, name)
                        if data["status"] == "succeeded":
                            assert any(o["media"]["id"] == data["data"]["primaryOutputId"]
                                       and o["media"]["kind"] == "audio" for o in data["outputs"])
                            results[name] = {"status":"passed","outputs":data["outputs"]}
                            print(name, "PASS", len(data["outputs"]), flush=True)
                            break
                        if data["status"] not in ("running", "queued"):
                            raise RuntimeError(data)
                        attempt += 1
                    else:
                        raise TimeoutError("V2 polling budget exhausted")
                except Exception as error:
                    results[name] = {"status":"failed","error":str(error)}
                    print(name, "FAIL", error, flush=True)
        finally:
            process.terminate()
            process.wait(timeout=20)
            write(work / "results.json", results)
    if any(result["status"] != "passed" for result in results.values()):
        raise RuntimeError(f"One or more music operations failed in {work}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("runtime", "candidate", "sdk-build", "work", "source"):
        parser.add_argument(f"--{key}", type=Path, required=True)
    parser.add_argument("--operation", choices=("generate", "cover", "repaint", "extract", "lego", "complete"))
    exercise(parser.parse_args())
