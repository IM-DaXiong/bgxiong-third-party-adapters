"""Check checkpoint closure and safe reuse of locked weights."""

import hashlib
import json
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from companion.model_resources import load_components, stage_checkpoint, unique_blobs, verify_checkpoint
from prepare_models import prepare, transfer
sys.path.insert(0, str(ROOT / "companion"))
from runtime_models import RuntimeModels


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
                (source / "config.json").write_bytes(b"{}")
                model = {"id": identity, "files": [resource(identity, name, weight),
                                                    resource(identity, "config.json", b"{}")]}
                stage_checkpoint(source, model_root, model, blobs)
                verify_checkpoint(model_root / identity, model)
            first, second = (model_root / identity / name for identity in ("first", "second"))
            self.assertTrue(first.samefile(second))
            self.assertFalse(first.samefile(offline_root / "first" / name))
            self.assertEqual(len(blobs), 1)
            (model_root / "first/config.json").write_bytes(b"upstream rewrite")
            self.assertEqual((model_root / "second/config.json").read_bytes(), b"{}")
            self.assertEqual((offline_root / "first/config.json").read_bytes(), b"{}")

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
                    self.assertEqual(get.call_args.kwargs["headers"]["Range"], "bytes=2-3")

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
                with patch("prepare_models.os.link", side_effect=AssertionError("Verified snapshot was restaged")):
                    prepare(root, collections, plan=False, workers=1)
                recovered.unlink()
                prepare(root, collections, plan=False, workers=1)
                self.assertTrue(known.samefile(recovered))
                download.assert_not_called()

    def test_insufficient_space_preserves_ready_models_and_partial_bytes(self):
        weight = b"locked-weights"
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            ready = root / "first/revision/model.safetensors"
            ready.parent.mkdir(parents=True)
            ready.write_bytes(weight)
            pending = resource("second", "model.safetensors", b"unavailable")
            partial = root / ".blobs" / f'{pending["sha256"]}.part'
            partial.parent.mkdir()
            partial.write_bytes(b"una")
            components = [
                {"id": "first", "revision": "revision", "files": [resource("first", ready.name, weight)]},
                {"id": "second", "revision": "revision", "files": [pending]},
            ]
            with patch("prepare_models.shutil.disk_usage", return_value=SimpleNamespace(free=0)), \
                 patch("prepare_models.download_blob") as download:
                with self.assertRaisesRegex(ValueError, "Insufficient space"):
                    prepare(root, components, plan=False, workers=1)
                download.assert_not_called()
            self.assertEqual(ready.read_bytes(), weight)
            self.assertEqual(partial.read_bytes(), b"una")

    def test_managed_switch_preserves_the_last_usable_handler_after_failure(self):
        class Handler:
            def __init__(self):
                self.model = None

            def initialize_service(self, *, config_path):
                if config_path == "bad":
                    return "failed initialization", False
                self.model = config_path
                return "ready", True

            def _release_system_memory(self):
                return None

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "companion").mkdir()
            components = []
            for identity in ("first", "second", "bad", "vae", "Qwen3-Embedding-0.6B"):
                model = root / "resources/checkpoints" / identity
                model.mkdir(parents=True)
                (model / "config.json").write_bytes(b"{}")
                components.append({"id": identity, "revision": "revision",
                                   "files": [resource(identity, "config.json", b"{}")]})
            engine = {"sourceCommit": "pinned"}
            (root / "companion/model-catalog.json").write_text(json.dumps({
                "engine": engine, "modelCatalog": {"components": components},
            }), encoding="utf8")
            (root / "resources.json").write_text(json.dumps({
                "engine": engine, "checkpointRevisions": {item["id"]: "revision" for item in components},
            }), encoding="utf8")
            app = SimpleNamespace(AceStepHandler=Handler)
            RuntimeModels(root).install(app)
            initial = Handler()
            weights = root / "resources/checkpoints"
            self.assertIsNone(initial._ensure_models_present(checkpoint_path=weights, config_path="first",
                prefer_source=None, vae_variant="official"))
            with self.assertRaisesRegex(ValueError, "Unregistered ACE-Step VAE"):
                initial._ensure_models_present(checkpoint_path=weights, config_path="first",
                    prefer_source=None, vae_variant="unregistered")
            initial.initialize_service(config_path="first")
            state = SimpleNamespace(_config_path="first", handler=initial, _service_init_kwargs={})
            def select(name):
                return app.select_generation_handler(app_state=state, requested_model=name,
                    get_model_name=str, job_id="fixture", log_fn=lambda _: None)
            self.assertIs(select("first")[0], initial)
            with self.assertRaisesRegex(ValueError, "not prepared"):
                select("unknown")
            self.assertIs(state.handler, initial)
            next_handler, name = select("second")
            self.assertEqual((next_handler.model, name), ("second", "second"))
            self.assertIsNone(initial.model)
            with self.assertRaisesRegex(RuntimeError, "failed initialization"):
                select("bad")
            self.assertIs(state.handler, next_handler)
            self.assertEqual(select("first")[0].model, "first")


if __name__ == "__main__":
    unittest.main()
