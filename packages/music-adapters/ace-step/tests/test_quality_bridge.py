"""Regression checks against the pinned release parser and generation dataclasses."""
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from types import SimpleNamespace
from unittest.mock import Mock, patch
from fastapi import HTTPException

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "companion"))
from quality_bridge import CATALOG, JobPlanner, attach_controls, install_quality_controls, require_planner_checkpoint
from results import write_generation_receipt
from acestep.api import job_blocking_generation as jobs
from acestep.api.http.release_task_models import GenerateMusicRequest
from acestep.api.http.release_task_param_parser import RequestParser
from acestep.api.server_utils import parse_timesteps
from acestep.audio_utils import AudioSaver
from acestep.inference import GenerationConfig, GenerationParams


class QualityBindings(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        os.environ["ACESTEP_LM_MODEL_PATH"] = "acestep-5Hz-lm-1.7B"
        install_quality_controls(Path("."))

    def test_catalog_destinations_exist_in_pinned_engine(self):
        for row in CATALOG:
            target, wire = row["target"], row["wire"]
            with self.subTest(wire=wire):
                if target in ("params", "config"):
                    cls = GenerationParams if target == "params" else GenerationConfig
                    self.assertIn(wire, cls.__dataclass_fields__)
                elif target == "adaptation":
                    default = row["schema"].get("default", "a" * 64)
                    request = attach_controls(GenerateMusicRequest(task_type="text2music"), RequestParser({wire: default}))
                    self.assertEqual(request.managed_adaptation[wire], default)
                elif target == "results":
                    request = attach_controls(GenerateMusicRequest(task_type="text2music"), RequestParser({wire: True}))
                    self.assertTrue(request.managed_results[wire])
                else:
                    self.assertIn(wire, GenerateMusicRequest.model_fields)

    def test_adaptation_preserves_explicit_zero_and_rejects_a_path(self):
        request = GenerateMusicRequest(task_type="text2music")
        parsed = attach_controls(request, RequestParser({"bgx_adaptation_id": "a" * 64, "bgx_adaptation_scale": 0}))
        self.assertEqual(parsed.managed_adaptation, {"bgx_adaptation_id": "a" * 64, "bgx_adaptation_scale": 0})
        with self.assertRaises(HTTPException):
            attach_controls(request, RequestParser({"bgx_adaptation_id": "../private"}))
        self.assertEqual(attach_controls(request, RequestParser({})).managed_adaptation, {})

    def test_job_consumes_overrides_without_leaking_them_to_next_job(self):
        def setup(values):
            req = attach_controls(GenerateMusicRequest(task_type="text2music"), RequestParser(values))
            return jobs.build_generation_setup(req=req, caption="piano", global_caption="", lyrics="hello",
                bpm=90, key_scale="", time_signature="4", audio_duration=24, thinking=True, sample_mode=False,
                format_has_duration=False, use_cot_caption=False, use_cot_language=False, lm_top_k=0,
                lm_top_p=.9, parse_timesteps=parse_timesteps, is_instrumental=lambda _:False,
                default_dit_instruction="generate", task_instructions={})
        custom = setup(dict(timesteps="1,.5,0", dcw_enabled="false", lm_top_p="1", use_cot_metas="false",
                            sampler_mode="heun", mp3_bitrate="320k", mp3_sample_rate="44100"))
        self.assertEqual(custom.params.timesteps, [1,.5,0])
        self.assertEqual(custom.params.sampler_mode, "heun")
        self.assertEqual(custom.params.lm_top_p, 1)
        self.assertFalse(custom.params.dcw_enabled)
        self.assertFalse(custom.params.use_cot_metas)
        self.assertEqual((custom.config.mp3_bitrate,custom.config.mp3_sample_rate), ("320k",44100))
        self.assertEqual(setup({}).params.dcw_enabled, GenerationParams().dcw_enabled)
        self.assertIsNone(setup({"timesteps":""}).params.timesteps)

    def test_mp3_controls_match_the_encoder_allowlists(self):
        declared = {row["wire"]: row["schema"] for row in CATALOG}
        self.assertEqual(set(declared["mp3_sample_rate"]["enum"]), AudioSaver.MP3_ALLOWED_SAMPLE_RATES)
        self.assertEqual(set(declared["mp3_bitrate"]["enum"]), AudioSaver.MP3_ALLOWED_BITRATES)
        with self.assertRaises(HTTPException):
            attach_controls(GenerateMusicRequest(task_type="cover"), RequestParser({"mp3_sample_rate": 24000}))

    def test_planner_penalty_is_bound_to_one_job(self):
        callback=Mock()
        handler=SimpleNamespace(generate_with_stop_condition=callback)
        JobPlanner(handler, 1.15).generate_with_stop_condition(caption="piano")
        callback.assert_called_once_with(caption="piano", repetition_penalty=1.15)
        self.assertIs(handler.generate_with_stop_condition,callback)

    def test_explicitly_disabled_planning_clears_all_lm_features(self):
        requested = GenerateMusicRequest(task_type="text2music", thinking=False,
            lm_model_path="acestep-5Hz-lm-4B", use_cot_caption=True, use_cot_language=True,
            use_format=True, sample_mode=True, sample_query="Create a song")
        parsed = attach_controls(requested, RequestParser({"use_cot_metas": True}))
        self.assertIsNone(parsed.lm_model_path)
        self.assertFalse(parsed.use_cot_caption)
        self.assertFalse(parsed.use_cot_language)
        self.assertFalse(parsed.managed_params["use_cot_metas"])
        self.assertFalse(parsed.use_format)
        self.assertFalse(parsed.sample_mode)
        self.assertIsNone(parsed.sample_query)

    def test_sharded_planner_requires_all_referenced_weights(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            index = root / "model.safetensors.index.json"
            index.write_text(json.dumps({"weight_map": {"first": "first.safetensors",
                "second": "second.safetensors"}}), encoding="utf8")
            (root / "first.safetensors").touch()
            with self.assertRaisesRegex(FileNotFoundError, "second.safetensors"):
                require_planner_checkpoint(root)
            (root / "second.safetensors").touch()
            require_planner_checkpoint(root)

    def test_receipt_records_consumed_values_without_free_form_text(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            audio = root / "output.wav"
            audio.write_bytes(b"synthetic")
            job = "297be828-360f-4cdc-99c7-d18d7abe0c99"
            with patch.dict(os.environ, {"ACESTEP_TMPDIR": directory}):
                write_generation_receipt(
                    request=SimpleNamespace(model="acestep-v15-turbo", lm_negative_prompt="private lyric"),
                    params=SimpleNamespace(inference_steps=8, seed=0, thinking=False, timesteps=[1, .5, 0],
                        managed_planner_identity=None, dcw_enabled=False),
                    config=SimpleNamespace(audio_format="wav", mp3_sample_rate=48000),
                    result=SimpleNamespace(audios=[{"path": str(audio), "params": {"seed": 0}}]),
                    job_id=job, declarations=CATALOG,
                )
            record = json.loads((root / "managed-receipts" / f"{job}.json").read_bytes())
            self.assertEqual(record["parameters"]["seed"], 0)
            self.assertFalse(record["parameters"]["dcw_enabled"])
            self.assertEqual(record["parameters"]["timesteps"], [1, .5, 0])
            self.assertNotIn("lm_negative_prompt", record["parameters"])
            self.assertEqual(record["outputs"][0]["byteLength"], len(b"synthetic"))


if __name__ == "__main__":
    unittest.main()
