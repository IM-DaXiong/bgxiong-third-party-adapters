"""Managed local Seed-VC 44.1 kHz singing-only sidecar server (G4).

Strictly requires the 44.1 kHz singing checkpoint and config; NEVER falls back to
speech voice conversion weights, and verifies actual 44100 Hz WAV output.
"""
from __future__ import annotations

import hashlib
import os
import secrets
import shutil
import tempfile
import threading
import wave
from pathlib import Path
from typing import Callable, Optional

from fastapi import FastAPI, Form, HTTPException, Request, UploadFile
from fastapi.responses import FileResponse
from starlette.background import BackgroundTask
from starlette.responses import Response

CONFIG_FILE = "config_dit_mel_seed_uvit_whisper_base_f0_44k.yml"
WEIGHTS_FILE = "DiT_seed_v2_uvit_whisper_base_f0_44k_bigvgan_pruned_ft_ema_v2.pth"
EXPECTED_SAMPLE_RATE = 44100


def _sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def _resolve_weight(models_root: Path, filename: str) -> Optional[Path]:
    for candidate in (
        models_root / "singing" / "seed-vc-44k" / filename,
        models_root / "checkpoints" / "seed-vc-44k" / filename,
        models_root / filename,
    ):
        if candidate.is_file() and not candidate.is_symlink():
            return candidate
    return None


def _wav_sample_rate(path: Path) -> int:
    with wave.open(str(path), "rb") as wf:
        return wf.getframerate()


def default_seed_vc_infer(
    config_path: Path,
    weights_path: Path,
    source_wav: Path,
    reference_wav: Path,
    output_wav: Path,
    semi_tone_shift: int,
) -> dict:
    """Real Seed-VC 44.1kHz singing inference entrypoint."""
    try:
        import torch  # noqa: F401
        import seed_vc  # type: ignore
    except ImportError as exc:
        raise RuntimeError(
            f"SEED_VC_RUNTIME_MISSING: Seed-VC Python 推理依赖未安装 ({exc})"
        ) from exc
    runner = getattr(seed_vc, "convert_singing_44k", None)
    if runner is None:
        raise RuntimeError("SEED_VC_RUNTIME_API_MISSING: seed_vc.convert_singing_44k 不可用")
    runner(
        config_path=str(config_path),
        checkpoint_path=str(weights_path),
        source_wav=str(source_wav),
        reference_wav=str(reference_wav),
        output_wav=str(output_wav),
        f0_condition=True,
        auto_f0_adjust=False,
        semi_tone_shift=semi_tone_shift,
    )
    return {
        "sampleRateHz": EXPECTED_SAMPLE_RATE,
        "f0Condition": True,
        "autoF0Adjust": False,
        "semiToneShift": semi_tone_shift,
    }


def application(
    models_root: Path,
    execute: Callable = default_seed_vc_infer,
) -> FastAPI:
    app = FastAPI(docs_url=None, redoc_url=None, openapi_url=None)
    worker = threading.Lock()
    guard = threading.Lock()
    jobs: dict[str, tuple[Path, Path]] = {}

    def expire(token: str) -> None:
        with guard:
            item = jobs.pop(token, None)
        if item:
            shutil.rmtree(item[0], ignore_errors=True)

    @app.middleware("http")
    async def local_requests(request: Request, call_next):
        host = request.headers.get("host", "").split(":")[0]
        if request.headers.get("origin") or host not in ("127.0.0.1", "localhost", "testserver"):
            return Response(status_code=403)
        return await call_next(request)

    @app.get("/health")
    def health():
        cfg = _resolve_weight(models_root, CONFIG_FILE)
        weights = _resolve_weight(models_root, WEIGHTS_FILE)
        ready = bool(cfg and weights)
        return {
            "status": "ok" if ready else "missing",
            "pluginId": "local.singing.seed-vc",
            "pluginVersion": "1.0.0",
            "engine": "seed-vc-singing-44k",
            "sampleRateHz": EXPECTED_SAMPLE_RATE,
            "f0Condition": True,
            "readyOperations": ["std/singing.convert"] if ready else [],
            "weightsPresent": {"config": bool(cfg), "singing44k": bool(weights)},
            "instanceId": os.getenv("BGX_MANAGED_INSTANCE_ID"),
        }

    @app.post("/convert")
    def convert(
        source: UploadFile,
        reference: UploadFile,
        pitchShiftSemitones: int = Form(0),
    ):
        cfg = _resolve_weight(models_root, CONFIG_FILE)
        weights = _resolve_weight(models_root, WEIGHTS_FILE)
        if not cfg or not weights:
            raise HTTPException(
                409,
                "SINGING_WEIGHTS_MISSING_NO_SPEECH_FALLBACK: 缺少 Seed-VC 44.1kHz 歌声版权重，禁止回退说话版",
            )
        if not (-24 <= pitchShiftSemitones <= 24):
            raise HTTPException(422, "PITCH_SHIFT_OUT_OF_RANGE")
        if not worker.acquire(blocking=False):
            raise HTTPException(409, "Busy")
        folder = None
        try:
            folder = Path(tempfile.mkdtemp(prefix="seed-vc-44k-"))
            src_path = folder / "source.wav"
            ref_path = folder / "reference.wav"
            out_path = folder / "vocals.wav"
            with src_path.open("wb") as f:
                shutil.copyfileobj(source.file, f)
            with ref_path.open("wb") as f:
                shutil.copyfileobj(reference.file, f)
            if not src_path.stat().st_size or not ref_path.stat().st_size:
                raise HTTPException(400, "Empty audio input")
            try:
                meta = execute(cfg, weights, src_path, ref_path, out_path, pitchShiftSemitones)
            except RuntimeError as err:
                raise HTTPException(503, str(err)) from err
            if not out_path.is_file() or out_path.stat().st_size <= 44:
                raise HTTPException(500, "MISSING_OUTPUT_WAV")
            actual_sr = _wav_sample_rate(out_path)
            if actual_sr != EXPECTED_SAMPLE_RATE:
                raise HTTPException(
                    500,
                    f"SAMPLE_RATE_MISMATCH: 预期 {EXPECTED_SAMPLE_RATE} Hz，实测 {actual_sr} Hz",
                )
            token = secrets.token_hex(16)
            with guard:
                jobs[token] = (folder, out_path)
            return {
                "token": token,
                "pluginId": "local.singing.seed-vc",
                "operationId": "std/singing.convert",
                "loadedWeightFile": weights.name,
                "loadedWeightSha256": _sha256_file(weights),
                "sampleRateHz": actual_sr,
                "f0Condition": True,
                "autoF0Adjust": False,
                "semiToneShift": pitchShiftSemitones,
                "vocals": {
                    "sha256": _sha256_file(out_path),
                    "bytes": out_path.stat().st_size,
                },
                "meta": meta or {},
            }
        except Exception:
            if folder:
                shutil.rmtree(folder, ignore_errors=True)
            raise
        finally:
            worker.release()

    @app.get("/results/{token}/vocals")
    def get_result(token: str):
        with guard:
            item = jobs.get(token)
        if not item:
            raise HTTPException(404, "Result not found")
        return FileResponse(
            item[1],
            media_type="audio/wav",
            background=BackgroundTask(expire, token),
        )

    return app
