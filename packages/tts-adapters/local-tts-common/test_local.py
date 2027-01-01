"""Fast, offline checks for the migrated native implementations and bundle contracts."""
import importlib.util
from pathlib import Path
import sys
import tempfile
import unittest

from fastapi.testclient import TestClient

from build import compile_spec, ENGINES, PACKAGES, read
from server import create_app


def load_adapter(name):
    root = PACKAGES / name / "companion"
    spec = importlib.util.spec_from_file_location(name, root / "engine.py")
    module = importlib.util.module_from_spec(spec)
    sys.path.insert(0, str(root))
    try:
        spec.loader.exec_module(module)
    finally:
        del sys.path[0]
    return module


INDEX = load_adapter("indextts")
VOX = load_adapter("voxcpm")
REF = INDEX.ROOT / "assets/default_spk_zh.wav"
BASIC = {"schemaVersion": 1, "text": "你好，比格熊。"}
CLONE = {**BASIC, "mode": "reference_clone", "reference": {"audio":{"mediaId":"ref"}}}


class Mapping(unittest.TestCase):
    def test_package_versions_and_operation(self):
        for name in ENGINES:
            spec, caps = compile_spec(name)
            self.assertEqual(caps, read(PACKAGES/name/"adapter/src/capabilities.json"))
            cap, = caps["capabilityContracts"]
            op, = cap["operations"]
            self.assertEqual((op["id"], op["version"]), ("std/speech.synthesize", 3))
            self.assertEqual(cap["modelIds"], [spec["modelId"]])
            slots = [s["role"] for s in op["mediaSlots"]]
            self.assertEqual(slots, {"indextts":["speaker","emotion"],"voxcpm":["speaker"],"piper":[]}[name])

    def test_index_default_and_language(self):
        result = INDEX.parameters(BASIC, {})
        self.assertEqual(result, {"text":BASIC["text"], "spk_audio_prompt":str(REF),
                                  "duration_factor":1.0, "lang":"ZH"})
        for text, lang in (("hello","EN"),("日よう日","JA"),("¿hola?","ES"),("مرحبا","AR")):
            self.assertEqual(INDEX.parameters({"text":text}, {})["lang"], lang)
        for length in (0.5, 2.0):
            args = INDEX.parameters(dict(BASIC,rate=dict(unit="duration_ratio",value=length)),{})
            self.assertEqual(args["duration_factor"], length)
        for length in (0.49, 2.01):
            with self.assertRaises(ValueError):
                INDEX.parameters(dict(BASIC,rate=dict(unit="duration_ratio",value=length)), {})

    def test_index_emotion_vector_and_segments(self):
        ctrl = dict(mode="vector", vector=[1]*8, alpha=0.0, useRandom=False,
                    intervalSilenceMs=0, maxTextTokensPerSegment=11)
        args = INDEX.parameters(dict(CLONE, emotionControl=ctrl), {"speaker":REF})
        expected = [0.9375,0.875,1.0,1.0,0.9375,0.9375,0.6875,0.5625]
        self.assertEqual(len(args["emo_vector"]),8)
        for got, base in zip(args["emo_vector"], expected):
            self.assertAlmostEqual(got, base*0.8/sum(expected))
        self.assertEqual(args["emo_alpha"],0)
        self.assertFalse(args["use_random"])
        self.assertEqual(args["interval_silence"],0)
        self.assertEqual(args["max_text_tokens_per_segment"],11)
        with self.assertRaises(ValueError):
            INDEX.parameters(dict(BASIC,emotionControl=dict(mode="vector",vector=[0]*7)),{})

    def test_index_dual_media_and_text(self):
        emotion = {"mode":"audio_reference","audio":{"mediaId":"emo"}}
        with tempfile.TemporaryDirectory() as directory:
            other = Path(directory)/"other.wav"
            other.write_bytes(REF.read_bytes())
            args = INDEX.parameters(dict(CLONE,emotionControl=emotion),{"speaker":REF,"emotion":other})
            self.assertEqual(args["spk_audio_prompt"],str(REF))
            self.assertEqual(args["emo_audio_prompt"],str(other))
        args=INDEX.parameters(dict(BASIC,emotionControl={"mode":"text","text":"欢快"}),{})
        self.assertTrue(args["use_emo_text"])
        self.assertEqual(args["emo_text"],"欢快")

    def test_vox_inference_and_design(self):
        plain=VOX.parameters(BASIC,{})
        self.assertEqual(plain,dict(text=BASIC["text"],cfg_value=2.0,inference_timesteps=10,denoise=False))
        self.assertEqual(VOX.parameters(dict(BASIC,mode="voice_design"),{}),plain)
        extensions=[dict(namespace="local.tts.voxcpm",key=k,value=v) for k,v in
                    (("inferenceTimesteps",17),("cfgValue",4.75),("denoiseReference",True))]
        args=VOX.parameters(dict(BASIC,mode="voice_design",voiceDesign=dict(controlPrompt="深沉"),
                                 extensions=extensions),{})
        self.assertEqual(args,dict(text="(深沉)"+BASIC["text"],cfg_value=4.75,
                                   inference_timesteps=17,denoise=True))
        with self.assertRaises(ValueError):
            VOX.parameters(dict(BASIC, extensions=extensions*2),{})

    def test_vox_reference_and_continuation(self):
        args=VOX.parameters(CLONE,{"speaker":REF})
        self.assertEqual(args["reference_wav_path"],str(REF))
        self.assertNotIn("prompt_text",args)
        ref=dict(CLONE["reference"],promptText="原文",styleControl="开心")
        args=VOX.parameters(dict(CLONE,reference=ref),{"speaker":REF})
        self.assertEqual(args["text"],"(开心)"+BASIC["text"])
        self.assertEqual(args["prompt_text"],"原文")
        self.assertEqual(args["reference_wav_path"],args["prompt_wav_path"])

    def test_no_silent_mode_or_field_fallback(self):
        for module in (INDEX, VOX):
            for request in (dict(BASIC,mode="bad"),dict(BASIC,pitch=4),
                            dict(CLONE,mode="plain"),dict(BASIC,mode="reference_clone")):
                with self.assertRaises(ValueError):
                    module.parameters(request,{})


