"""Build and verify cloud speech packages from the shared SDK contract."""

import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
CLOUD = {
    "seed-tts-30": ("doubao-seed-tts-3.0", "voice.cn-beijing.volces.com", "custom-header",
                    {"std/speech.synthesize": 3, "std/speech.voice.enroll": 4, "std/speech.voice.get": 1}),
    "qwen-audio-4-tts": ("qwen-audio-4-tts", "cn-beijing.maas.aliyuncs.com", "bearer",
                        {"std/speech.synthesize": 3, "std/speech.voice.enroll": 3, "std/speech.voice.get": 1}),
}
PROFILES = {
    **CLOUD,
    "10": ("seed-audio-1.0", "openspeech.bytedance.com", "custom-header",
           {"std/speech.synthesize": 3, "std/speech.voice.enroll": 3}),
    "15": ("doubao-seed-audio-1-5-261128", "ark.cn-beijing.volces.com", "bearer",
           {"std/speech.synthesize": 3, "std/speech.separate": 2,
            "std/speech.dub": 2, "std/speech.voice.enroll": 3, "std/speech.voice.delete": 1,
            "std/speech.voices.list": 2, "std/speech.voice.get": 1}),
}


def load(path):
    return json.loads(path.read_text(encoding="utf-8"))


def write(path, value):
    path.write_bytes((json.dumps(value, ensure_ascii=False, indent=2) + "\n").encode())


def run(*args, cwd=None):
    subprocess.run([str(arg) for arg in args], cwd=cwd, check=True)


def capabilities(project, sdk, model, plugin, version, operations):
    contract = load(sdk / "profiles/speech-v1/fixtures/capability.json")
    contract["modelIds"] = [model]
    # Origin is supplied by the linked account. Reject unrelated settings.
    config_schema_id = f"https://bgxiong.local/vendor-adapter/v2/{plugin}/configuration.schema.json"
    config_schema = json.dumps({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": config_schema_id,
        "type": "object",
        "properties": {"endpointBaseUrl": {"type": "string", "pattern": "^https://"}},
        "additionalProperties": False,
    }, indent=2) + "\n"
    config_ref = {"id": config_schema_id, "digest": hashlib.sha256(config_schema.encode()).hexdigest()}
    contract["configurationSchema"] = config_ref
    contract["schemas"].append({**config_ref, "schemaJson": config_schema})
    if (project / "speech-schemas.json").is_file():
        speech = load(project / "tts-bundle.json")["models"][0]
        contract["schemas"].extend(check_extension_schemas(project, speech, plugin))
    contract["operations"] = [op for op in contract["operations"]
                              if operations.get(op["id"]) == op["version"]]
    if len(contract["operations"]) != len(operations):
        raise ValueError("SDK lacks the required Seed Audio operation versions")
    formats = {
        "std/speech.synthesize": ["raw_audio", "subtitle_srt"] if plugin.endswith("-10")
            else ["raw_audio", "subtitle_srt", "subtitle_jsonl"],
        "std/speech.separate": ["raw_audio"],
        "std/speech.dub": ["raw_audio", "subtitle_srt", "subtitle_jsonl",
                           "source_subtitle_srt", "source_subtitle_jsonl"],
    }
    for operation in contract["operations"]:
        if project.name in CLOUD:
            operation["label"] = {
                "std/speech.synthesize": "语音合成",
                "std/speech.voice.enroll": "创建音色",
                "std/speech.voice.get": "查询音色",
            }[operation["id"]]
        operation["outputSlots"].extend({
            "role": role, "kind": "file", "minCount": 0,
            "maxCount": 6 if operation["id"] == "std/speech.separate" else 1,
        } for role in formats.get(operation["id"], []))
    write(project / "src/capabilities.json", {
        "schemaVersion": 2, "pluginId": plugin, "pluginVersion": version,
        "capabilityContracts": [contract],
    })


def generate_pricing(info):
    # Older clients use pricing/details. Never maintain a second rate table.
    details = info["pricingDetails"]
    entries = details["entries"]
    if [row["region"] for row in entries] != ["cn-beijing"]:
        raise ValueError("Cloud speech packages require Beijing pricing")
    rates = []
    for row in entries:
        if (row["currency"], row["unitQuantity"], row["unit"]) != ("CNY", 10000, "characters"):
            raise ValueError("Unexpected speech pricing unit")
        label = "北京 " if info.get("vendorFamily") == "阿里百炼" else ""
        rates.append(label + row["inputPrice"] + " 元/万字符")
    output, = {row["outputBilling"] for row in entries}
    rates.append({"not_stated": "输出音频未单列费用", "free": "输出不计费"}[output])
    info["pricing"] = "，".join(rates)
    lines = {line["label"]: line for line in info["details"]}
    lines["价格来源"]["value"] = f'{details["sourceUrl"]} （{details["checkedAt"]}）'
    for fee in details.get("extras", []):
        if (fee["currency"], fee["unit"], fee["label"]) != ("CNY", "voice", "后付费音色槽位"):
            raise ValueError("Unexpected speech extra")
        lines["音色槽位"]["value"] = f'后付费 {fee["price"]} 元/音色，预付费 28–138 元/音色'


