"""Build verified local speech adapter-pack inputs. Does not sign or publish them."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tomllib

import jsonschema
from referencing import Registry, Resource

ROOT = Path(__file__).resolve().parent
PACKAGES = ROOT.parent
SDK = PACKAGES.parents[2] / "bgxiong-adapter-sdk"
TARGET = ROOT / "target"
SOURCES = PACKAGES.parents[2] / "bgxiong-ai-story/resources/model-sources/model-sources.v1.json"
ENGINES = ("indextts", "voxcpm", "piper")


def read(path):
    return json.loads(path.read_text(encoding="utf-8-sig"))


def write(path, value):
    path.parent.mkdir(exist_ok=True, parents=True)
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf8", newline="\n")


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def compile_spec(name):
    source = PACKAGES / name
    plugin = f"local.tts.{name}"
    spec = read(source / "plugin.json")
    version = tomllib.loads((source / "adapter/Cargo.toml").read_text())["package"]["version"]
    schemas = []
    def register(schema):
        ref = dict(id=json.loads(schema)["$id"], digest=hashlib.sha256(schema.encode()).hexdigest())
        schemas.append({**ref, "schemaJson": schema})
        return ref

    def schema(filename):
        return register((SDK / "profiles/speech-v1" / (filename + ".schema.json")).read_text(encoding="utf8"))

    schema("synthesize.input")
    schema("descriptor")
    config = schema("configuration")
    operation = dict(id="std/speech.synthesize", version=3, label="语音合成",
                     inputSchema=schema("synthesize-v3.input"), outputSchema=schema("synthesize-v2.output"),
                     resumeSchema=schema("resume"), uiSchema={"controls": []}, mediaSlots=[],
                     execution=dict(mode="synchronous", streaming=False, cancellation="unsupported",
                                    resumable=False, remoteIdempotency=False),
                     outputSlots=[dict(role="audio", kind="audio", minCount=1, maxCount=1)])
    fields = {f["pointer"] for f in spec["speech"]["fields"]}
    for role, pointer in (("speaker", "/reference/audio"), ("emotion", "/emotionControl/audio")):
        if pointer in fields:
            operation["mediaSlots"].append(dict(role=role, inputPointer=pointer,
                                                  mediaKind="audio", minCount=0, maxCount=1))
    if "extensions" in spec["speech"]:
        definitions = read(source / "extension-schemas.json")
        for item in spec["speech"]["extensions"]:
            key = item["key"]
            schema_id = f"https://bgxiong.local/vendor-adapter/v2/{plugin}/{key}.schema.json"
            item["schema"] = register(json.dumps({"$schema": "https://json-schema.org/draft/2020-12/schema",
                                                  "$id":schema_id, **definitions[key]}, separators=(",",":")))
    capability = dict(schemaVersion=2, localId="speech", capabilityKey="audio.synthesize",
                      transportSlot="speech", modelIds=[spec["modelId"]], configurationSchema=config,
                      operations=[operation], schemas=schemas)
    caps = dict(schemaVersion=2, pluginId=plugin, pluginVersion=version, capabilityContracts=[capability])
    return spec, caps


def validate(bundle, inventory):
    schemas = [read(path) for group in ("local-runtime-v1", "speech-v1")
               for path in (SDK / "profiles" / group).glob("*.schema.json")]
    registry = Registry().with_resources((x["$id"], Resource.from_contents(x)) for x in schemas)
    for doc, file in ((bundle,"bundle"), (inventory,"runtime")):
        definition = read(SDK / f"profiles/local-runtime-v1/{file}.schema.json")
        jsonschema.Draft202012Validator(definition, registry=registry).validate(doc)


def registered_resources(spec, source_file):
    by_id = {item["resourceId"]: item for item in read(source_file)["resources"]}
    rows = []
    for entry in spec["resources"]:
        source = by_id[entry["resourceId"]]
        if source["sha256"] != entry["sha256"] or source["bytes"] not in (None, entry["bytes"]):
            raise ValueError("local archive and model source registry disagree")
        address = next(x["url"] for x in source["sources"] if x["kind"] == "custom")
        rows.append(dict(id=entry["target"], version=entry["version"], kind=entry["kind"],
                         source={"kind":"download", "url":address}, sha256=entry["sha256"],
                         byteLength=str(entry["bytes"])))
    return rows


def provisioning(bundle, lifetime, resource_version):
    runtime, = bundle["runtimes"]
    model, = bundle["models"]
    if not bundle.get("resources"):
        raise ValueError("cannot provision without verified runtime and model resources")
    selection = dict(modelId=model["modelId"], runtimeId=runtime["id"], device=runtime["device"],
                     profile=runtime["defaultProfile"], lifetime=lifetime)
    result = dict(schemaVersion=2,resourceVersion=resource_version,bundle=bundle,combinations=[selection])
    schemas = [read(path) for group in ("local-runtime-v1", "speech-v1")
               for path in (SDK / "profiles" / group).glob("*.schema.json")]
    registry = Registry().with_resources((x["$id"], Resource.from_contents(x)) for x in schemas)
    schema = read(SDK / "profiles/local-runtime-v1/provisioning.schema.json")
    jsonschema.Draft202012Validator(schema,registry=registry).validate(result)
    return result


def build(name, out, cli, worker, model_sources):
    spec, caps = compile_spec(name)
    version, plugin = caps["pluginVersion"], caps["pluginId"]
    source = PACKAGES / name
    if read(source / "adapter/src/capabilities.json") != caps:
        raise ValueError("refresh capabilities using --generate after changing descriptors")
    cargo = ["cargo", "build", "--locked", "--offline", "--release", "--target-dir", str(TARGET)]
    subprocess.run([*cargo, "--target", "wasm32-wasip2", "--manifest-path", str(source/"adapter/Cargo.toml")],
                   check=True)
    pack = out / plugin / version / "adapter-pack"
    companion = pack / "companion"
    companion.mkdir(parents=True, exist_ok=False)
    wasm = pack / "adapter.wasm"
    shutil.copyfile(TARGET / f"wasm32-wasip2/release/bgx_{name}_speech.wasm", wasm)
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
    write(pack.parent / "model-presentation.json",
          {spec["modelId"]: {key:spec[key] for key in ("displayName","vendor","summary")}})
    files = {file:source / "companion" / file for file in spec["files"]}
    if spec["executable"]["source"] == "resource":
        files[spec["entry"]] = ROOT / "server.py"
    else:
        subprocess.run([*cargo, "--manifest-path", str(source / "companion/Cargo.toml")], check=True)
        files[spec["entry"]] = TARGET / "release" / spec["entry"]
    inventory = dict(schemaVersion=1, files=[])
    for file, origin in sorted(files.items()):
        path = companion / file
        if not path.resolve().is_relative_to(companion.resolve()) or origin.is_symlink():
            raise ValueError("unsafe companion file")
        path.parent.mkdir(exist_ok=True, parents=True)
        shutil.copyfile(origin, path)
        inventory["files"].append(dict(path=file, sha256=digest(path), byteLength=str(path.stat().st_size)))
    write(companion / "files.json", inventory)
    resources = read(source / "resources.json")
    registered = registered_resources(resources, model_sources)
    for item in resources["resources"]:
        if item["resourceId"] != "archive/" + item["sha256"] or item["bytes"] <= 0:
            raise ValueError("unexpected local resource identity")
    write(pack.parent / "resources.json", resources)

    runtime_ids = [item["id"] for item in registered if item["kind"] != "model"]
    model_ids = [item["id"] for item in registered if item["kind"] == "model"]
    runtime = dict(id=f"{name}-windows-x64", version=resources["revision"], os="windows", arch="x86_64",
                   code=dict(path="companion/files.json",sha256=digest(companion/"files.json")),
                   executable=spec["executable"], resourceIds=runtime_ids,
                   defaultProfile=spec["device"], profiles=[{"id":spec["device"]}],
                   readinessTimeoutMs=900000, concurrency=1, cancel="none",device=spec["device"])
    if "args" in spec:
        runtime["args"] = spec["args"]
    bundle = dict(schemaVersion=1,packageId=plugin,version=version,
                  adapter=dict(path=wasm.name,sha256=digest(wasm)),runtimes=[runtime],
                  models=[dict(modelId=spec["modelId"],runtimeId=runtime["id"],
                               resourceIds=model_ids,speech=spec["speech"])],resources=registered)
    validate(bundle, inventory)
    write(pack/"tts-bundle.json",bundle)
    if registered:
        doc = provisioning(bundle, spec["lifetime"], resources["revision"])
        small = pack.parent / "provisioning.json"
        write(small, doc)
        shutil.copyfile(small, out / f"{plugin}-{version}.provisioning.json")
    else:
        print(f"{plugin}: development transport only, missing verified provisioning resources")

    shutil.copyfile(PACKAGES.parents[1]/"LICENSE",pack.parent/"LICENSE")
    shutil.copyfile(source/"NOTICE.md",pack.parent/"NOTICE.md")
    subprocess.run([str(cli),"check","--sdk",str(worker.parent),"--worker",str(worker),
                    "--project",str(pack)],check=True)
    print(f"{plugin} {version} {digest(wasm)}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine", choices=(*ENGINES,"all"))
    parser.add_argument("--generate", action="store_true")
    parser.add_argument("--out", type=Path)
    parser.add_argument("--model-sources",type=Path,default=SOURCES)
    parser.add_argument("--cli",type=Path,default=SDK/"target/debug/bgx-adapter-v2.exe")
    parser.add_argument("--worker",type=Path,default=SDK/"target/debug/bgx-adapter-v2-worker.exe")
    options=parser.parse_args()
    for name in ENGINES if options.engine == "all" else [options.engine]:
        if options.generate:
            write(PACKAGES / name / "adapter/src/capabilities.json", compile_spec(name)[1])
        elif options.out:
            build(name, options.out.resolve(), options.cli.resolve(), options.worker.resolve(), options.model_sources.resolve())
        else:
            parser.error("choose --generate or --out")
