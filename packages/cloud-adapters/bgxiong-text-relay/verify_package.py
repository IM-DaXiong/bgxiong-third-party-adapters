"""Read a local install envelope and exercise its actual guest, without credentials or HTTP."""
import argparse
import hashlib
import json
import subprocess
import tempfile
from pathlib import Path

from jsonschema import Draft202012Validator

from build_package import PLUGIN, REPO, ROOT, digest


def verify_input(schema):
    Draft202012Validator.check_schema(schema)
    validator = Draft202012Validator(schema)
    image = {"type": "image", "assetId": "example_asset-1"}
    text = {"type": "text", "text": "original\n"}
    params = {"maxTokens": 256, "temperature": 0.5, "thinking": True, "effort": "low"}

    def chat(content, role="user"):
        return {"messages": [{"role": role, "content": content}], "parameters": params}

    turn = {"profile": "text-tools-v1", "action": "invoke", "turnJson": json.dumps({
        "system": "", "tools": [], "messages": chat([image])["messages"]})}
    valid = [chat("original"), chat([image]), chat([text, image, image, text]),
             {"agentTurn": turn, "parameters": params}]
    invalid = [chat([]), chat([image], "assistant"), chat([image], "system"),
               chat([dict(image, assetId="file:///x")]), chat([dict(image, assetId="https://host")]),
               chat([dict(image, data="YQ==")]), chat([{"type": "image", "source": {}}]),
               dict(chat("original"), agentTurn=turn),
               dict(chat("original"), parameters={"visionInputCaps": {"supportsVision": True}}),
               dict(chat("original"), parameters=dict(params, thinking=False))]
    for value in valid:
        validator.validate(value)
    for value in invalid:
        if validator.is_valid(value):
            raise ValueError(f"unexpected valid input: {value}")
    return {"accepted": len(valid), "rejected": len(invalid)}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--runtime", required=True, type=Path, help="SDK runtime with CLI and adapter-sdk-v2")
    args = parser.parse_args()
    runtime = args.runtime.resolve(strict=True)
    cli = runtime / "bgx-adapter-v2.exe"
    sdk = runtime / "adapter-sdk-v2"
    worker = sdk / "bgx-adapter-v2-worker.exe"
    manifest = json.loads((ROOT / "manifest.json").read_bytes())
    archive = REPO / "artifacts/current" / PLUGIN / manifest["version"]
    envelope = archive / "adapter-install.json"
    install = json.loads(envelope.read_bytes())
    if install["packageDirectory"] != "package" or install["authentication"] != {"source": "none"}:
        raise ValueError("Unexpected installation binding")
    package = archive / install["packageDirectory"]
    if (install["manifestSha256"] != digest(package / "manifest.json")
            or manifest != json.loads((package / "manifest.json").read_bytes())
            or manifest["artifactSha256"] != digest(package / "adapter.wasm")):
        raise ValueError("Installation identity mismatch")
    config = install["hostConfig"]
    if config["credentials"] or config["network"]["allowPrivate"]:
        raise ValueError("Expected an offline binding")
    config["media"] = []
    budget = config.pop("budgetMs")["capabilities"]
    binding = config["bindingId"]
    request = {"protocolVersion": 2, "operation": "capabilities", "profileId": binding,
               "capabilitySlot": "generic", "requestId": "offline-capabilities",
               "budgetMs": budget, "payloadJson": "{}", "bindingId": binding,
               "negotiatedVersion": 2, "enabledFeatures": []}
    with tempfile.TemporaryDirectory(dir=ROOT / ".bgx-sdk") as temp:
        staging = Path(temp)
        packed = staging / "pack"
        subprocess.run([cli, "pack", "--sdk", REPO.parent / "bgxiong-adapter-sdk",
                        "--project", ROOT, "--out", packed], check=True, timeout=90)
        if ({p.name: digest(p) for p in packed.iterdir()}
                != {p.name: digest(p) for p in package.iterdir()}):
            raise ValueError("SDK pack differs from the install archive")
        source = staging / "input.json"
        source.write_bytes(json.dumps(request).encode())
        host = staging / "host.json"
        host.write_bytes(json.dumps(config).encode())
        workspace = staging / "workspace"
        output = workspace / "receipts/capabilities.json"
        subprocess.run([cli, "capabilities", "--sdk", sdk, "--worker", worker,
                        "--package", package, "--workspace", workspace, "--create-workspace",
                        "--config", host, "--input", source, "--output", output],
                       stdout=subprocess.DEVNULL, check=True, timeout=90)
        caps = json.loads(json.loads(output.read_bytes())["dataJson"])
    if (caps != json.loads((ROOT / "src/capabilities.json").read_bytes())
            or caps["pluginId"] != PLUGIN or caps["pluginVersion"] != manifest["version"]):
        raise ValueError("Unexpected WASM capabilities")
    contract, = caps["capabilityContracts"]
    op, = contract["operations"]
    resource, = (s for s in contract["schemas"] if s["id"] == op["inputSchema"]["id"])
    sha = hashlib.sha256(resource["schemaJson"].encode()).hexdigest()
    if sha != op["inputSchema"]["digest"] or sha != resource["digest"]:
        raise ValueError("Unexpected input digest")
    print(json.dumps({"pluginId": caps["pluginId"], "version": caps["pluginVersion"],
                      "operation": op["id"], "operationVersion": op["version"],
                      "manifestSha256": install["manifestSha256"], "installSha256": digest(envelope),
                      "wasmSha256": manifest["artifactSha256"], "wasmBytes": (package / "adapter.wasm").stat().st_size,
                      "inputSha256": sha, "inputChecks": verify_input(json.loads(resource["schemaJson"]))}))


if __name__ == "__main__":
    main()
