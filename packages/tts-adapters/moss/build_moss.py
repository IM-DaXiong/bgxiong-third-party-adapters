"""Assemble an offline adapter candidate. Never download or package model weights."""
from pathlib import Path
import argparse
import copy
import hashlib
import json
import shutil
import subprocess
import sys
import zipfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "local-tts-common"))
from build import SDK, TARGET, compile_spec, digest, validate, write
from referencing import Registry, Resource
from jsonschema import Draft202012Validator

PORTABLE_SHA = "ff5bd6f59d5ab11b765f0b1253df74da63b4edf153845d68064ddfa2decc410f"


def contract():
    spec, caps = compile_spec("moss")
    c = caps["capabilityContracts"][0]
    c["modelIds"] = list(spec["models"])
    record = next(item for item in c["schemas"] if item["id"] == c["configurationSchema"]["id"])
    schema = json.loads(record["schemaJson"])
    schema["$id"] = "https://bgxiong.local/vendor-adapter/v2/local.tts.moss/configuration.schema.json"
    schema["properties"]["modelId"] = {"enum": c["modelIds"]}
    schema["required"].append("modelId")
    raw = json.dumps(schema, separators=(",", ":"))
    ref = dict(id=schema["$id"], digest=hashlib.sha256(raw.encode()).hexdigest())
    record.update(ref, schemaJson=raw)
    c["configurationSchema"] = ref
    return spec, caps


def descriptor(spec, model):
    result = copy.deepcopy(spec["speech"])
    if model == "moss_tts_v15":
        result["languages"] = ["zh", "en"]
        result["fields"].append(dict(pointer="/language", support="supported", values=["zh", "en"]))
    elif model == "moss_tts_local":
        next(f for f in result["fields"] if f["pointer"] == "/seed")["numericRange"]["max"] = 4294967295
    else:
        raise ValueError(model)
    return result


def provision(spec, caps, wasm, inventory):
    runtime = dict(id="moss-windows-x64", version="0.9.9", os="windows", arch="x86_64",
                   code=dict(path="companion/files.json", sha256=inventory),
                   executable=dict(source="code", path="moss-session.exe"), resourceIds=[],
                   defaultProfile="cpu", profiles=[{"id":"cpu"}], readinessTimeoutMs=900000,
                   concurrency=1, cancel="none", device="cpu")
    bundle = dict(schemaVersion=1, packageId=caps["pluginId"], version=caps["pluginVersion"],
                  adapter=dict(path="adapter.wasm", sha256=wasm), runtimes=[runtime],
                  resources=spec["resources"], models=[
                      dict(modelId=id, runtimeId=runtime["id"], resourceIds=[id+".gguf"],
                           speech=descriptor(spec,id)) for id in spec["models"]])
    doc = dict(schemaVersion=2, resourceVersion="1.0.0", bundle=bundle, combinations=[
        dict(modelId=id, runtimeId=runtime["id"], profile="cpu", device="cpu", lifetime="resident")
        for id in spec["models"]])
    schemas = [json.loads(p.read_text(encoding="utf8")) for group in ("local-runtime-v1","speech-v1")
               for p in (SDK/"profiles"/group).glob("*.schema.json")]
    reg = Registry().with_resources((x["$id"],Resource.from_contents(x)) for x in schemas)
    Draft202012Validator(next(x for x in schemas if x["$id"].endswith("/provisioning.schema.json")),
                         registry=reg).validate(doc)
    return doc


