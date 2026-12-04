"""Opt-in live MiniMax vendor verification. This file is never auto-run.

Uses the Anthropic-compatible Messages path only. Always sends thinking.type=adaptive.
Refuses thinking disabled, thinking:false, or effort none before any network call.
Do not print or copy API keys. Default invocation without --live does nothing.
"""
import argparse
import json
import sys
import urllib.error
import urllib.request
from pathlib import Path


ALLOWED_EFFORT = ("low", "medium", "high", "xhigh", "max")
MODELS = {
    "MiniMax-M3": {"effort": False},
    "MiniMax-M4": {"effort": True},
    "MiniMax-M3.1-Flash": {"effort": True},
}


def fail(message: str, code: int = 2) -> int:
    print(message, file=sys.stderr)
    return code


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--live", action="store_true", help="required to send a vendor request")
    parser.add_argument("--origin", type=str, help="origin such as https://api.minimax.cn")
    parser.add_argument("--endpoint-base-url", type=str, help="Anthropic base including /anthropic")
    parser.add_argument("--key-file", type=Path, help="file containing the API key; never pass the key on the command line")
    parser.add_argument("--model", choices=sorted(MODELS), default="MiniMax-M4")
    parser.add_argument("--effort", choices=ALLOWED_EFFORT)
    parser.add_argument("--max-tokens", type=int, default=32)
    parser.add_argument("--prompt", default="请用一句中文说明你已收到文本接口测试请求，不要调用工具。")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if not args.live:
        return fail("Live vendor verification is opt-in. Pass --live, --key-file, --output, and an official endpoint. No request was sent.")
    if args.output is None or args.key_file is None:
        return fail("--live requires --key-file and --output. No request was sent.")
    if not args.key_file.is_file():
        return fail("API key file is missing. No request was sent.")
    if not args.output.is_absolute() or args.output.exists():
        return fail("--output must be a new absolute directory. No request was sent.")
    key = args.key_file.read_text(encoding="utf-8").strip()
    if not key:
        return fail("API key file is empty. No request was sent.")
    base = (args.endpoint_base_url or ((args.origin.rstrip("/") + "/anthropic") if args.origin else "")).rstrip("/")
    if not base.startswith("https://"):
        return fail("An official https Anthropic-compatible base URL is required. No request was sent.")
    if "/v1/messages" in base:
        return fail("endpoint-base-url must not include /v1/messages. No request was sent.")
    spec = MODELS[args.model]
    if args.effort is not None and not spec["effort"]:
        return fail(args.model + " does not support adjusting effort. No request was sent.")
    body = {
        "model": args.model,
        "max_tokens": args.max_tokens,
        "thinking": {"type": "adaptive"},
        "messages": [{"role": "user", "content": args.prompt}],
    }
    if body["thinking"]["type"] != "adaptive":
        return fail("Thinking must stay adaptive. No request was sent.")
    if spec["effort"]:
        effort = args.effort or "max"
        if effort not in ALLOWED_EFFORT:
            return fail("effort none/disabled is rejected. No request was sent.")
        body["output_config"] = {"effort": effort}
    args.output.mkdir(parents=True, exist_ok=False)
    url = base + "/v1/messages"
    request = urllib.request.Request(
        url,
        data=json.dumps(body, ensure_ascii=False).encode("utf-8"),
        headers={"Authorization": "Bearer " + key, "Content-Type": "application/json"},
        method="POST",
    )
    receipt = {"transport": "anthropic-messages-live", "url": url, "model": args.model, "thinking": body["thinking"]}
    if "output_config" in body:
        receipt["output_config"] = body["output_config"]
    (args.output / "request.json").write_text(json.dumps({"endpoint": url, "body": body}, ensure_ascii=False, indent=2), encoding="utf-8")
    try:
        with urllib.request.urlopen(request, timeout=180) as response:
            raw = response.read()
            status = response.status
    except urllib.error.HTTPError as error:
        raw = error.read()
        status = error.code
        receipt.update({"sdkPass": False, "httpStatus": status, "noRetry": True})
        try:
            receipt["response"] = json.loads(raw.decode("utf-8"))
        except Exception:
            receipt["responseText"] = raw.decode("utf-8", errors="replace")
        (args.output / "result.json").write_text(json.dumps(receipt, ensure_ascii=False, indent=2), encoding="utf-8")
        print(json.dumps({"status": "FAIL", "httpStatus": status, "receipt": str(args.output / "result.json")}, ensure_ascii=False))
        return 1
    value = json.loads(raw.decode("utf-8"))
    receipt.update({"sdkPass": False, "httpStatus": status, "noRetry": True, "response": value})
    (args.output / "result.json").write_text(json.dumps(receipt, ensure_ascii=False, indent=2), encoding="utf-8")
    texts = [block.get("text") for block in value.get("content", []) if isinstance(block, dict) and block.get("type") == "text"]
    print(json.dumps({"status": "PASS", "httpStatus": status, "text": texts[0] if texts else None, "usage": value.get("usage"), "receipt": str(args.output / "result.json")}, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())