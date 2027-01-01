"""Compare source evidence and run the packaged Wasm locally with no account or origins."""
import argparse
import ast
import hashlib
import importlib.util
import json
from pathlib import Path
import re
import subprocess
import tempfile
import unittest
from zipfile import ZipFile

from jsonschema import Draft202012Validator

spec = importlib.util.spec_from_file_location("dashscope_build", Path(__file__).resolve().with_name("build.py"))
build = importlib.util.module_from_spec(spec)
spec.loader.exec_module(build)
args = argparse.Namespace(batch=None, host_source=None)


def original_system_voices(host):
    source = host / "ui/src/domain/local-tts/dashscopeSystemVoices.catalog.ts"
    text = source.read_text(encoding="utf-8").split("Row[] = ", 1)[1]
    rows = ast.literal_eval(re.sub(r"(?m)^(\s+)(\w+):", r"\1'\2':", text.strip().removesuffix(";")))
    return rows


def run_list(batch, stage, model, cursor, request):
    # No credentials, user data, permissions or additional network destinations.
    contract, = build.load(build.HERE / "src/capabilities.json")["capabilityContracts"]
    op, = [v for v in contract["operations"] if v["id"] == "std/speech.voices.list"]
    config = build.load(stage / "adapter-install.json")["hostConfig"]
    assert not config["network"]["origins"] and not config["credentials"]
    binding = config["bindingId"]
    budget = config.pop("budgetMs")["submit"]
    config["media"] = []
    call = {"schemaVersion": 1, "limit": 100}
    if cursor is not None:
        call["cursor"] = cursor
    payload = {
        "schemaVersion": 2, "modelId": model, "capabilityKey": contract["capabilityKey"],
        "operationId": op["id"], "operationVersion": op["version"],
        "inputSchemaDigest": op["inputSchema"]["digest"], "configuration": config["configuration"],
        "input": call, "media": [], "uploads": [],
    }
    build.write(stage / "host.json", config)
    build.write(stage / "input.json", {
        "protocolVersion": 2, "operation": "submit", "profileId": binding, "bindingId": binding,
        "capabilitySlot": "speech", "requestId": request, "budgetMs": budget,
        "negotiatedVersion": 2, "enabledFeatures": [], "payloadJson": json.dumps(payload),
    })
    workspace = stage / request
    receipt = workspace / "receipts/voices.json"
    sdk = batch / "runtime/adapter-sdk-v2"
    result = subprocess.run([
        batch / "runtime/bgx-adapter-v2.exe", "submit", "--sdk", sdk,
        "--worker", sdk / "bgx-adapter-v2-worker.exe", "--package", stage / "package",
        "--workspace", workspace, "--config", stage / "host.json", "--input", stage / "input.json",
        "--output", receipt, "--create-workspace",
    ], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=150)
    if result.returncode:
        raise RuntimeError(result.stdout.decode("utf-8", "replace")[-1200:])
    return json.loads(build.load(receipt)["dataJson"])["data"]