def candidate(out, archive, spec, caps, cli, worker):
    if digest(archive) != PORTABLE_SHA:
        raise ValueError("Expected the pinned CPU portable distribution")
    version, plugin = caps["pluginVersion"], caps["pluginId"]
    cargo = ["cargo","build","--offline","--locked","--release"]
    subprocess.run([*cargo, "--target-dir",str(TARGET),"--target","wasm32-wasip2",
                    "--manifest-path",str(HERE/"adapter/Cargo.toml")], check=True)
    subprocess.run([*cargo,"--manifest-path",str(HERE/"companion/Cargo.toml"),
                    "--target-dir",str(HERE/"companion/target")],check=True)
    pack = out / plugin / version / "adapter-pack"
    companion = pack / "companion"
    companion.mkdir(parents=True,exist_ok=False)
    wasm = pack / "adapter.wasm"
    shutil.copyfile(TARGET/"wasm32-wasip2/release/bgx_moss_speech.wasm", wasm)
    manifest = dict(schemaVersion=2, pluginId=plugin, version=version, displayName=spec["displayName"],
                    protocolRange={"min":2, "max":2}, requiredFeatures=[], optionalFeatures=[],
                    entry=wasm.name, language="rust", artifactSha256=digest(wasm), publisherId=None,
                    publisherKeyId=None, requestedCapabilities=dict(
                        endpointPolicy=["userConfigurable","allowPrivateNetwork"], networkHosts=[],
                        allowPrivateNetwork=True, auth=["none"], mediaSlots=["audio"],
                        embeddedHeaders=[], stateBytes=0),
                    limits=dict(memoryBytes=33554432, fuel=100000000, wallMs=600000, outputBytes=33554432))
    write(pack / "manifest.json", manifest)
    inventory_text = "".join(f"{digest(pack / name)} {name}\n" for name in ("adapter.wasm", "manifest.json"))
    (pack / "manifest.sha256").write_text(inventory_text, encoding="ascii", newline="\n")
    shutil.copyfile(HERE/"companion/target/release/moss-session.exe", companion/"moss-session.exe")
    with zipfile.ZipFile(archive) as z:
        for name in z.namelist():
            if Path(name).name == name and (name in ("audiocpp_server.exe","LICENSE") or name.endswith(".dll")):
                (companion/name).write_bytes(z.read(name))
    for name in ("audiocpp_server.exe","LICENSE","ggml.dll"):
        if not (companion/name).is_file():
            raise ValueError("Incomplete audio.cpp runtime")
    inventory = dict(schemaVersion=1, files=[
        dict(path=p.name, byteLength=str(p.stat().st_size), sha256=digest(p))
        for p in sorted(companion.iterdir())])
    write(companion/"files.json", inventory)
    doc = provision(spec,caps,digest(wasm),digest(companion/"files.json"))
    validate(doc["bundle"],inventory)
    write(pack/"tts-bundle.json",doc["bundle"])
    write(pack.parent/"model-presentation.json",{
        id:dict(displayName=name,vendor="OpenMOSS",summary="本地语音合成与参考音克隆")
        for id,name in spec["models"].items()})
    shutil.copyfile(HERE/"NOTICE.md",pack.parent/"NOTICE.md")
    shutil.copyfile(HERE.parents[2]/"LICENSE",pack.parent/"LICENSE")
    subprocess.run([str(cli),"check","--sdk",str(worker.parent),"--worker",str(worker),
                    "--project",str(pack)],check=True)
    preview = out/f"{plugin}-{version}.provisioning.json"
    write(preview,doc)
    shutil.copyfile(preview,pack.parent/"provisioning.json")
    write(out/f"{plugin}-{version}.dependencies.json",[
        dict(kind="sdkSpeech",contractVersion=2,resourceVersion=doc["resourceVersion"],
             provisioningBytes=preview.stat().st_size,provisioningSha256=digest(preview))])
    with zipfile.ZipFile(out/f"{plugin}-{version}.zip","x",zipfile.ZIP_DEFLATED) as z:
        for p in sorted(pack.parent.rglob("*")):
            if p.is_file():
                z.write(p,p.relative_to(pack.parent).as_posix())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--generate",action="store_true")
    parser.add_argument("--archive",type=Path)
    parser.add_argument("--out",type=Path)
    parser.add_argument("--cli",type=Path,default=SDK/"target/debug/bgx-adapter-v2.exe")
    parser.add_argument("--worker",type=Path,default=SDK/"target/debug/bgx-adapter-v2-worker.exe")
    opts = parser.parse_args()
    spec, caps = contract()
    generated = HERE/"adapter/src/capabilities.json"
    if opts.generate:
        write(generated,caps)
    elif opts.out and opts.archive and json.loads(generated.read_text(encoding="utf8")) == caps:
        candidate(opts.out.resolve(),opts.archive,spec,caps,opts.cli.resolve(),opts.worker.resolve())
    else:
        parser.error("refresh --generate, then provide --out and --archive")