def check_caps(args, stage, config, expected):
    # Exercise the packed guest with the exact installation host configuration.
    binding = config["bindingId"]
    # The application owns budget selection and injects media before invoking the CLI.
    runtime_config = {k: v for k, v in config.items() if k != "budgetMs"}
    runtime_config["media"] = []
    write(stage / "host.json", runtime_config)
    write(stage / "invoke.json", {
        "protocolVersion": 2, "operation": "capabilities", "profileId": binding,
        "bindingId": binding, "capabilitySlot": "generic", "requestId": "check-caps",
        "budgetMs": config["budgetMs"]["capabilities"], "negotiatedVersion": 2,
        "enabledFeatures": [], "payloadJson": "{}",
    })
    workspace = stage / "workspace"
    receipt = workspace / "receipts/caps.json"
    subprocess.run([
        args.cli, "caps", "--sdk", args.worker.parent, "--worker", args.worker,
        "--package", stage / "install/package", "--workspace", workspace,
        "--config", stage / "host.json", "--input", stage / "invoke.json",
        "--output", receipt, "--create-workspace",
    ], check=True, stdout=subprocess.DEVNULL)
    if json.loads(load(receipt)["dataJson"]) != expected:
        raise ValueError("Packed capabilities differ from the generated contract")
    print(f'{expected["pluginId"]}@{expected["pluginVersion"]}: caps verified')


def check_extension_schemas(source, model, plugin):
    """Embed every extension in the operation's SDK registry, including its exact digest."""
    definitions = load(source / "speech-schemas.json")
    declared = set()
    records = []
    for entry in model["speech"]["extensions"]:
        key = entry["key"]
        schema_id = f"https://bgxiong.local/vendor-adapter/v2/{plugin}/{key}.schema.json"
        if entry["namespace"] != plugin or key in declared:
            raise ValueError("Invalid extension identity")
        declared.add(key)
        encoded = json.dumps({"$schema": "https://json-schema.org/draft/2020-12/schema",
                              "$id": schema_id, **definitions[key]}, separators=(",", ":"), allow_nan=False)
        ref = {"id": schema_id, "digest": hashlib.sha256(encoded.encode("utf-8")).hexdigest()}
        if ref != entry["schema"]:
            raise ValueError(f"Extension digest mismatch: {schema_id}")
        records.append({**ref, "schemaJson": encoded})
    if declared != set(definitions):
        raise ValueError("Orphan extension schemas")
    catalog = model["voiceCatalog"]
    policy = catalog["policy"]
    if policy["defaultVoice"] not in {v["id"] for v in catalog["voices"]}:
        raise ValueError("Default voice missing from the package")
    fields = definitions
    if fields[policy["customFlag"]].get("readOnly") is not True:
        raise ValueError("Voice authorization marker must be read-only")
    for key in policy["voiceExtensions"]:
        if key not in fields:
            raise ValueError(f"Missing voice extension: {key}")
    return records


def install_envelope(source, code):
    envelope = load(source / "installation/adapter-install.template.json")
    # Older clients reject unknown installation fields before binding a credential.
    if code in CLOUD and envelope.get("requiredSpeechProfile") != "cloud-tts-v1":
        raise ValueError(f"{code} requires the cloud-tts-v1 speech host")
    if code == "qwen-audio-4-tts" and envelope["authentication"]["fields"][0]["accountOriginHostSuffix"] != PROFILES[code][1]:
        raise ValueError("Qwen Audio requires a Beijing workspace")
    envelope["hostConfig"]["configuration"] = {}
    return envelope


