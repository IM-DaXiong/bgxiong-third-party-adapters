"""Check the Breeze identities and the dependency hashes used before the overlay."""
import hashlib
import json
from pathlib import Path
import re
import unittest


ROOT = Path(__file__).resolve().parents[1]


class BreezeReleaseTests(unittest.TestCase):
    def test_adapter_identity(self):
        manifest = json.loads((ROOT / "adapter/manifest.json").read_bytes())
        caps = json.loads((ROOT / "adapter/src/capabilities.json").read_bytes())
        config = json.loads((ROOT / "provisioning.json").read_bytes())
        bundle = json.loads((ROOT / "tts-bundle.json").read_bytes())
        version = manifest["version"]
        self.assertEqual(caps["pluginId"], manifest["pluginId"])
        self.assertEqual(caps["pluginVersion"], version)
        self.assertEqual(config["pluginVersion"], version)
        self.assertEqual(bundle["version"], version)
        self.assertEqual(config["adapterSha256"], manifest["artifactSha256"])
        self.assertEqual(bundle["adapter"]["sha256"], manifest["artifactSha256"])
        cargo = (ROOT / "adapter/Cargo.toml").read_text(encoding="utf-8")
        self.assertIn(f'version = "{version}"', cargo.split("[lib]")[0])

    def test_preparer_and_overlay_agree(self):
        script = (ROOT / "installation/prepare-resources.ps1").read_text(encoding="utf-8")
        pins = dict(re.findall(r"'(requirements(?:\.lock)?\.txt)' = '([0-9a-f]{64})'", script))
        inventory = json.loads((ROOT / "companion/files.json").read_bytes())
        entries = {row["path"]: row["sha256"] for row in inventory["files"]}
        for name in ("requirements.txt", "requirements.lock.txt"):
            data = (ROOT / "companion" / name).read_bytes()
            self.assertNotIn(b"\r", data)
            self.assertEqual(pins[name], hashlib.sha256(data).hexdigest())
            self.assertEqual(entries[name], pins[name])


if __name__ == "__main__":
    unittest.main()
