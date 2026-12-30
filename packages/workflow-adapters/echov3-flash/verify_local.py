"""Run the installed WASM via the real SDK against an isolated loopback ComfyUI double."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from threading import Thread
from urllib.parse import urlsplit, parse_qs


def encode(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"))


def load(path):
    return json.loads(path.read_text(encoding="utf-8-sig"))


def save(path, value):
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2), encoding="utf-8")


def sha(data):
    return hashlib.sha256(data).hexdigest()


def digest(value):
    return sha(encode(value).encode())


class LocalComfy(BaseHTTPRequestHandler):
    def reply(self, body, mime="application/json"):
        data = body if isinstance(body, bytes) else encode(body).encode()
        self.send_response(200)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *args):
        pass

    def do_POST(self):
        self.server.requests.append(self.path)
        body = self.rfile.read(int(self.headers["Content-Length"]))
        if self.path == "/upload/image":
            expected = self.server.uploads.pop(0)
            assert expected.read_bytes() in body and b'name="image"' in body
            self.reply(dict(name=expected.name, type="input", subfolder="local"))
        elif self.path == "/prompt":
            assert not self.server.uploads and not self.server.graph
            submission = json.loads(body)
            assert submission["client_id"] == self.server.case
            self.server.graph = submission["prompt"]
            self.reply(dict(prompt_id=self.server.case, node_errors={}))
        else:
            self.send_error(404)

    def do_GET(self):
        self.server.requests.append(self.path)
        case = self.server.case
        if self.path == "/system_stats":
            self.reply({"system":{"comfyui_version":"0.50.0"}})
        elif self.path.startswith("/object_info/"):
            name = self.path.split("/")[-1]
            options = ["clip_vision_h_wan.safetensors","umt5_xxl_fp8_e4m3fn_scaled.safetensors","Wan2.1_VAE.pth"]
            self.reply({name:{"input":{"required":{"clip_name":[options],"vae":[options]}}}})
        elif self.path == "/history/" + case:
            self.server.queries += 1
            self.reply({case: dict(status=dict(status_str="success", completed=True),
                                  outputs={"25": dict(images=[dict(type="output", filename=case + ".mp4", subfolder="video")])})})
        elif urlsplit(self.path).path == "/view":
            self.server.views += 1
            assert parse_qs(urlsplit(self.path).query) == dict(type=["output"], filename=[case + ".mp4"], subfolder=["video"])
            self.reply(self.server.video, "video/mp4")
        else:
            self.send_error(404)


def fixtures(root):
    def ff(source, filename, *params):
        subprocess.run(["ffmpeg", "-loglevel", "error", "-f", "lavfi", "-i", source, *params,
                        str(root / filename)], check=True, timeout=20)
    for i in range(1):
        ff(f"color=c=0x1{i}34{i}6:s=128x128", f"frame-{i}.png", "-frames:v", "1")
    ff("sine=frequency=440:duration=1", "sample.wav")
    ff("color=s=512x768:r=25:d=1", "mock.mp4", "-c:v", "libx264", "-pix_fmt", "yuv420p")


def verify_graph(case, g):
    assert case in ("driving-audio","flexible","speech") and len(g) == 9
    assert g["8"]["inputs"]["image"] == "local/frame-0.png"
    assert g["9"]["inputs"]["audio"] == "local/sample.wav"
    assert g["23"]["inputs"]["audio"] == g["24"]["inputs"]["audio"] == ["9", 0]
    assert g["23"]["inputs"]["image"] == ["8", 0]
    assert g["23"]["inputs"]["prompt"] == "A traveler speaks."
    assert g["21"]["inputs"]["steps"] == 8 and g["21"]["inputs"]["cfg"] == 6
    assert g["25"]["inputs"]["video"] == ["24", 0]


class Sdk:
    def __init__(self, runtime, bundle, root, origin):
        self.root = root
        self.runtime = runtime
        self.sdk = runtime / "adapter-sdk-v2"
        self.package = bundle / "package"
        self.ws = root / "workspace"
        self.cache = root / "cache"
        self.cache.mkdir()
        envelope = load(bundle / "adapter-install.json")
        assert envelope["manifestSha256"] == sha((self.package / "manifest.json").read_bytes())
        self.host = envelope["hostConfig"]
        del self.host["budgetMs"]
        self.host["configuration"]["endpointBaseUrl"] = origin
        self.host["network"]["origins"] = [origin]
        self.host["probe"] = dict(executable=shutil.which("ffprobe"), timeoutMs=30000, frameTimestamps=False)
        self.binding = self.host["bindingId"]
        self.catalog = self.invoke("capabilities", "catalog", {})
        self.identity = dict(pluginId=self.catalog["pluginId"], version=self.catalog["pluginVersion"],
                             digest=sha((self.package / "manifest.sha256").read_bytes()))
        rows = [dict(modelId=c["modelIds"][0], operationId=o["id"], label=o["label"],
                     inputMode=json.loads(c["schemas"][0]["schemaJson"])["properties"].get("inputMode",{}).get("const","speech"),
                     mediaSlots=o["mediaSlots"]) for c in self.catalog["capabilityContracts"] for o in c["operations"]]
        save(root / "operations.json", dict(package=self.identity, operations=rows))
        print("Operations", root / "operations.json", flush=True)
        assert len(rows) == len({row["modelId"] for row in rows}) == 3

    def invoke(self, op, request_id, payload, media=None, original=None):
        path = self.root / (request_id + ".json")
        cfg = self.root / (request_id + "-host.json")
        save(cfg, dict(self.host, media=media or []))
        result = self.ws / "receipts" / path.name
        save(path, dict(protocolVersion=2, operation=op, profileId=self.binding, bindingId=self.binding,
                        capabilitySlot="generic" if op == "capabilities" else "video", requestId=request_id,
                        budgetMs=90000, negotiatedVersion=2, enabledFeatures=[], payloadJson=encode(payload)))
        args = [self.runtime / "bgx-adapter-v2.exe", op, "--sdk", self.sdk,
                "--worker", self.sdk / "bgx-adapter-v2-worker.exe", "--package", self.package,
                "--workspace", self.ws, "--config", cfg, "--input", path, "--output", result,
                "--trusted-compilation-cache", self.cache]
        if not self.ws.exists():
            args.append("--create-workspace")
        if original:
            args += ["--request-id", original]
        run = subprocess.run(args, capture_output=True, timeout=180)
        if run.returncode or not result.exists() or "error" in load(result):
            raise RuntimeError(request_id, run.stdout[-800:], run.stderr[-800:], load(result).get("error") if result.exists() else None)
        return json.loads(load(result)["dataJson"])


    def check(self, c, server):
        op, = c["operations"]
        case = server.case = c["localId"]
        server.graph, server.uploads, server.requests = {}, [], []
        server.views = server.queries = 0
        props = json.loads(c["schemas"][0]["schemaJson"])["properties"]
        values = {k: v.get("default", v.get("const")) for k, v in props.items() if "default" in v or "const" in v}
        values["prompt"] = "A traveler speaks."
        model, = c["modelIds"]
        key, version, oid = c["capabilityKey"], op["version"], op["id"]
        identity = dict(capabilityKey=key, modelId=model, operationId=oid, operationVersion=version)
        definition = dict(**identity, inputSchemaDigest=op["inputSchema"]["digest"])
        config = self.host["configuration"]
        selection = dict(**definition, package=self.identity, bindingId=self.binding, bindingRevision=1,
                         configurationDigest=digest(config), contractDigest=digest(c),
                         capabilityId=digest([self.identity, self.binding, case, model, key, oid, version]))
        staged, media, facts = [], [], []
        index = 0
        for slot in op["mediaSlots"]:
            kind = slot["mediaKind"]
            field = slot["inputPointer"][1:]
            values[field] = []
            for _ in range(1):
                if kind == "image":
                    path = self.ws / f"frame-{index}.png"
                    index += 1
                    mime = "image/png"
                else:
                    path = self.ws / "sample.wav"
                    mime = "audio/x-wav"
                ident, checksum = path.stem, sha(path.read_bytes())
                server.uploads.append(path)
                values[field].append(dict(mediaId=ident))
                media.append(dict(id=ident, kind=kind, mime=mime, fileName=checksum+path.suffix,
                                  handle="pending", byteLength=str(path.stat().st_size)))
                staged.append(dict(id=ident, kind=kind, path=str(path)))
                facts.append(dict(mediaId=ident, kind=kind, mime=mime, sha256=checksum))
        if case == "speech":
            values.pop("prompt")
            values.update(schemaVersion=1,instruction="A traveler speaks.",
                audio=dict(durationMs=1000,sha256=facts[1]["sha256"],sampleRateHz=44100,channels=1),
                parameters={k:v["default"] for k,v in props["parameters"]["properties"].items()})
            facts[0].update(width=128,height=128)
            facts[1].update(values["audio"])
            probe=dict(schemaVersion=2,kind="operation_preflight",**definition,configuration=config,input=values,
                       mediaMetadata=facts,environmentReady=False,requestDigest=digest(values))
            ready=self.invoke("probe",case+"-prepare",probe)
            assert ready["status"]=="ready" and ready["specification"]["frameCount"]==25,ready
            payload=dict(schemaVersion=2,**definition,configuration=config,input=values,media=media,uploads=[])
            server.requests=[]
            return self.complete(case,payload,staged,server,identity,config,media)
        env = dict(ready=True, revisionDigest="e"*64)
        probe = dict(schemaVersion=2, kind="operation_input_preflight", selection=selection,
                     configuration=config, input=values, environment=env, mediaMetadata=facts)
        probe["requestDigest"] = digest(probe)
        prepare = case + "-prepare"
        ready = self.invoke("probe", prepare, probe)
        assert ready["status"] == "ready", ready
        proof = load(self.ws / "cli" / sha(prepare.encode()) / "operation-preparation.json")
        payload = dict(schemaVersion=2, **definition, configuration=config, input=values,
                       media=media, uploads=[], environmentRevisionDigest=env["revisionDigest"], preparation=proof)
        # Changing the seed after preflight must not reach any HTTP endpoint.
        stale = dict(payload, input=dict(values, seed=123))
        try:
            self.invoke("submit", case+"-stale", stale, staged)
        except RuntimeError as err:
            assert "INVALID_INPUT" in str(err) or "PREPARATION" in str(err), err
        else:
            raise AssertionError("stale preparation accepted")
        assert server.requests == [] and not server.graph
        original_package = self.package
        tampered = self.root / ('tampered-'+case)
        shutil.copytree(original_package, tampered)
        with (tampered / 'adapter.wasm').open('ab') as f:
            f.write(b"tamper")
        for mode in ("missing", "tamper", "denied", "worker-missing"):
            self.package = {"missing": self.root / "missing", "tamper": tampered}.get(mode,original_package)
            original_network = self.host["network"]["origins"]
            if mode == "denied": self.host["network"]["origins"] = []
            runtime = self.sdk
            if mode == "worker-missing": self.sdk = self.root / "empty-worker"
            try:
                self.invoke("submit", case+"-"+mode, payload, staged)
            except RuntimeError as err:
                assert "ACCEPTANCE_UNKNOWN" not in str(err), err
            else:
                raise AssertionError("unsafe acceptance: "+mode)
            finally:
                self.sdk = runtime
                self.package = original_package
                self.host["network"]["origins"] = original_network
            assert server.requests == [], server.requests
        self.complete(case,payload,staged,server,identity,config,media)

    def complete(self,case,payload,staged,server,identity,config,media):
        accepted = self.invoke("submit", case, payload, staged)
        assert accepted["kind"] == "accepted" and accepted["vendorTaskId"] == case
        g = server.graph
        save(self.root / (case + "-graph.json"), g)
        verify_graph(case, g)
        result = self.invoke("query", case + "-query",
                             dict(schemaVersion=2, **identity, configuration=config, vendorTaskId=case,
                                  resumeToken=accepted["resumeToken"]), original=case)
        assert result["status"] == "succeeded" and server.views == server.queries == 1, result
        if case=="speech":
            assert result["data"]["receipt"]["drivingAudioSha256"]==payload["input"]["audio"]["sha256"]
            assert result["data"]["video"]["mediaId"]==result["outputs"][0]["media"]["id"]
            assert g["23"]["inputs"]["length"]==25
        output, = result["outputs"]
        assert output["role"] == "video" and output["media"]["mime"] == "video/mp4"
        assert (self.ws / "objects" / output["media"]["fileName"]).read_bytes() == server.video
        assert server.requests[:3] == ["/upload/image", "/upload/image", "/prompt"] and len(server.requests)==5
        print(case, "OK", len(media), "uploads", flush=True)


def main():
    if not __debug__:
        raise RuntimeError("Assertions must be enabled")
    parser = argparse.ArgumentParser()
    for key in ("runtime", "bundle", "output"):
        parser.add_argument("--" + key, type=Path, required=True)
    options = parser.parse_args()
    root = options.output.resolve()
    root.mkdir(parents=True)
    with ThreadingHTTPServer(("127.0.0.1", 0), LocalComfy) as server:
        server.requests = []
        Thread(target=server.serve_forever, daemon=True).start()
        sdk = Sdk(options.runtime.resolve(), options.bundle.resolve(), root, "http://127.0.0.1:" + str(server.server_port))
        try:
            fixtures(sdk.ws)
            server.video = (sdk.ws / "mock.mp4").read_bytes()
            for c in sdk.catalog["capabilityContracts"]:
                sdk.check(c, server)
        finally:
            server.shutdown()


if __name__ == "__main__":
    main()
