"""Offline installation and compatibility checks for the two speech profiles."""
from pathlib import Path
import runpy
import copy
import hashlib
import json
import tomllib

import jsonschema
from referencing import Registry, Resource
import tempfile
import unittest


SCRIPT = runpy.run_path(str(Path(__file__).with_name("build-seed-audio.py")))
HERE = SCRIPT["HERE"]


class SpeechPackages(unittest.TestCase):
    def test_only_cloud_hosts_require_the_new_installation_profile(self):
        for code in SCRIPT["PROFILES"]:
            cloud = code in SCRIPT["CLOUD"]
            source = HERE / (code if cloud else f"seed-audio-{code}")
            envelope = SCRIPT["install_envelope"](source, code)
            if cloud:
                self.assertEqual(envelope["requiredSpeechProfile"], "cloud-tts-v1")
                self.assertTrue(envelope["managedMediaProbe"])
                self.assertEqual(envelope["hostConfig"]["credentials"], [])
            else:
                self.assertNotIn("requiredSpeechProfile", envelope)

    def test_missing_or_unknown_profile_stops_packaging(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp)
            (source / "installation").mkdir()
            for code in SCRIPT["CLOUD"]:
                for fields in ({}, {"requiredSpeechProfile": "future"}):
                    SCRIPT["write"](source / "installation/adapter-install.template.json", fields)
                    with self.assertRaises(ValueError):
                        SCRIPT["install_envelope"](source, code)

    def test_qwen_beijing_only(self):
        code = "qwen-audio-4-tts"
        source = HERE / code
        envelope = SCRIPT["install_envelope"](source, code)
        field, = envelope["authentication"]["fields"]
        self.assertEqual(field["accountOriginHostSuffix"], "cn-beijing.maas.aliyuncs.com")
        info = SCRIPT["load"](source / "model-presentation.json")[code]
        price, = info["pricingDetails"]["entries"]
        self.assertEqual(price["region"], "cn-beijing")
        price["region"] = "ap-southeast-1"
        with self.assertRaises(ValueError):
            SCRIPT["generate_pricing"](info)

    def test_all_synthesis_profiles_match_the_sdk_and_guest_version(self):
        sdk = HERE.parents[2] / "bgxiong-adapter-sdk"
        profiles = sdk / "profiles/speech-v1"
        schemas = [SCRIPT["load"](path) for path in profiles.glob("*.schema.json")]
        registry = Registry().with_resources((s["$id"], Resource.from_contents(s)) for s in schemas)
        descriptor = jsonschema.Draft202012Validator(SCRIPT["load"](profiles / "descriptor.schema.json"), registry=registry)
        for code, (model, _, _, operations) in SCRIPT["PROFILES"].items():
            source = HERE / (code if code in SCRIPT["CLOUD"] else f"seed-audio-{code}")
            manifest = tomllib.loads((source / "Cargo.toml").read_text(encoding="utf-8"))["package"]
            catalog = SCRIPT["load"](source / "src/capabilities.json")
            self.assertEqual(catalog["pluginId"], "local.bgx." + source.name)
            self.assertEqual(catalog["pluginVersion"], manifest["version"])
            contract, = catalog["capabilityContracts"]
            self.assertEqual(contract["modelIds"], [model])
            self.assertEqual({op["id"]: op["version"] for op in contract["operations"]}, operations)
            self.assertEqual(operations["std/speech.synthesize"], 3)
            bundle, = SCRIPT["load"](source / "tts-bundle.json")["models"]
            descriptor.validate(bundle["speech"])
            self.assertEqual(bundle["modelId"], model)
            self.assertEqual(len(contract["schemas"]), len({s["id"] for s in contract["schemas"]}))
            for schema in contract["schemas"]:
                self.assertEqual(hashlib.sha256(schema["schemaJson"].encode()).hexdigest(), schema["digest"])

    def test_extensions_are_embedded_bound_and_tamper_evident(self):
        for code in SCRIPT["CLOUD"]:
            source = HERE / code
            model, = SCRIPT["load"](source / "tts-bundle.json")["models"]
            catalog = SCRIPT["load"](source / "src/capabilities.json")
            contract, = catalog["capabilityContracts"]
            records = SCRIPT["check_extension_schemas"](source, model, catalog["pluginId"])
            for record in records:
                self.assertIn(record, contract["schemas"])
                schema = json.loads(record["schemaJson"])
                jsonschema.Draft202012Validator.check_schema(schema)
            bad = copy.deepcopy(model)
            bad["speech"]["extensions"][0]["schema"]["digest"] = "0" * 64
            with self.assertRaises(ValueError):
                SCRIPT["check_extension_schemas"](source, bad, catalog["pluginId"])
            policy = model["voiceCatalog"]["policy"]
            for key in ("idSchema", "originSchema", "enrollSchema", "designSchema"):
                if key in policy:
                    jsonschema.Draft202012Validator.check_schema(policy[key])
            origin = jsonschema.Draft202012Validator(policy["originSchema"])
            self.assertFalse(origin.is_valid("https://example.invalid"))
            self.assertFalse(origin.is_valid("https://token-plan.cn-beijing.maas.aliyuncs.com"))
            self.assertTrue(origin.is_valid("https://workspace.cn-beijing.maas.aliyuncs.com"
                if code == "qwen-audio-4-tts" else "https://voice.cn-beijing.volces.com"))

    def test_generated_price_and_catalog(self):
        for code, (model, *_) in SCRIPT["CLOUD"].items():
            source = HERE / code
            item = SCRIPT["load"](source / "model-presentation.json")[model]
            original = item["pricing"]
            item.pop("pricing")
            SCRIPT["generate_pricing"](item)
            self.assertEqual(original, item["pricing"])
            first = item["pricingDetails"]["entries"][0]
            first["inputPrice"] = "2.123"
            SCRIPT["generate_pricing"](item)
            self.assertIn("2.123 元/万字符", item["pricing"])
            bundle, = SCRIPT["load"](source / "tts-bundle.json")["models"]
            self.assertEqual(bundle["modelId"], model)
            self.assertEqual(bundle["voiceCatalog"]["voices"], SCRIPT["load"](source / "src/voices.json"))


if __name__ == "__main__":
    unittest.main()
