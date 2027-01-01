"""The preflight must reject source-only fixes, even with matching old ZIP digests."""
import json
from pathlib import Path
import shutil
import tempfile
import unittest

import asr_release

ROOT = Path(__file__).resolve().parents[1]


class AsrReleaseTests(unittest.TestCase):
    def test_shared_source_drift_and_stale_artifact(self):
        rows = json.loads((ROOT / "release/current.json").read_bytes())["packages"]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            shutil.copytree(ROOT / asr_release.GROUP, root / asr_release.GROUP,
                            ignore=shutil.ignore_patterns("target", "__pycache__"))
            (root / "release").mkdir()
            shutil.copyfile(ROOT / asr_release.LOCK, root / asr_release.LOCK)
            asr_release.verify(root, rows)
            source = root / asr_release.GROUP / "bailian-asr-client/src/lib.rs"
            original = source.read_bytes()
            source.write_bytes(original + b"\n// unshipped shared change")
            with self.assertRaises(ValueError) as error:
                asr_release.verify(root, rows)
            for plugin in json.loads((root / asr_release.LOCK).read_bytes()):
                self.assertIn(plugin, str(error.exception))
            source.write_bytes(original)
            row = next(r for r in rows if "bailian-paraformer-v2" in r["pluginId"])
            next(f for f in row["files"] if f["path"] == "package/adapter.wasm")["sha256"] = "0"*64
            with self.assertRaisesRegex(ValueError, "Wasm digest"):
                asr_release.verify(root, rows)


if __name__ == "__main__":
    unittest.main()
