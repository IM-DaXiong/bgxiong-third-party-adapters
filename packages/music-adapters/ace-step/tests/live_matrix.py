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
    fixtures = {}
    for role, fixture in (("source", args.source), ("reference", args.reference)):
        if fixture is None:
            continue
        path = workspace / f"{role}.wav"
        shutil.copyfile(fixture.resolve(), path)
        with path.open("rb") as stream:
            name = hashlib.file_digest(stream, "sha256").hexdigest() + ".wav"
        fixtures[role] = {"id": role, "path": path, "name": name}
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
        invocation = {"protocolVersion":2,"operation":"capabilities" if operation == "caps" else operation,
                      "profileId":"ace-proof","bindingId":"ace-proof",
                      "capabilitySlot":"generic","requestId":request_id,"budgetMs":180000,"negotiatedVersion":2,
                      "enabledFeatures":[],"payloadJson":json.dumps(body)}
        incoming = work / f"{request_id}.json"
        config = work / f"{request_id}.host.json"
        write(incoming, invocation)
        write(config, {**host, "media": [
            {"id": item["id"], "path": str(fixtures[item["id"]]["path"]), "kind": "audio"}
            for item in body.get("media", [])
        ]})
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
    planner_matrix = args.compare_planners or args.model_matrix or args.switch_check
    contracts = dispatch("caps", "capabilities", {}) if planner_matrix or args.analysis_check else None
    if planner_matrix:
        parameters = {
            "prompt": "Sparse warm piano in three-quarter time", "durationSec": 8,
            "lyrics": "[Verse]\nMorning light along the shore\nLittle waves return once more",
            "language": "en", "timeSignature": "3/4", "bpm": 90,
        }
        variants = ["turbo"]
        planners = ("1.7B", "4B", None)
        if args.model_matrix:
            variants = [model.removeprefix("acestep-v15-") for declaration in contracts["capabilityContracts"]
                        for model in declaration["modelIds"]]
            planners = (None, "0.6B", "1.7B", "4B")
        elif args.switch_check:
            variants = ["turbo", "xl-sft", "turbo"]
            planners = (None,)
        cases = [
            (f"{batch + 1}-{variant}-planner-{planner or 'off'}", variant,
             {**parameters, "quality": {"planning": bool(planner),
                **({"plannerModel": f"acestep-5Hz-lm-{planner}"} if planner else {}),
                "seed": 4242, "candidates": 1, "planStyle": False, "planLanguage": False}})
            for batch, variant in enumerate(variants) for planner in planners
        ]
    elif args.analysis_check:
        cases = [
            ("audio-codes", "turbo", {}),
            ("audio-analysis", "turbo", {"quality": {"plannerModel": "acestep-5Hz-lm-0.6B"}}),
            ("render-codes", "turbo", {"prompt": "Sparse piano", "durationSec": 8, "instrumental": True,
                "quality": {"planning": False, "candidates": 1, "seed": 4242}}),
            ("format-text", "turbo", {"prompt": "Quiet acoustic piano",
                "lyrics": "[Verse]\nMorning light along the shore",
                "quality": {"plannerModel": "acestep-5Hz-lm-0.6B"}}),
            ("random-example", "turbo", {"sampleMode": "自定义"}),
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
                    model_id = f"acestep-v15-{model}"
                    if args.analysis_check:
                        wire_operation = "generate" if name == "render-codes" else name
                        operation_id = f"local.music.acestep/music.{wire_operation}.{model}"
                    else:
                        operation_id = f"local.music.acestep/music.generate.{model}" if planner_matrix else f"std/music.{name}"
                    identity = {"modelId":model_id,"capabilityKey":"music.generate",
                                "operationId":operation_id,"operationVersion":1}
                    if contracts is not None:
                        contract = next(item for item in contracts["capabilityContracts"] if model_id in item["modelIds"])
                        declaration = next(item for item in contract["operations"] if item["id"] == operation_id)
                        input_digest = declaration["inputSchema"]["digest"]
                    else:
                        profile = sdk / f"source/profiles/music-v1/{name}.input.schema.json"
                        input_digest = hashlib.sha256(profile.read_bytes()).hexdigest()
                    used_roles = []
                    if not planner_matrix and name not in ("generate", "render-codes", "format-text", "random-example"):
                        used_roles.append("source")
                        parameters["sourceAudio"] = "source"
                    if args.reference and name in ("generate", "cover"):
                        used_roles.append("reference")
                        parameters["referenceAudio"] = "reference"
                    media = [
                        {"id": role, "kind": "audio", "handle": f"explicit-{role}", "mime": "audio/x-wav",
                         "fileName": fixtures[role]["name"], "byteLength": str(fixtures[role]["path"].stat().st_size)}
                        for role in used_roles
                    ]
                    if name == "render-codes":
                        parameters["quality"]["semanticCodes"] = results["audio-codes"]["details"]["audioCodes"]
                    is_text = name in ("audio-codes", "audio-analysis", "format-text", "random-example")
                    output = {} if is_text else {"outputFormat": "wav"}
                    accepted = dispatch("submit", name, {
                        **identity,"schemaVersion":2,"configuration":configuration,"media":media,"uploads":[],
                        "inputSchemaDigest":input_digest,
                        "input":{"schemaVersion":1,**output,**parameters},
                    })
                    if accepted["kind"] == "completed":
                        assert name == "random-example" and accepted["data"]["kind"] == "example"
                        results[name] = {"status":"passed","details":accepted["data"]}
                        print(name, "PASS", flush=True)
                        continue
                    print(name, "accepted", accepted["vendorTaskId"], flush=True)
                    deadline = time.monotonic() + args.case_timeout
                    attempt = 0
                    while time.monotonic() < deadline:
                        data = dispatch("query", f"{name}-{attempt}", {
                            **identity,"schemaVersion":2,"configuration":configuration,
                            "vendorTaskId":accepted["vendorTaskId"],"resumeToken":accepted["resumeToken"]
                        }, name)
                        if data["status"] == "succeeded":
                            if is_text:
                                assert not data["outputs"]
                                assert data["data"].get("audioCodes") or data["data"].get("caption") or data["data"].get("lyrics")
                                results[name] = {"status":"passed","details":data["data"]}
                            else:
                                assert any(o["media"]["id"] == data["data"]["primaryOutputId"]
                                           and o["media"]["kind"] == "audio" for o in data["outputs"])
                                results[name] = {"status":"passed","outputs":data["outputs"]}
                            print(name, "PASS", len(data["outputs"]), flush=True)
                            break
                        if data["status"] not in ("running", "queued"):
                            raise RuntimeError(data)
                        attempt += 1
                        time.sleep(1)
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
    for key in ("runtime", "candidate", "sdk-build", "work"):
        parser.add_argument(f"--{key}", type=Path, required=True)
    parser.add_argument("--source", type=Path)
    parser.add_argument("--reference", type=Path)
    selection = parser.add_mutually_exclusive_group()
    selection.add_argument("--operation", choices=("generate", "cover", "repaint", "extract", "lego", "complete"))
    selection.add_argument("--compare-planners", action="store_true")
    selection.add_argument("--model-matrix", action="store_true")
    selection.add_argument("--switch-check", action="store_true")
    selection.add_argument("--analysis-check", action="store_true")
    parser.add_argument("--case-timeout", type=int, default=210)
    args = parser.parse_args()
    if not args.source and not (args.compare_planners or args.model_matrix or args.switch_check) and args.operation != "generate":
        parser.error("--source is required for source-audio operations")
    exercise(args)