def build(args, code):
    model, origin, auth, operations = PROFILES[code]
    cloud = code in CLOUD
    source = HERE / (code if cloud else f"seed-audio-{code}")
    plugin = "local.bgx." + source.name
    workspace = code == "qwen-audio-4-tts"
    version = tomllib.loads((source / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    destination = ROOT / "artifacts/current" / plugin / version
    if destination.exists() and not args.check_only:
        raise FileExistsError(f"Version already exists: {destination}")
    capabilities(source, args.sdk, model, plugin, version, operations)
    if not cloud:
        generated = source / "vendor-sdk/sdk/rust/src/generated.rs"
        shutil.copyfile(args.sdk / "sdk/rust/src/generated.rs", generated)
    else:
        info = load(source / "model-presentation.json")
        assert list(info) == [model]
        bundle, = load(source / "tts-bundle.json")["models"]
        check_extension_schemas(source, bundle, plugin)
        assert bundle["modelId"] == model
        assert bundle["voiceCatalog"]["voices"] == load(source / "src/voices.json")
        if not workspace:
            assert bundle["voiceCatalog"]["tags"] == load(source / "src/tags.json")
        generate_pricing(info[model])
        write(source / "model-presentation.json", info)
    with tempfile.TemporaryDirectory(prefix=f"seed-audio-{code}-") as staging:
        stage = Path(staging)
        project = stage / "project"
        project.mkdir()
        for name in ("Cargo.toml", "Cargo.lock"):
            shutil.copyfile(source / name, project / name)
        shutil.copytree(source / "src", project / "src")
        if cloud:
            manifest = project / "Cargo.toml"
            manifest.write_bytes(manifest.read_bytes().replace(
                b"../../../../bgxiong-adapter-sdk/templates/rust/vendor-sdk", b"vendor-sdk"))
            shutil.copytree(args.sdk / "templates/rust/vendor-sdk", project / "vendor-sdk")
            shutil.copytree(HERE / "cloud-tts-common", stage / "cloud-tts-common")
        else:
            shutil.copytree(source / "vendor-sdk", project / "vendor-sdk")
            shutil.copytree(HERE / "seed-audio-common", stage / "seed-audio-common")
        envelope = install_envelope(source, code)
        origins = envelope["hostConfig"]["network"]["origins"]
        write(project / "manifest.json", {
            "schemaVersion": 2, "pluginId": plugin, "version": version,
            "displayName": info[model]["displayName"] if cloud else f"豆包 Seed Audio {code[0]}.{code[1]}",
            "protocolRange": {"min": 2, "max": 2}, "requiredFeatures": [],
            "optionalFeatures": [], "language": "rust", "entry": "adapter.wasm",
            "artifactSha256": "0" * 64, "publisherId": None, "publisherKeyId": None,
            "requestedCapabilities": {
                "endpointPolicy": ["userConfigurable"] if workspace else ["staticHosts"],
                "networkHosts": [item.removeprefix("https://") for item in origins],
                "allowPrivateNetwork": False, "auth": [auth],
                "mediaSlots": ["audio", "image", "file"] + (["video"] if code == "15" else []),
                "stateBytes": 0, "embeddedHeaders": [],
            },
            "limits": {"memoryBytes": 536870912, "fuel": 5000000000,
                       "wallMs": 900000, "outputBytes": 33554432},
        })
        try:
            run(args.cli, "build", "--sdk", args.sdk, "--project", project)
        except subprocess.CalledProcessError:
            log = project / ".bgx-sdk/logs/build.log"
            if log.is_file():
                print(log.read_text(encoding="utf-8", errors="replace")[-12000:])
            raise
        checked_sdk = args.worker.parent
        checked_worker = args.worker
        run(args.cli, "check", "--sdk", checked_sdk, "--worker", checked_worker, "--project", project)
        install = stage / "install"
        install.mkdir()
        package = install / "package"
        run(args.cli, "pack", "--sdk", args.sdk, "--project", project, "--out", package)
        run(args.cli, "check", "--sdk", checked_sdk, "--worker", checked_worker, "--project", package)
        envelope["manifestSha256"] = hashlib.sha256((package / "manifest.json").read_bytes()).hexdigest()
        write(install / "adapter-install.json", envelope)
        for name in ("tts-bundle.json", "model-presentation.json"):
            shutil.copyfile(source / name, install / name)
        shutil.copyfile(source / "README.md", install / "README.txt")
        shutil.copyfile(ROOT / "LICENSE", install / "LICENSE")
        if cloud:
            check_caps(args, stage, envelope["hostConfig"], load(source / "src/capabilities.json"))
        if args.check_only:
            print(f"{plugin}@{version}: verified")
            return
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copytree(install, destination)
    print(f"{plugin}@{version}: {destination}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sdk", required=True, type=lambda value: Path(value).resolve(strict=True))
    parser.add_argument("--cli", required=True, type=lambda value: Path(value).resolve(strict=True))
    parser.add_argument("--worker", required=True, type=lambda value: Path(value).resolve(strict=True))
    parser.add_argument("--model", choices=PROFILES, action="append")
    parser.add_argument("--check-only", action="store_true")
    args = parser.parse_args()
    for code in args.model or ("10", "15"):
        build(args, code)


if __name__ == "__main__":
    main()
