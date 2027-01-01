"""Submit synthetic PCM through a built adapter. Never grant outbound HTTP or real keys."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import wave

HERE = Path(__file__).resolve().parent
SCHEMA = HERE.parents[2] / "bgxiong-adapter-sdk/profiles/speech-analysis-v1/transcribe.input.schema.json"


def check(runtime, root):
    manifest = json.loads((root / "package/manifest.json").read_bytes())
    plugin = manifest["pluginId"]
    model = plugin.removeprefix("local.bgx.bailian-")
    config = json.loads((root / "adapter-install.json").read_bytes())["hostConfig"]
    config.pop("budgetMs")
    config["configuration"]["endpointBaseUrl"] = "https://offline.cn-beijing.maas.aliyuncs.com"
    config["network"]["origins"] = []
    config["credentials"] = []
    sdk = runtime / "adapter-sdk-v2"
    cli = runtime / "bgx-adapter-v2.exe"
    with tempfile.TemporaryDirectory(prefix="asr-port-") as folder:
        base = Path(folder)
        ws = base / "ws"
        subprocess.run([cli, "workspace-create", "--workspace", ws], capture_output=True, check=True, timeout=30)
        audio = ws / "fixture.wav"
        with wave.open(str(audio), "wb") as out:
            out.setparams((1, 2, 16000, 0, "NONE", ""))
            out.writeframes(bytes(16000))
        data = audio.read_bytes()
        config["media"] = [dict(id="captured-audio", path=str(audio), kind="audio")]
        payload = dict(schemaVersion=2, modelId=model, capabilityKey="speech.transcribe",
                       operationId="std/speech.transcribe", operationVersion=1,
                       inputSchemaDigest=hashlib.sha256(SCHEMA.read_bytes().replace(b"\r\n", b"\n")).hexdigest(),
                       input=dict(schemaVersion=1, audio=dict(mediaId="captured-audio"), language="zh", timing="textOnly"),
                       configuration=config["configuration"], uploads=[],
                       media=[dict(id="captured-audio", handle="pending", kind="audio", mime="audio/x-wav",
                                   fileName=hashlib.sha256(data).hexdigest()+".wav", byteLength=str(len(data)))])
        invocation = dict(bindingId=plugin, profileId=plugin, protocolVersion=2, negotiatedVersion=2,
                          operation="submit", requestId="transcribe.offline", capabilitySlot="generic",
                          budgetMs=120000, enabledFeatures=[], payloadJson=json.dumps(payload))
        for name, value in (("config", config), ("input", invocation)):
            (base / name).write_text(json.dumps(value), encoding="utf8")
        trace = ws / "receipts/trace.json"
        run = subprocess.run([cli, "record", "--sdk", sdk, "--worker", sdk / "bgx-adapter-v2-worker.exe",
                              "--package", root / "package", "--workspace", ws, "--config", base / "config",
                              "--input", base / "input", "--output", ws / "receipts/out.json",
                              "--transcript", trace, "--seed", "1", "--now-unix-ms", "1800000000000"],
                             capture_output=True, timeout=150)
        if not trace.exists():
            raise RuntimeError((run.stderr + run.stdout).decode("utf8", "replace")[-600:])
        submit, = [i for i in json.loads(trace.read_bytes())["transcript"]["invocations"]
                   if i["invocation"]["operation"] == "submit"]
        calls = submit["ports"]
        methods = [p["call"]["method"] for p in calls]
        if (methods[:2] != ["host-media.info", "host-media.read"]
                or calls[1]["result"].get("ok") != list(data[:44])
                or methods[-1] != "host-http.execute"
                or submit["response"].get("error", {}).get("code") != "PERMISSION_DENIED"
                or any(p.stat().st_size for p in ws.rglob("before-send.jsonl"))):
            raise RuntimeError((plugin, methods, submit["response"].get("error")))
        print(plugin, manifest["version"], "WAV header OK, reached denied HTTP port", flush=True)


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
