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
        case = self.server.case
        if self.path == "/history/" + case:
            self.server.queries += 1
            self.reply({case: dict(status=dict(status_str="success", completed=True),
                                  outputs={"92": dict(images=[dict(type="output", filename=case + ".mp4", subfolder="video")])})})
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
    for i in range(7):
        ff(f"color=c=0x1{i}34{i}6:s=128x128", f"frame-{i}.png", "-frames:v", "1")
    ff("sine=frequency=440:duration=1", "sample.wav")
    ff("color=s=640x640:r=24:d=1", "square.mp4", "-c:v", "libx264", "-pix_fmt", "yuv420p")
    ff("color=s=864x480:r=24:d=1", "mock.mp4", "-c:v", "libx264", "-pix_fmt", "yuv420p")


def verify_selector(schema, case):
    """Independent oracle from ComfyUI ResolutionSelector and the original workbench."""
    from math import sqrt
    p = schema["properties"]
    for key, bounds in (("durationSeconds", (1, 30, 5)), ("fps", (6, 120, 24))):
        assert tuple(p[key][k] for k in ("minimum", "maximum", "default")) == bounds, case
    groups = {r["if"]["properties"]["aspectRatio"]["const"]:
              r["then"]["properties"]["resolution"]["enum"] for r in schema["allOf"]}
    for ratio in ("1:1", "2:3", "3:2", "3:4", "4:3", "9:16", "16:9", "21:9"):
        w, h = map(int, ratio.split(":"))
        assert ratio in p["aspectRatio"]["enum"]
        for mp in (0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 0.98, 1, 1.2, 1.5, 1.8, 2):
            scale = sqrt(mp * 1024 * 1024 / (w * h))
            size = f"{round(w * scale / 32) * 32}x{round(h * scale / 32) * 32}"
            assert size in groups[ratio] and size in p["resolution"]["enum"], (case, ratio, mp)
    assert p["resolution"]["default"] in groups[p["aspectRatio"]["default"]]
    assert ("lowVram" in p) == case.endswith("turbo")
    assert ("refImageSize" in p) == (case.startswith("r2v") or case == "turbo")


def verify_graph(case, g):
    first = case.startswith(("i2v", "fl2va", "fastvideo"))
    last = case.startswith(("l2va", "fl2va"))
    refs = case == "turbo" or case.startswith("r2v")
    fast = case == "fastvideo-i2v"
    soundtrack = "soundtrack" in case
    turbo = case.endswith("turbo")
    c = g["136"]["inputs"]
    assert g["136"]["class_type"] == ("MiniMaxH3ReferenceToVideo" if refs else "MiniMaxH3ImageToVideo")
    if fast:
        assert (c["width"], c["height"]) == (["154",0],["154",1])
        assert g["153"]["inputs"]["megapixels"] == 0.4
        assert g["154"]["inputs"]["image"] == ["153",0]
    else:
        assert (c["width"], c["height"]) == ((640,640) if first or last else (864,480))
    assert c["length"] == ["131", 1] and g["131"]["inputs"]["values.a"] == ["132", 0]
    assert g["132"]["inputs"]["value"] == 5 and g["130"]["inputs"]["fps"] == 24
    assert g["124"]["inputs"]["steps"] == (8 if fast else 6 if turbo else 20)
    assert g["142"]["class_type"] == ("MiniMaxH3TurboSampler" if turbo else "KSamplerSelect")
    model = "152" if fast else "141" if turbo else "127"
    assert all(g[index]["inputs"]["model"] == [model, 0] for index in ("124", "126"))
    if fast:
        assert [g[str(i)]["class_type"] for i in range(150, 153)] == [
            "MiniMaxH3SigmaShift", "ModelAttentionBackend", "BlockSparseAttention"]
    assert ("141" in g) == turbo
    assert ("first_frame" in c) == first and ("last_frame" in c) == last
    if first:
        assert c["first_frame"] == ["200", 0]
    if last:
        assert c["last_frame"] == ["201" if first else "200", 0]
    if refs:
        for i in range(7):
            assert c[f"ref_images.ref_image_{i}"] == [str(200 + i), 0]
        assert c["ref_audios.ref_audio_0"] == ["300", 0] and c["audio_vae"] == ["120", 0]
        assert g["300"]["inputs"]["audio"] == "local/sample.wav"
        assert g["138"]["inputs"]["value"].count("<Audio 1>") == 1
    for i in range(7 if refs else int(first) + int(last)):
        assert g[str(200 + i)]["inputs"]["image"] == f"local/frame-{i}.png"
    assert g["130"]["inputs"]["audio"] == ["300" if soundtrack else "121", 0]
    assert g["92"]["inputs"]["video"] == ["130", 0]
    for node in g.values():
        for value in node["inputs"].values():
            if isinstance(value, list):
                assert len(value) == 2 and value[0] in g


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
                     inputMode=json.loads(c["schemas"][0]["schemaJson"])["properties"]["inputMode"]["const"],
                     mediaSlots=o["mediaSlots"]) for c in self.catalog["capabilityContracts"] for o in c["operations"]]
        save(root / "operations.json", dict(package=self.identity, operations=rows))
        print("Operations", root / "operations.json", flush=True)
        assert len(rows) == len({row["modelId"] for row in rows}) == 13
        for contract in self.catalog["capabilityContracts"]:
            verify_selector(json.loads(contract["schemas"][0]["schemaJson"]), contract["localId"])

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
        server.graph, server.uploads = {}, []
        server.views = server.queries = 0
        props = json.loads(c["schemas"][0]["schemaJson"])["properties"]
        values = {k: v.get("default", v.get("const")) for k, v in props.items() if "default" in v or "const" in v}
        assert props["prompt"]["maxLength"] == 2**32 - 1
        values["prompt"] = "长" * 8944 + "尾🎬"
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
            for _ in range(7 if slot["maxCount"] == 9 else 1):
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
        accepted = self.invoke("submit", case, payload, staged)
        assert accepted["kind"] == "accepted" and accepted["vendorTaskId"] == case
        g = server.graph
        save(self.root / (case + "-graph.json"), g)
        assert g["138"]["inputs"]["value"].startswith(values["prompt"])
        verify_graph(case, g)
        result = self.invoke("query", case + "-query",
                             dict(schemaVersion=2, **identity, configuration=config, vendorTaskId=case,
                                  resumeToken=accepted["resumeToken"]), original=case)
        assert result["status"] == "succeeded" and server.views == server.queries == 1, result
        output, = result["outputs"]
        assert output["role"] == "video" and output["media"]["mime"] == "video/mp4"
        assert (self.ws / "objects" / output["media"]["fileName"]).read_bytes() == server.video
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
        Thread(target=server.serve_forever, daemon=True).start()
        sdk = Sdk(options.runtime.resolve(), options.bundle.resolve(), root, "http://127.0.0.1:" + str(server.server_port))
        try:
            fixtures(sdk.ws)
            wide = (sdk.ws / "mock.mp4").read_bytes()
            for c in reversed(sdk.catalog["capabilityContracts"]):
                server.video = (sdk.ws / "square.mp4").read_bytes() if c["localId"].startswith(("i2v","l2va","fl2va","fastvideo")) else wide
                sdk.check(c, server)
        finally:
            server.shutdown()


if __name__ == "__main__":
    main()
