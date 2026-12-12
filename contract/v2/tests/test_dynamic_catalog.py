import argparse
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import tempfile
import threading

from mock_service import Handler, ThreadingHTTPServer


def exercise(sdk, package, temp, origin):
    runtime = sdk / "runtime"
    suffix = ".exe" if (runtime / "bgx-adapter-v2.exe").exists() else ""
    cli = runtime / ("bgx-adapter-v2" + suffix)
    worker = runtime / "adapter-sdk-v2" / ("bgx-adapter-v2-worker" + suffix)
    runtime_package = temp / "package"
    runtime_package.mkdir()
    for name in ["manifest.json", "manifest.sha256", "adapter.wasm"]:
        (runtime_package / name).write_bytes((package / name).read_bytes())
    workspace = temp / "workspace"
    features = ["dynamic-model-catalog-v1"]
    cfg = dict(bindingId="example", bindingRevision=1, configurationRef="example",
               configuration=dict(endpointBaseUrl=origin),
               trust=dict(publishers=[], revokedPlugins=[], revokedVersions=[],
                          revokedKeys=[], denylistedHosts=[], isFresh=False,
                          supportedFeatures=features),
               network=dict(origins=[origin], allowPrivate=True, allowEmbeddedAuthorization=False,
                            deniedHosts=[], deniedNetworks=[]),
               credentials=[], media=[], mediaTtlMs=60000, probe=None,
               transport=dict(handshakeTimeoutMs=10000, writeTimeoutMs=10000,
                              shutdownTimeoutMs=10000, cancelGraceMs=100))

    def run(op, payload):
        invocation = dict(protocolVersion=2, operation="capabilities" if op == "caps" else op, profileId="example",
                          bindingId="example", capabilitySlot="text", requestId=op,
                          budgetMs=20000, negotiatedVersion=2, enabledFeatures=[],
                          payloadJson=json.dumps(payload))
        output = workspace / "receipts" / (sha256(op.encode()).hexdigest() + ".json")
        command = [cli, op, "--sdk", worker.parent, "--worker", worker, "--package", runtime_package,
                   "--workspace", workspace, "--config", temp / "config.json",
                   "--input", temp / "input.json", "--output", output]
        if not workspace.exists():
            command.append("--create-workspace")
        (temp / "config.json").write_text(json.dumps(cfg))
        (temp / "input.json").write_text(json.dumps(invocation))
        result = subprocess.run(command, check=False, capture_output=True)
        if result.returncode:
            raise RuntimeError(result.stderr or result.stdout)
        response = json.loads(output.read_bytes())
        if "error" in response:
            raise RuntimeError(response["error"])
        return json.loads(response["dataJson"])

    caps = run("caps", {})
    contract = caps["capabilityContracts"][0]
    operation = contract["operations"][0]
    identity = dict(schemaVersion=2, capabilityKey=contract["capabilityKey"],
                    operationId=operation["id"], operationVersion=operation["version"],
                    inputSchemaDigest=operation["inputSchema"]["digest"])
    catalog = run("probe", dict(identity, kind="model_catalog", configuration=cfg["configuration"]))
    print("catalog", catalog)
    snapshot = dict(identity, bindingId="example", bindingRevision=1, pluginId=caps["pluginId"],
                    pluginVersion=caps["pluginVersion"], sourceRevision=catalog["sourceRevision"],
                    expiresAt=catalog["sourceExpiresAt"], models=catalog["models"])
    snapshot["snapshotDigest"] = sha256(json.dumps(snapshot, sort_keys=True).encode()).hexdigest()
    cfg["modelCatalogSnapshot"] = snapshot
    result = run("submit", dict(identity, configuration=cfg["configuration"],
                                input=dict(messages=[dict(role="user", content="hello")]),
                                media=[], uploads=[], modelId=catalog["models"][0]["id"]))
    assert result["outputs"][0]["text"] == "[author-alpha] echo: hello"
    print("validated isolated catalog and submit")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("sdk", type=Path)
    parser.add_argument("package", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory, ThreadingHTTPServer(("localhost", 0), Handler) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            origin = "http://{}:{}".format(*server.server_address)
            exercise(args.sdk.resolve(), args.package.resolve(), Path(directory), origin)
        finally:
            server.shutdown()
            thread.join()
