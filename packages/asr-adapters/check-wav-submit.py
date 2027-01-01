"""Submit synthetic PCM through a built adapter. Never grant outbound HTTP or real keys."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import wave

HERE = Path(__file__).resolve().parent
PROFILES = HERE.parents[2] / "bgxiong-adapter-sdk/profiles/speech-analysis-v1"
SEGMENT_SAMPLES = 90 * 16000


def schema_digest(name):
    contents = (PROFILES / (name + ".input.schema.json")).read_bytes()
    return hashlib.sha256(contents.replace(b"\r\n", b"\n")).hexdigest()


def record(runtime, root, config, payload, ws):
    sdk = runtime / "adapter-sdk-v2"
    cli = runtime / "bgx-adapter-v2.exe"
    plugin = config["bindingId"]
    invocation = dict(bindingId=plugin, profileId=plugin, protocolVersion=2, negotiatedVersion=2,
                      operation="submit", requestId="transcribe.offline", capabilitySlot="generic",
                      budgetMs=120000, enabledFeatures=[], payloadJson=json.dumps(payload))
    for name, value in (("config", config), ("input", invocation)):
        (ws.parent / name).write_text(json.dumps(value), encoding="utf8")
    trace = ws / "receipts/trace.json"
    run = subprocess.run([cli, "record", "--sdk", sdk, "--worker", sdk / "bgx-adapter-v2-worker.exe",
                          "--package", root / "package", "--workspace", ws, "--config", ws.parent / "config",
                          "--input", ws.parent / "input", "--output", ws / "receipts/out.json",
                          "--transcript", trace, "--seed", "1", "--now-unix-ms", "1800000000000"],
                         capture_output=True, timeout=150)
    if not trace.exists():
        raise RuntimeError((run.stderr + run.stdout).decode("utf8", "replace")[-600:])
    submit, = [i for i in json.loads(trace.read_bytes())["transcript"]["invocations"]
               if i["invocation"]["operation"] == "submit"]
    if any(p.stat().st_size for p in ws.rglob("before-send.jsonl")):
        raise RuntimeError(f"{plugin}: offline test attempted network access")
    return submit["response"], submit["ports"]


def check_policy(runtime, root, config, model, version, inputs, expected):
    config = dict(config, configuration={}, media=[])
    schema = "transcribe-policy" if version == 1 else "transcribe-policy-v2"
    payload = dict(schemaVersion=2, modelId=model, capabilityKey="speech.transcribe.policy",
                   operationId="std/speech.transcribe.policy", operationVersion=version,
                   inputSchemaDigest=schema_digest(schema), input=inputs, configuration={}, media=[], uploads=[])
    with tempfile.TemporaryDirectory(prefix="asr-policy-") as folder:
        ws = Path(folder) / "ws"
        subprocess.run([runtime / "bgx-adapter-v2.exe", "workspace-create", "--workspace", ws],
                       capture_output=True, check=True, timeout=30)
        response, calls = record(runtime, root, config, payload, ws)
        if calls:
            raise RuntimeError((model, inputs, "policy attempted host I/O", calls))
        if expected is None:
            if response.get("error", {}).get("code") != "INVALID_INPUT":
                raise RuntimeError((model, inputs, "invalid policy accepted", response))
        else:
            result = json.loads(response.get("dataJson", "{}"))
            if (result.get("kind") != "completed" or result.get("data") != expected
                    or result.get("usage") is not None or result.get("outputs") != []):
                raise RuntimeError((model, inputs, "unexpected policy response", response))


def check_audio(runtime, root, config, model, samples, rate):
    with tempfile.TemporaryDirectory(prefix="asr-port-") as folder:
        ws = Path(folder) / "ws"
        subprocess.run([runtime / "bgx-adapter-v2.exe", "workspace-create", "--workspace", ws],
                       capture_output=True, check=True, timeout=30)
        audio = ws / "fixture.wav"
        with wave.open(str(audio), "wb") as out:
            out.setparams((1, 2, rate, 0, "NONE", ""))
            out.writeframes(bytes(2 * samples))
        data = audio.read_bytes()
        config = dict(config, media=[dict(id="captured-audio", path=str(audio), kind="audio")])
        payload = dict(schemaVersion=2, modelId=model, capabilityKey="speech.transcribe",
                       operationId="std/speech.transcribe", operationVersion=1,
                       inputSchemaDigest=schema_digest("transcribe"),
                       input=dict(schemaVersion=1, audio=dict(mediaId="captured-audio"), language="zh", timing="textOnly"),
                       configuration=config["configuration"], uploads=[],
                       media=[dict(id="captured-audio", handle="pending", kind="audio", mime="audio/x-wav",
                                   fileName=hashlib.sha256(data).hexdigest()+".wav", byteLength=str(len(data)))])
        response, calls = record(runtime, root, config, payload, ws)
        methods = [p["call"]["method"] for p in calls]
        expected = "PERMISSION_DENIED" if rate == 16000 else "INVALID_INPUT"
        if (methods[:2] != ["host-media.info", "host-media.read"]
                or calls[1]["result"].get("ok") != list(data[:44])
                or (rate == 16000 and methods[2:] != ["host-http.execute"])
                or (rate != 16000 and len(methods) != 2)
                or response.get("error", {}).get("code") != expected):
            raise RuntimeError((model, samples, rate, methods, response.get("error")))


def check(runtime, root):
    manifest = json.loads((root / "package/manifest.json").read_bytes())
    plugin = manifest["pluginId"]
    model = plugin.removeprefix("local.bgx.bailian-")
    config = json.loads((root / "adapter-install.json").read_bytes())["hostConfig"]
    config.pop("budgetMs")
    config["configuration"]["endpointBaseUrl"] = "https://offline.cn-beijing.maas.aliyuncs.com"
    config["network"]["origins"] = []
    config["credentials"] = []
    limit = 3_520_000 if model == "qwen3-asr-flash" else 4_800_000
    chat = dict(schemaVersion=1, usage="chatMessage")
    continuous = dict(schemaVersion=2, usage="continuousDictation")
    check_policy(runtime, root, config, model, 1, chat, dict(chat, strategy="wholeFile", maxBatchSamples=limit))
    check_policy(runtime, root, config, model, 2, dict(continuous, segmentMaxSamples=SEGMENT_SAMPLES),
                 dict(continuous, strategy="pauseBoundedFile", maxBatchSamples=SEGMENT_SAMPLES))
    check_policy(runtime, root, config, model, 1, dict(schemaVersion=1, usage="continuousDictation"), None)
    check_policy(runtime, root, config, model, 2, dict(continuous, segmentMaxSamples=limit + 1), None)
    for samples, rate in [(8000, 16000), (SEGMENT_SAMPLES, 16000), (8000, 8000)]:
        check_audio(runtime, root, config, model, samples, rate)
    print(plugin, manifest["version"], "chat @1 and dictation @2 local, legacy and oversize rejected,"
          " short and 90 s WAV reached denied HTTP, invalid WAV rejected", flush=True)


def qualify(build):
    # Recompile before issuing evidence. Never bless a stale installed Wasm by only hashing sources.
    import sys
    repo = HERE.parents[1]
    sys.path.insert(0, str(repo / "scripts"))
    from asr_release import LOCK, inventory
    rows = json.loads((repo / "release/current.json").read_bytes())["packages"]
    before = inventory(repo, rows)
    if not before:
        raise RuntimeError("No ASR packages registered")
    for row in rows:
        if row["pluginId"] not in before:
            continue
        project = (repo / row["sourceManifest"]).parent
        subprocess.run(["pwsh", "-NoProfile", "-File", HERE / "Build-InstallCandidate.ps1",
                        "-Project", project, "-SdkBuild", build], check=True)
        directory = repo / "artifacts/current" / row["pluginId"] / row["version"]
        for item in row["files"]:
            if hashlib.sha256((directory / item["path"]).read_bytes()).hexdigest() != item["sha256"]:
                raise RuntimeError(f"Unverified release input: {item['source']}")
        check(build / "runtime", directory)
    if before != inventory(repo, rows):
        raise RuntimeError("ASR inputs changed during qualification")
    (repo / LOCK).write_bytes((json.dumps(before, sort_keys=True, indent=2) + "\n").encode())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--qualify", type=Path, help="rebuild and lock the family using this SDK build")
    parser.add_argument("paths", nargs="*", type=Path, help="runtime followed by installation directories")
    args = parser.parse_args()
    if args.qualify and not args.paths:
        qualify(args.qualify.resolve())
    elif not args.qualify and len(args.paths) >= 2:
        for root in args.paths[1:]:
            check(args.paths[0].resolve(), root.resolve())
    else:
        parser.error("provide --qualify SDK_BUILD or RUNTIME INSTALL_DIR ...")
