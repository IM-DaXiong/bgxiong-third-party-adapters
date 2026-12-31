"""Offline installation and compatibility checks for the two speech profiles."""
from pathlib import Path
import runpy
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
