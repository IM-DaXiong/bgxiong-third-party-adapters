"""Tests for Seed-VC 44.1kHz singing-only sidecar server (G4)."""
from __future__ import annotations

import io
import wave
from pathlib import Path

from fastapi.testclient import TestClient

from companion.sidecar_server import CONFIG_FILE, WEIGHTS_FILE, application


def _make_wav_bytes(sample_rate: int = 44100, frames: int = 4410) -> bytes:
    buf = io.BytesIO()
    with wave.open(buf, "wb") as wf:
        wf.setnchannels(1)
        wf.setsampwidth(2)
        wf.setframerate(sample_rate)
        wf.writeframes(b"\x02\x00" * frames)
    return buf.getvalue()


def test_seed_vc_rejects_missing_singing_weights_and_enforces_44100hz(tmp_path: Path):
    def fake_infer_44k(cfg, w, src, ref, out, shift):
        out.write_bytes(_make_wav_bytes(44100))
        return {"semiToneShift": shift}

    client = TestClient(application(tmp_path, execute=fake_infer_44k))
    wav = _make_wav_bytes(44100)

    # Missing singing weights -> 409, never falls back to speech model
    assert client.get("/health").json()["readyOperations"] == []
    r_missing = client.post(
        "/convert",
        files={"source": ("src.wav", wav, "audio/wav"), "reference": ("ref.wav", wav, "audio/wav")},
    )
    assert r_missing.status_code == 409
    assert "SINGING_WEIGHTS_MISSING_NO_SPEECH_FALLBACK" in r_missing.text

    # Install 44.1kHz singing weights -> succeeds with 44100 Hz
    weights_dir = tmp_path / "singing" / "seed-vc-44k"
    weights_dir.mkdir(parents=True)
    (weights_dir / CONFIG_FILE).write_text("sr: 44100\n", encoding="utf-8")
    (weights_dir / WEIGHTS_FILE).write_bytes(b"seed-vc-44k-weights")

    assert client.get("/health").json()["readyOperations"] == ["std/singing.convert"]
    r_ok = client.post(
        "/convert",
        files={"source": ("src.wav", wav, "audio/wav"), "reference": ("ref.wav", wav, "audio/wav")},
        data={"pitchShiftSemitones": "0"},
    )
    assert r_ok.status_code == 200
    body = r_ok.json()
    assert body["sampleRateHz"] == 44100
    assert body["f0Condition"] is True
    assert body["autoF0Adjust"] is False

    # If a buggy backend outputs 22050 Hz, sidecar rejects instead of faking 44.1kHz
    def fake_infer_22k(cfg, w, src, ref, out, shift):
        out.write_bytes(_make_wav_bytes(22050))
        return {}

    bad_client = TestClient(application(tmp_path, execute=fake_infer_22k))
    r_bad_sr = bad_client.post(
        "/convert",
        files={"source": ("src.wav", wav, "audio/wav"), "reference": ("ref.wav", wav, "audio/wav")},
    )
    assert r_bad_sr.status_code == 500
    assert "SAMPLE_RATE_MISMATCH" in r_bad_sr.text
