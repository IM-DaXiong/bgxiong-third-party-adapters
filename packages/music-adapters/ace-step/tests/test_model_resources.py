"""Check checkpoint closure and safe reuse of locked weights."""

import hashlib
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from companion.model_resources import load_components, stage_checkpoint, unique_blobs, verify_checkpoint
from prepare_models import prepare, transfer


def resource(component: str, name: str, data: bytes) -> dict:
    return {
        "path": f"{component}/{name}",
        "byteLength": len(data),
        "sha256": hashlib.sha256(data).hexdigest(),
    }


class ModelResources(unittest.TestCase):
    def test_catalog_covers_registry_and_has_reusable_blobs(self):
        components = load_components(ROOT / "resources.json")
        upstream = json.loads((ROOT / "tests/upstream-coverage.json").read_bytes())["downloader"]
        self.assertEqual(set(components), set(upstream["mainComponents"]) | set(upstream["registry"]))
        self.assertEqual(sum(item["kind"] == "dit" for item in components.values()), 9)
        self.assertEqual(sum(item["kind"] == "planner" for item in components.values()), 3)
        self.assertLess(len(unique_blobs(components.values())), sum(len(m["files"]) for m in components.values()))

    def test_checkpoint_reports_missing_unlisted_and_changed_shard(self):
        index_name = "model.safetensors.index.json"
        shard_name = "model-00001-of-00001.safetensors"
        index = json.dumps({"weight_map": {"weight": shard_name}}).encode()
        shard = b"locked-weights"
        model = {"id": "model", "files": [resource("model", index_name, index)]}
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / index_name).write_bytes(index)
            with self.assertRaisesRegex(ValueError, "Unlisted checkpoint shard"):
                verify_checkpoint(root, model)
            model["files"].append(resource("model", shard_name, shard))
            with self.assertRaisesRegex(FileNotFoundError, shard_name):
                verify_checkpoint(root, model)
            (root / shard_name).write_bytes(b"x" * len(shard))
            with self.assertRaisesRegex(ValueError, "Unexpected resource digest"):
                verify_checkpoint(root, model)
            (root / shard_name).write_bytes(shard)
            verify_checkpoint(root, model)

    def test_staging_reuses_verified_bytes_without_linking_to_input(self):
        weight = b"locked-weights"
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            model_root = root / "checkpoints"
            offline_root = root / "snapshots"
            name = "model.safetensors"
            blobs = {}
            for identity in ("first", "second"):
                source = offline_root / identity
                source.mkdir(parents=True)
                (source / name).write_bytes(weight)
                model = {"id": identity, "files": [resource(identity, name, weight)]}
                stage_checkpoint(source, model_root, model, blobs)
                verify_checkpoint(model_root / identity, model)
            first, second = (model_root / identity / name for identity in ("first", "second"))
            self.assertTrue(first.samefile(second))
            self.assertFalse(first.samefile(offline_root / "first" / name))
            self.assertEqual(len(blobs), 1)

    def test_resume_requires_matching_range_and_restarts_for_full_response(self):
        cases = [(206, "bytes 2-3/4", b"cd", b"abcd"),
                 (200, None, b"abcd", b"abcd"),
                 (206, "bytes 1-3/4", b"bcd", None)]
        for status, content_range, payload, expected in cases:
            with self.subTest(status=status, content_range=content_range), tempfile.TemporaryDirectory() as directory:
                part = Path(directory) / "download.part"
                part.write_bytes(b"ab")
                with patch("prepare_models.requests.get") as get:
                    response = get.return_value.__enter__.return_value
                    response.status_code = status
                    response.headers = {"Content-Range": content_range} if content_range else {}
                    response.iter_content.return_value = iter([payload])
                    if expected is None:
                        with self.assertRaisesRegex(ValueError, "unexpected byte range"):
                            transfer("https://example.invalid/model", part, 4)
                        self.assertEqual(part.read_bytes(), b"ab")
                    else:
                        transfer("https://example.invalid/model", part, 4)
                        self.assertEqual(part.read_bytes(), expected)
                    self.assertEqual(get.call_args.kwargs["headers"]["Range"], "bytes=2-")

    def test_repeat_install_reuses_content_and_repairs_missing_snapshot_file(self):
        weight = b"locked-weights"
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            collections = []
            for identity in ("first", "second"):
                record = resource(identity, "model.safetensors", weight)
                collections.append({"id": identity, "revision": "revision", "files": [record]})
            known = root / "first" / "revision" / "model.safetensors"
            known.parent.mkdir(parents=True)
            known.write_bytes(weight)
            recovered = root / "second" / "revision" / "model.safetensors"
            with patch("prepare_models.download_blob") as download:
                prepare(root, collections, plan=False, workers=1)
                self.assertTrue(known.samefile(recovered))
                recovered.unlink()
                prepare(root, collections, plan=False, workers=1)
                self.assertTrue(known.samefile(recovered))
                download.assert_not_called()


if __name__ == "__main__":
    unittest.main()
