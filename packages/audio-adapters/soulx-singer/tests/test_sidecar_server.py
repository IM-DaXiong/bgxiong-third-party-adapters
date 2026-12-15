"""Tests for SoulX-Singer sidecar server (G2 SVC & G3 Relyrics isolation)."""
from __future__ import annotations

import io
import wave
from pathlib import Path

from fastapi.testclient import TestClient

from companion.sidecar_server import (
    CONFIG_FILE,
    RELYRICS_WEIGHTS_FILE,
    SVC_WEIGHTS_FILE,
    application,
)


def _make_wav_bytes(sample_rate: int = 44100, frames: int = 4410) -> bytes:
    buf = io.BytesIO()
    with wave.open(buf, "wb") as wf:
        wf.setnchannels(1)
        wf.setsampwidth(2)
        wf.setframerate(sample_rate)
        wf.writeframes(b"\x01\x00" * frames)
    return buf.getvalue()


def test_g2_and_g3_readiness_are_strictly_isolated(tmp_path: Path):
    weights_dir = tmp_path / "singing" / "soulx-singer"
    weights_dir.mkdir(parents=True)
    (weights_dir / CONFIG_FILE).write_text("model: soulx\n", encoding="utf-8")
    # Only install G2 SVC weights; G3 must NOT report ready.
    (weights_dir / SVC_WEIGHTS_FILE).write_bytes(b"svc-checkpoint-bytes")

    def fake_svc(cfg, w, src, ref, out, shift, auto):
        out.write_bytes(_make_wav_bytes(44100))
        return {"appliedShiftSemitones": shift}

    def fake_relyrics(cfg, w, src, ref, out, lyrics, score):
        out.write_bytes(_make_wav_bytes(44100))
        return {"operation": "std/singing.relyrics"}

    client = TestClient(application(tmp_path, svc_execute=fake_svc, relyrics_execute=fake_relyrics))
    h = client.get("/health").json()
    assert h["readyOperations"] == ["std/singing.convert"]

    wav = _make_wav_bytes(44100)
    # G2 succeeds
    r_ok = client.post(
        "/convert",
        files={"source": ("src.wav", wav, "audio/wav"), "reference": ("ref.wav", wav, "audio/wav")},
        data={"pitchPolicy": "preserve_original", "pitchShiftSemitones": "0", "autoShift": "false"},
    )
    assert r_ok.status_code == 200
    body = r_ok.json()
    assert body["operationId"] == "std/singing.convert"
    assert body["loadedWeightFile"] == SVC_WEIGHTS_FILE
    audio_resp = client.get(f"/results/{body['token']}/vocals")
    assert audio_resp.status_code == 200
    assert len(audio_resp.content) > 44

    # G3 fails with 409 because model.pt is missing
    r_missing = client.post(
        "/relyrics",
        files={"source": ("src.wav", wav, "audio/wav")},
        data={"lyricsText": "新歌词第一行"},
    )
    assert r_missing.status_code == 409

    # Strict original pitch rejects autoShift=true
    r_conflict = client.post(
        "/convert",
        files={"source": ("src.wav", wav, "audio/wav"), "reference": ("ref.wav", wav, "audio/wav")},
        data={"pitchPolicy": "preserve_original", "pitchShiftSemitones": "0", "autoShift": "true"},
    )
    assert r_conflict.status_code == 422

    # Now add G3 weights and remove G2 weights -> G3 succeeds, G2 fails.
    (weights_dir / RELYRICS_WEIGHTS_FILE).write_bytes(b"relyrics-checkpoint-bytes")
    (weights_dir / SVC_WEIGHTS_FILE).unlink()
    assert client.get("/health").json()["readyOperations"] == ["std/singing.relyrics"]
    r_g3 = client.post(
        "/relyrics",
        files={"source": ("src.wav", wav, "audio/wav")},
        data={"lyricsText": "新歌词第一行"},
    )
    assert r_g3.status_code == 200
    assert r_g3.json()["loadedWeightFile"] == RELYRICS_WEIGHTS_FILE
    r_g2_missing = client.post(
        "/convert",
        files={"source": ("src.wav", wav, "audio/wav"), "reference": ("ref.wav", wav, "audio/wav")},
    )
    assert r_g2_missing.status_code == 409
