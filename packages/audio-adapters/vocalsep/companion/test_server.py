import hashlib
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch
from types import SimpleNamespace
import wave

from fastapi.testclient import TestClient
from sidecar_server import MODELS, application, infer


def make_stems(folder):
    for name in ("vocals", "instrumental"):
        with wave.open(str(folder / (name + ".wav")), "wb") as stream:
            stream.setparams((1, 2, 8000, 0, "NONE", "NONE"))
            stream.writeframes(b"\x00\x00" * 800)


class TestSeparator(unittest.TestCase):
    def test_all_modes_and_expiring_handles(self):
        calls = []
        def execute(models, folder, source, model, quality):
            self.assertEqual(source.read_bytes(), b"test")
            calls.append((model, quality))
            make_stems(folder)
        with tempfile.TemporaryDirectory() as root:
            models = Path(root)
            for name in MODELS.values():
                (models / name).touch()
            client = TestClient(application(models, execute), base_url="http://127.0.0.1")
            for model in MODELS:
                for quality in ("standard", "fine"):
                    for backing in (True, False):
                        response = client.post(f"/split/{model}/{quality}/{backing}", files={"file": ("sample.wav", b"test")})
                        self.assertEqual(response.status_code, 200, response.text)
                        self.assertEqual(calls[-1], (model, quality))
                        receipt = response.json()
                        for role in ("instrumental", "vocals"):
                            url = f"/results/{receipt['token']}/{role}"
                            result = client.get(url)
                            if role == "vocals" or backing:
                                self.assertEqual(result.status_code, 200)
                                self.assertEqual(hashlib.sha256(result.content).hexdigest(), receipt[role]["sha256"])
                                self.assertEqual(str(len(result.content)), receipt[role]["bytes"])
                            else:
                                self.assertEqual(result.status_code, 404)
                            self.assertEqual(client.get(url).status_code, 404)
            self.assertEqual(client.get("/health", headers={"origin":"http://example.org"}).status_code, 403)

    def test_quality_uses_resolved_overlap(self):
        seen = []
        class Separator:
            def __init__(self, **options):
                pass
            def load_model(self, **options):
                self.model_instance = SimpleNamespace(overlap=3)
            def separate(self, *args, **kwargs):
                seen.append(self.model_instance.overlap)
        with patch.dict("sys.modules", {"audio_separator.separator": SimpleNamespace(Separator=Separator)}):
            for quality in ("standard", "fine"):
                infer(Path("."), Path("."), Path("x"), next(iter(MODELS)), quality)
        self.assertEqual(seen, [3, 6])
