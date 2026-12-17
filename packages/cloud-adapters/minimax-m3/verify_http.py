"""Real local HTTP through the fixed public CLI/worker; never calls the vendor."""
import argparse
import copy
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import subprocess
import threading
import uuid


import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from text_http_fixture import stream_response


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for field in ("cli", "sdk", "worker", "package", "output"):
        parser.add_argument("--" + field, required=True, type=Path)
    parser.add_argument("--recorded-response", type=Path)
    args = parser.parse_args()
    for value in vars(args).values():
        if value is not None and not value.is_absolute():
            parser.error("All paths must be absolute")
    args.output.mkdir(exist_ok=False, parents=True)
    scenario = {"name": "normal"}
    calls = []
    original = "中文原文\n\n保留空行与 emoji 🐻"
    long_answer = "片段正文与 emoji 🐻。\n" * 49_152
    success = {
        "id": "fixture-response",
        "model": "MiniMax-M4",
        "role": "assistant",
        "stop_reason": "end_turn",
        "content": [
            {"type": "thinking", "thinking": "保留思考"},
            {"type": "text", "text": "本地HTTP验证"},
        ],
        "usage": {"input_tokens": 0, "output_tokens": 5, "cache_read_input_tokens": 0},
    }
    if args.recorded_response:
        success = json.loads(args.recorded_response.read_text(encoding="utf-8"))["response"]

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_POST(self):
            body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            calls.append({
                "scenario": scenario["name"],
                "path": self.path,
                "body": body,
                "credentialMatched": self.headers.get("Authorization") == "Bearer nonsecret-fixture-credential",
            })
            name = scenario["name"]
            status = 401 if name == "unauthorized" else 429 if name == "rate-limit" else 200
            value = copy.deepcopy(success)
            value["model"] = body.get("model", success["model"])
            if name == "m3-thinking-off":
                value["content"] = [block for block in value["content"] if block["type"] != "thinking"]
            if name == "no-usage":
                value.pop("usage")
            if name == "wrong-model":
                value["model"] = "unselected-model"
            if name == "rate-limit":
                value = {"error": {"type": "rate_limit_error"}}
            wire = b"not-json" if name in {"unauthorized", "malformed"} else json.dumps(value, ensure_ascii=False).encode()
            if status == 200 and name != "malformed":
                assert body["stream"] is True
                if name == "agent-long":
                    value["content"] = [{"type": "text", "text": long_answer[i:i+8192]}
                                        for i in range(0, len(long_answer), 8192)]
                wire = stream_response(value)
            self.send_response(status)
            self.send_header("Content-Type", "text/event-stream" if status == 200 else "application/json")
            self.send_header("Content-Length", str(len(wire)))
            self.end_headers()
            self.wfile.write(wire)

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    origin = "http://127.0.0.1:" + str(server.server_port)
    secret = args.output / "fixture-credential.txt"
    secret.write_text("nonsecret-fixture-credential", encoding="utf-8")
    config = {
        "bindingId": "minimax-family-http-fixture",
        "bindingRevision": 1,
        "configurationRef": "minimax-family-http-fixture-v1",
        "configuration": {"endpointBaseUrl": origin + "/anthropic", "credentialRef": "fixture-credential"},
        "trust": {"publishers": [], "revokedPlugins": [], "revokedVersions": [], "revokedKeys": [], "denylistedHosts": [], "isFresh": False, "supportedFeatures": ["stream-events-v1"]},
        "network": {"origins": [origin], "allowPrivate": True, "allowEmbeddedAuthorization": False, "deniedHosts": [], "deniedNetworks": []},
        "credentials": [{"reference": "fixture-credential", "secretFile": str(secret), "publicId": None, "customHeader": None, "modes": ["bearer"], "origins": [origin], "ttlMs": 60000}],
        "media": [],
        "mediaTtlMs": 60000,
        "transport": {"handshakeTimeoutMs": 10000, "writeTimeoutMs": 60000, "shutdownTimeoutMs": 10000, "cancelGraceMs": 100},
        "probe": None,
    }
    config_file = args.output / "host-config.json"
    config_file.write_text(json.dumps(config), encoding="utf-8")
    workspace = args.output / "workspace"
    records = []

    def invoke(operation, payload, label):
        request = {"protocolVersion": 2, "operation": operation, "profileId": "minimax-family-http-fixture", "capabilitySlot": "generic" if operation == "capabilities" else "text", "requestId": str(uuid.uuid4()), "budgetMs": 60000, "payloadJson": json.dumps(payload, ensure_ascii=False), "bindingId": "minimax-family-http-fixture", "negotiatedVersion": 2, "enabledFeatures": ["stream-events-v1"]}
        source = args.output / (label + ".input.json")
        target = workspace / "receipts" / (label + ".output.json")
        source.write_text(json.dumps(request, ensure_ascii=False), encoding="utf-8")
        command = [str(args.cli), operation, "--sdk", str(args.sdk), "--worker", str(args.worker), "--package", str(args.package), "--workspace", str(workspace), "--config", str(config_file), "--input", str(source), "--output", str(target)]
        if not workspace.exists():
            command.append("--create-workspace")
        run = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", timeout=90)
        (args.output / (label + ".stdout.log")).write_text(run.stdout, encoding="utf-8")
        (args.output / (label + ".stderr.log")).write_text(run.stderr, encoding="utf-8")
        response = json.loads(target.read_text(encoding="utf-8")) if target.exists() else None
        return run, response, command

    try:
        run, response, _command = invoke("capabilities", {}, "capabilities")
        assert run.returncode == 0 and response and "dataJson" in response, (run.returncode, run.stderr)
        catalog = json.loads(response["dataJson"])
        contracts = catalog["capabilityContracts"]
        assert len(contracts) == 3, contracts
        expected = {
            "local.bgx.minimax-m3/complete": ("chat", "MiniMax-M3"),
            "local.bgx.minimax-m3/m4": ("m4", "MiniMax-M4"),
            "local.bgx.minimax-m3/m31-flash": ("m31-flash", "MiniMax-M3.1-Flash"),
        }
        operations = {}
        for contract in contracts:
            assert contract["capabilityKey"] == "text.generate"
            assert len(contract["modelIds"]) == 1
            assert len(contract["operations"]) == 1
            item = contract["operations"][0]
            local_id, model_id = expected[item["id"]]
            assert contract["localId"] == local_id
            assert contract["modelIds"] == [model_id]
            operations[item["id"]] = item
        assert set(operations) == set(expected)
        operation = operations["local.bgx.minimax-m3/m4"]
        payload = {"schemaVersion": 2, "modelId": "MiniMax-M4", "capabilityKey": "text.generate", "operationId": operation["id"], "operationVersion": operation["version"], "inputSchemaDigest": operation["inputSchema"]["digest"], "input": {"messages": [{"role": "system", "content": "保持原文"}, {"role": "user", "content": original}], "parameters": {"effort": "low", "maxTokens": 32}}, "media": [], "configuration": config["configuration"], "uploads": []}
        cases = [("normal", None), ("no-usage", None), ("unauthorized", "UNAUTHORIZED"), ("rate-limit", "RATE_LIMITED"), ("wrong-model", "UPSTREAM_ERROR"), ("malformed", "UPSTREAM_ERROR"), ("unsupported-temperature", "INVALID_INPUT"), ("disabled-thinking", "INVALID_INPUT"), ("m3-effort", "INVALID_INPUT"), ("m3-default", None), ("m3-thinking-on", None), ("m3-thinking-off", None)]
        cases.append(("agent-long", None))
        if args.recorded_response:
            cases = [("recorded-vendor-response", None)]
        for name, expected_error in cases:
            scenario["name"] = name
            p = copy.deepcopy(payload)
            if name == "unsupported-temperature":
                p["input"]["parameters"]["temperature"] = 0.7
            if name == "disabled-thinking":
                p["input"]["parameters"]["thinking"] = False
            if name.startswith("m3-"):
                m3 = operations["local.bgx.minimax-m3/complete"]
                p["modelId"] = "MiniMax-M3"
                p["operationId"] = m3["id"]
                p["operationVersion"] = m3["version"]
                p["inputSchemaDigest"] = m3["inputSchema"]["digest"]
                parameters = {"maxTokens": 32}
                if name == "m3-effort":
                    parameters["effort"] = "low"
                if name in {"m3-thinking-on", "m3-thinking-off"}:
                    parameters["thinking"] = name == "m3-thinking-on"
                p["input"]["parameters"] = parameters
            if name == "agent-long":
                p["input"] = {"agentTurn": {"profile": "text-tools-v1", "action": "invoke", "effort": "low",
                    "turnJson": json.dumps({"system": "保持原文", "tools": [{"name":"submit_result","description":"JSON result","input_schema":{"type":"object"}}],
                        "messages": [{"role": "user", "content": [{"type": "text", "text": original}]}]})}}
            before = len(calls)
            run, response, command = invoke("submit", p, name)
            delta = len(calls) - before
            local_only = name in {"unsupported-temperature", "disabled-thinking", "m3-effort"}
            if expected_error:
                error = (response or {}).get("error")
                if error is None:
                    error = json.loads(run.stderr.strip())
                assert error["code"] == expected_error, (name, run.returncode, error)
                assert delta == (0 if local_only else 1), (name, delta)
            else:
                assert run.returncode == 0 and response and "dataJson" in response, (name, run.returncode, run.stderr)
                result = json.loads(response["dataJson"])
                if name == "agent-long":
                    vendor = json.loads(result["data"]["agentTurnJson"])
                    assert "".join(block["text"] for block in vendor["content"]) == long_answer
                else:
                    assert result["outputs"][0]["text"] == success["content"][1]["text"]
                    reasoning = None if name == "m3-thinking-off" else success["content"][0]["thinking"]
                    assert result["data"]["reasoningContent"] == reasoning
                    if name == "no-usage":
                        assert result["usage"] is None
                    else:
                        assert result["usage"]["measurements"][0]["amount"] == str(success["usage"]["input_tokens"])
                assert delta == 1
            records.append({"case": name, "exitCode": run.returncode, "expectedError": expected_error, "httpCalls": delta, "command": command})
            (args.output / "cases.json").write_text(json.dumps(records, indent=2), encoding="utf-8")
        for call in calls:
            assert call["path"] == "/anthropic/v1/messages" and call["credentialMatched"]
            if call["scenario"] != "agent-long":
                assert call["body"]["thinking"]["type"] == ("disabled" if call["scenario"] == "m3-thinking-off" else "adaptive")
            if call["scenario"].startswith("m3-"):
                assert call["body"]["model"] == "MiniMax-M3"
                assert "output_config" not in call["body"]
            else:
                assert call["body"]["model"] == "MiniMax-M4"
                assert call["body"]["output_config"]["effort"] == "low"
                if call["scenario"] == "agent-long":
                    assert call["body"]["tools"][0]["name"] == "submit_result"
            assert call["body"]["max_tokens"] == (262144 if call["scenario"] == "agent-long" else 32)
            assert call["body"]["system"] == "保持原文"
            assert call["body"]["messages"][0]["content"][0]["text"] == original
        (args.output / "http-calls.json").write_text(json.dumps(calls, ensure_ascii=False, indent=2), encoding="utf-8")
        print(json.dumps({"status": "PASS", "cases": len(records), "httpCalls": len(calls), "scope": "local real HTTP through fixed SDK CLI/worker; no vendor request"}))
    finally:
        server.shutdown()
        server.server_close()


if __name__ == "__main__":
    main()