class Endpoint(unittest.TestCase):
    class Stub:
        MODEL = INDEX.MODEL
        SLOTS = INDEX.SLOTS
        load = staticmethod(lambda store: object())
        sample_rate = staticmethod(INDEX.sample_rate)
        parameters = staticmethod(INDEX.parameters)
        render = staticmethod(lambda model, kwargs: Path(kwargs["spk_audio_prompt"]).read_bytes())

    def test_temporary_media_is_retired_on_success_or_error(self):
        app=create_app(self.Stub, REF.parent, "example")
        url="/v1/audio/speech/1234"
        headers={"X-Bgx-Instance":"example"}
        with TestClient(app) as client:
            self.assertTrue(client.get("/health").json()["modelLoaded"])
            self.assertEqual(client.post(url,json=BASIC).status_code,403)
            for status,request in ((400,BASIC),(200,CLONE)):
                upload=client.post(url+"/speaker",headers={**headers,"Content-Type":"audio/wav"},
                                   content=REF.read_bytes())
                self.assertEqual(upload.status_code,200)
                self.assertEqual(client.post(url,json=request,headers=headers).status_code,status)
                self.assertEqual(list(app.state.directory.iterdir()),[])
            self.assertEqual(client.post(url,json=CLONE,headers=headers).status_code,400)
            self.assertEqual(client.post(url+"/speaker",headers={**headers,"Content-Type":"audio/wav"},
                                         content=b"").status_code,400)
            self.assertEqual(list(app.state.directory.iterdir()),[])

    def test_no_unrequested_conversion_or_streaming(self):
        app=create_app(self.Stub, REF.parent, "example")
        with TestClient(app) as client:
            for k,v in (("execution",{"delivery":"stream"}),("outputPreference",{"channels":2}),
                        ("outputPreference",{"mime":"audio/mp3"}),("outputPreference",{"sampleRateHz":16000})):
                response=client.post("/v1/audio/speech/01",headers={"X-Bgx-Instance":"example"},
                                     json={**BASIC,k:v})
                self.assertEqual(response.status_code,400)


if __name__ == "__main__":
    unittest.main()