class Contract(unittest.TestCase):
    def setUp(self):
        if args.batch is None:
            self.skipTest("provide --batch with a staged SDK source and runtime")

    def test_legacy_snapshot(self):
        if not args.host_source:
            self.skipTest("provide --host-source to compare the original implementation")
        host = args.host_source
        rows = original_system_voices(host)
        self.assertEqual(len(rows), 198)
        self.assertEqual(rows, build.load(build.HERE / "src/voices.json"))
        rust = host / "src-tauri/src"
        defaults = (rust / "db/migrations/app_user_settings/vendors/dashscope_speech_models.rs").read_text(
            encoding="utf-8").split("const OFFICIAL_MODELS:", 1)[1].split("];", 1)[0]
        models = list(build.load(build.HERE / "model-presentation.json"))
        self.assertEqual(re.findall(r'"([^"]+)"', defaults), models[:3])
        source = (rust / "speech/adapters/dashscope.rs").read_text(encoding="utf-8")
        for literal in ('"format": "mp3"', '"sample_rate": 24000', 'input["instruction"]',
                        'DOWNLOAD_MAX_ATTEMPTS: u32 = 3', '/api/v1/services/audio/tts/SpeechSynthesizer'):
            self.assertIn(literal, source)
        custom = (rust / "speech/dashscope_voice_design/client.rs").read_text(encoding="utf-8")
        for literal in ('"create_voice"', '"delete_voice"', '"query_voice"', '"prefix": input.prefix',
                        '"target_model": input.target_model', '"language_hints": language_hints',
                        '"response_format": "wav"', '"sample_rate": 24000', 'get("preview_audio")'):
            self.assertIn(literal, custom)
        service = (rust / "speech/dashscope_voice_design/service.rs").read_text(encoding="utf-8")
        for field, limit in [("voice_prompt", 500), ("preview_text", 200), ("prefix", 10)]:
            self.assertIn(f"{field}.chars().count() > {limit}", service)

    def test_contracts_and_design_gap(self):
        sdk = args.batch / "source"
        caps = build.check_sources(sdk)
        ops = caps["capabilityContracts"][0]["operations"]
        self.assertEqual({v["id"]: v["version"] for v in ops}, {
            "std/speech.synthesize": 3, "std/speech.voices.list": 2,
            "std/speech.voice.get": 1, "std/speech.voice.delete": 1,
        })
        profile = sdk / "profiles/speech-v1"
        desc = Draft202012Validator(build.load(profile / "descriptor.schema.json"))
        rows = build.load(build.HERE / "tts-bundle.json")["models"]
        self.assertEqual([len(v.get("voiceCatalog", {}).get("voices", [])) for v in rows],
                         [2, 0, 105, 4, 0, 87, 2])
        for row in rows:
            desc.validate(row["speech"])
        # Design returns an assigned ID. This request must stay unadvertised
        # while the standard enrollment schema requires a pre-reserved ID.
        design = {"schemaVersion": 1, "description": "自然沉稳", "language": "zh",
                  "design": {"previewText": "试听文本", "prefix": "v123"}}
        for version in (3, 4):
            schema = build.load(profile / f"voice-enroll-v{version}.input.schema.json")
            errors = list(Draft202012Validator(schema).iter_errors(design))
            self.assertTrue(any(e.validator == "required" and "voiceId" in e.message for e in errors))
            self.assertTrue(any(e.validator == "additionalProperties" and "prefix" in e.message for e in errors))

    def test_wasm_voice_pages(self):
        zip_path = build.HERE / "target" / f"{build.PLUGIN}-{build.VERSION}.zip"
        if not zip_path.is_file():
            # Local QA only. Use the same offline-only build as the explicit candidate command.
            build.build(argparse.Namespace(batch=args.batch, write_contracts=False, contracts_only=False, candidate=True))
        with tempfile.TemporaryDirectory(prefix="voice-list-") as tmp, ZipFile(zip_path) as archive:
            stage = Path(tmp)
            for entry in ["adapter-install.json", "package/manifest.json", "package/adapter.wasm",
                          "package/manifest.sha256", "tts-bundle.json", "model-presentation.json"]:
                archive.extract(entry, stage)
            for entry in ["tts-bundle.json", "model-presentation.json"]:
                self.assertEqual(build.load(build.HERE / entry), build.load(stage / entry))
            manifest = stage / "package/manifest.json"
            self.assertEqual(hashlib.sha256(manifest.read_bytes()).hexdigest(),
                             build.load(stage / "adapter-install.json")["manifestSha256"])
            package = build.load(manifest)
            self.assertEqual((package["pluginId"], package["version"]), (build.PLUGIN, build.VERSION))
            self.assertEqual(hashlib.sha256((stage / "package/adapter.wasm").read_bytes()).hexdigest(),
                             package["artifactSha256"])
            expected = [v["id"] for v in build.load(build.HERE / "src/voices.json") if "cosyvoice-v2" in v["models"]]
            page = run_list(args.batch, stage, "cosyvoice-v2", None, "first")
            self.assertEqual(page["nextCursor"], "100")
            last = run_list(args.batch, stage, "cosyvoice-v2", page["nextCursor"], "second")
            self.assertIsNone(last["nextCursor"])
            self.assertEqual([v["voiceId"] for v in page["items"] + last["items"]], expected)
            empty = run_list(args.batch, stage, "cosyvoice-v3.5-plus", None, "empty")
            self.assertEqual(empty, {"schemaVersion": 1, "items": [], "nextCursor": None})


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--batch", type=lambda p: Path(p).resolve(strict=True), required=True)
    parser.add_argument("--host-source", type=lambda p: Path(p).resolve(strict=True))
    args = parser.parse_args()
    unittest.main(argv=["test_contract"], verbosity=2)
