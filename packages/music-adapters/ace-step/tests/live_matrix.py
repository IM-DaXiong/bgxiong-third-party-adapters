"""Run the six music operations against the compiled SDK and an isolated ACE-Step runtime."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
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
    if args.cover_factors and fixtures["source"]["name"] == fixtures["reference"]["name"]:
        raise ValueError("Cover comparison requires different original and reference audio")
    with socket.socket() as local:
        local.bind(("127.0.0.1", 0))
        port = local.getsockname()[1]
    origin = f"http://127.0.0.1:{port}"
    instance = "sdk-music-matrix"
    env = os.environ.copy()
    env.update(BGX_MANAGED_INSTANCE_ID=instance, BGX_TTS_SIDECAR_PORT=str(port),
               PYTHONUTF8="1", ACESTEP_OFFLOAD_TO_CPU="true", ACESTEP_OFFLOAD_DIT_TO_CPU="true")
    if args.cpu:
        env.update(ACESTEP_DEVICE="cpu", ACESTEP_LM_DEVICE="cpu", OMP_NUM_THREADS="8", MKL_NUM_THREADS="8")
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
    if args.xl_tracks:
        cases = [(name, "xl-base", options) for name, model, options in cases if model == "base"]
    if args.cover_factors:
        cases = [(name, "turbo", {"prompt":"Acoustic piano waltz with soft brushed drums", "durationSec":8,
            "lyrics":"[Verse]\nMorning light along the shore\nLittle waves return once more", "language":"en",
            "outputFormat":"mp3", "quality":{"seed":0,"candidates":1,"coverStrength":retention,
                "coverNoiseStrength":noise,"normalize":False,"fadeIn":0.15,"mp3SampleRate":44100,"mp3Bitrate":"192k"}})
            for name, retention, noise in (("cover-baseline", 0.9, 0.35), ("cover-lower-retention", 0.55, 0.35),
                                          ("cover-higher-noise", 0.9, 0.75))]
    planner_matrix = (args.compare_planners or args.model_matrix or args.switch_check or args.adaptation_check
                      or args.candidate_check or args.quality_check)
    text_matrix = args.analysis_check or args.format_check
    contracts = dispatch("caps", "capabilities", {}) if planner_matrix or text_matrix or args.steps or args.cover_factors else None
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
            if args.matrix_model:
                missing = set(args.matrix_model) - set(variants)
                if missing:
                    raise ValueError(f"Undeclared diffusion variants: {sorted(missing)}")
                variants = [variant for variant in variants if variant in args.matrix_model]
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
        if args.adaptation_check:
            quality = {"planning": False, "seed": 4242, "candidates": 1}
            cases = [
                (name, "turbo", {**parameters, "quality": {**quality, **changes}})
                for name, changes in (
                    ("base", {}),
                    ("lora", {"adaptationId": args.adaptation_check[0], "adaptationScale": 0.6}),
                    ("after-lora", {}),
                    ("lokr", {"adaptationId": args.adaptation_check[1], "adaptationScale": 0.6}),
                    ("disabled-lokr", {"adaptationId": args.adaptation_check[1], "adaptationScale": 0}),
                    ("after-lokr", {}),
                )
            ]
        if args.candidate_check:
            cases = [("lyric-results", "turbo", {**parameters, "quality": {
                "planning": False, "seed": 4242, "candidates": 2, "alignedLyrics": True}})]
        if args.quality_check:
            cases = [("quality-score", "turbo", {**parameters, "quality": {
                "planning": True, "plannerModel": "acestep-5Hz-lm-0.6B", "seed": 4242,
                "candidates": 1, "candidateQuality": True}})]
    elif text_matrix:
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
        if args.format_check:
            cases = [row for row in cases if row[0] in {"format-text", "random-example"}]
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
                    if text_matrix:
                        wire_operation = "generate" if name == "render-codes" else name
                        operation_id = f"local.music.acestep/music.{wire_operation}.{model}"
                    else:
                        operation = "generate" if planner_matrix else "cover" if args.cover_factors else name
                        operation_id = (f"local.music.acestep/music.{operation}.{model}" if planner_matrix or args.steps or args.cover_factors
                                        else f"std/music.{operation}")
                    identity = {"modelId":model_id,"capabilityKey":"music.generate",
                                "operationId":operation_id,"operationVersion":1}
                    if contracts is not None:
                        contract = next(item for item in contracts["capabilityContracts"] if model_id in item["modelIds"])
                        declaration = next(item for item in contract["operations"] if item["id"] == operation_id)
                        input_digest = declaration["inputSchema"]["digest"]
                        if args.steps:
                            spec = next(item for item in contract["schemas"] if item["digest"] == input_digest)
                            quality_fields = json.loads(spec["schemaJson"])["properties"].get("quality", {}).get("properties", {})
                            if "inferenceSteps" in quality_fields:
                                parameters.setdefault("quality", {})["inferenceSteps"] = args.steps
                    else:
                        profile = sdk / f"source/profiles/music-v1/{name}.input.schema.json"
                        input_digest = hashlib.sha256(profile.read_bytes()).hexdigest()
                    used_roles = []
                    if not planner_matrix and name not in ("generate", "render-codes", "format-text", "random-example"):
                        used_roles.append("source")
                        parameters["sourceAudio"] = "source"
                    if args.reference and (name in ("generate", "cover") or args.cover_factors):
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
                                if name == "format-text" and args.format_check:
                                    assert data["data"]["lyrics"] == parameters["lyrics"]
                                results[name] = {"status":"passed","details":data["data"]}
                            else:
                                assert any(o["media"]["id"] == data["data"]["primaryOutputId"]
                                           and o["media"]["kind"] == "audio" for o in data["outputs"])
                                results[name] = {"status":"passed","outputs":data["outputs"]}
                                if args.candidate_check:
                                    details = data["data"].get("candidates", [])
                                    write(work / f"{name}.details.json", details)
                                    assert len(details) == 2
                                    assert {item["outputId"] for item in details} == {o["media"]["id"] for o in data["outputs"]}
                                    for item in details:
                                        timestamps = re.findall(r"^\[(\d+):(\d+(?:\.\d+)?)\]", item.get("lyricsLrc", ""), re.M)
                                        times = [int(minute) * 60 + float(second) for minute, second in timestamps]
                                        assert times and times == sorted(times) and 0 <= times[0] <= times[-1] <= 8.1
                                        assert item.get("alignmentScores")
                                if args.quality_check:
                                    [item] = data["data"]["candidates"]
                                    write(work / f"{name}.details.json", item)
                                    assert item["outputId"] == data["data"]["primaryOutputId"]
                                    assert item["audioCodes"].startswith("<|audio_code_")
                                    assert item["qualityScore"]["conditions"] and 0 <= item["qualityScore"]["overall"] <= 1
                                if args.adaptation_check or args.model_matrix or args.cover_factors:
                                    report = runtime / "jobs/managed-receipts" / f'{accepted["vendorTaskId"]}.json'
                                    performed = json.loads(report.read_bytes())
                                    expected_quality = parameters["quality"]
                                    assert performed["dit"] == model_id
                                    assert performed["planner"] == expected_quality.get("plannerModel")
                                    if args.adaptation_check:
                                        adaptation = expected_quality.get("adaptationId")
                                        expected = {"id": adaptation, "scale": expected_quality["adaptationScale"]} if adaptation else None
                                        assert performed["adaptation"] == expected
                                    if args.cover_factors:
                                        assert performed["parameters"]["audio_cover_strength"] == expected_quality["coverStrength"]
                                        assert performed["parameters"]["cover_noise_strength"] == expected_quality["coverNoiseStrength"]
                                        assert performed["outputs"][0]["seed"] == 0
                                        assert performed["parameters"]["enable_normalization"] is False
                                        assert performed["parameters"]["fade_in_duration"] == 0.15
                                        assert performed["parameters"]["mp3_sample_rate"] == 44100
                                        assert performed["parameters"]["mp3_bitrate"] == "192k"
                                    write(work / f"{name}.engine.json", performed)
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
                    write(work / "results.json", results)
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
    parser.add_argument("--cpu", action="store_true", help="Put inference and planning on CPU on the test host")
    selection = parser.add_mutually_exclusive_group()
    selection.add_argument("--operation", choices=("generate", "cover", "repaint", "extract", "lego", "complete"))
    selection.add_argument("--compare-planners", action="store_true")
    selection.add_argument("--model-matrix", action="store_true")
    selection.add_argument("--switch-check", action="store_true")
    selection.add_argument("--analysis-check", action="store_true")
    selection.add_argument("--format-check", action="store_true")
    selection.add_argument("--xl-tracks", action="store_true")
    selection.add_argument("--cover-factors", action="store_true")
    selection.add_argument("--adaptation-check", nargs=2, metavar=("LORA_ID", "LOKR_ID"))
    selection.add_argument("--candidate-check", action="store_true")
    selection.add_argument("--quality-check", action="store_true")
    parser.add_argument("--matrix-model", action="append", help="A diffusion variant to include with --model-matrix")
    parser.add_argument("--steps", type=int, help="Override steps when the selected model declares a custom schedule length")
    parser.add_argument("--case-timeout", type=int, default=210)
    args = parser.parse_args()
    if args.matrix_model and not args.model_matrix:
        parser.error("--matrix-model requires --model-matrix")
    text_only = (args.compare_planners or args.model_matrix or args.switch_check or args.format_check
                 or args.adaptation_check or args.candidate_check or args.quality_check or args.operation == "generate")
    if not args.source and not text_only:
        parser.error("--source is required for source-audio operations")
    if args.cover_factors and not args.reference:
        parser.error("--cover-factors requires distinct source and reference audio")
    exercise(args)
