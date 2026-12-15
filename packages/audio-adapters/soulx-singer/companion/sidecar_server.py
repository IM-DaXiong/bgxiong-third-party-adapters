"""Managed local SoulX-Singer sidecar server (G2 SVC + G3 Relyrics).

Strictly separates G2 (`model-svc.pt`) and G3 (`model.pt`) readiness:
having one weight installed NEVER marks the other operation ready.
"""
from __future__ import annotations

import hashlib
import json
import os
import secrets
import shutil
import tempfile
import threading
from pathlib import Path
from typing import Callable, Optional

from fastapi import FastAPI, Form, HTTPException, Request, UploadFile
from fastapi.responses import FileResponse
from starlette.background import BackgroundTask
from starlette.responses import Response

CONFIG_FILE = "config.yaml"
SVC_WEIGHTS_FILE = "model-svc.pt"
RELYRICS_WEIGHTS_FILE = "model.pt"
LIMIT = 512 * 1024 * 1024


def _sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def _resolve_weight(models_root: Path, filename: str) -> Optional[Path]:
    for candidate in (
        models_root / "singing" / "soulx-singer" / filename,
        models_root / "checkpoints" / "soulx-singer" / filename,
        models_root / filename,
    ):
        if candidate.is_file() and not candidate.is_symlink():
            return candidate
    return None


def default_svc_infer(
    config_path: Path,
    weights_path: Path,
    source_wav: Path,
    reference_wav: Path,
    output_wav: Path,
    pitch_shift: int,
    auto_shift: bool,
) -> dict:
    """Real SoulX-Singer SVC inference entrypoint (requires soulx_singer runtime)."""
    try:
        import torch  # noqa: F401
        import soulx_singer  # type: ignore
    except ImportError as exc:
        raise RuntimeError(
            f"SOULX_RUNTIME_MISSING: SoulX-Singer Python 推理依赖未安装 ({exc})"
        ) from exc
    runner = getattr(soulx_singer, "run_svc", None)
    if runner is None:
        raise RuntimeError("SOULX_RUNTIME_API_MISSING: soulx_singer.run_svc 不可用")
    runner(
        config_path=str(config_path),
        checkpoint_path=str(weights_path),
        source_wav=str(source_wav),
        reference_wav=str(reference_wav),
        output_wav=str(output_wav),
        pitch_shift=pitch_shift,
        auto_shift=auto_shift,
    )
    return {"appliedShiftSemitones": None if auto_shift else pitch_shift}


def default_relyrics_infer(
    config_path: Path,
    weights_path: Path,
    source_wav: Path,
    reference_wav: Optional[Path],
    output_wav: Path,
    lyrics_text: str,
    score_payload: Optional[dict],
) -> dict:
    """Real SoulX-Singer relyrics inference entrypoint (requires soulx_singer runtime)."""
    try:
        import torch  # noqa: F401
        import soulx_singer  # type: ignore
    except ImportError as exc:
        raise RuntimeError(
            f"SOULX_RUNTIME_MISSING: SoulX-Singer Python 推理依赖未安装 ({exc})"
        ) from exc
    runner = getattr(soulx_singer, "run_relyrics", None)
    if runner is None:
        raise RuntimeError("SOULX_RUNTIME_API_MISSING: soulx_singer.run_relyrics 不可用")
    runner(
        config_path=str(config_path),
        checkpoint_path=str(weights_path),
        source_wav=str(source_wav),
        reference_wav=str(reference_wav) if reference_wav else None,
        output_wav=str(output_wav),
        lyrics_text=lyrics_text,
        score=score_payload,
    )
    return {"operation": "std/singing.relyrics"}


def application(
    models_root: Path,
    svc_execute: Callable = default_svc_infer,
    relyrics_execute: Callable = default_relyrics_infer,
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
        svc = _resolve_weight(models_root, SVC_WEIGHTS_FILE)
        relyrics = _resolve_weight(models_root, RELYRICS_WEIGHTS_FILE)
        ready_ops = []
        if cfg and svc:
            ready_ops.append("std/singing.convert")
        if cfg and relyrics:
            ready_ops.append("std/singing.relyrics")
        return {
            "status": "ok" if ready_ops else "missing",
            "pluginId": "local.singing.soulx",
            "pluginVersion": "1.0.0",
            "engine": "soulx-singer",
            "readyOperations": ready_ops,
            "weightsPresent": {
                "config": bool(cfg),
                "svc": bool(svc),
                "relyrics": bool(relyrics),
            },
            "instanceId": os.getenv("BGX_MANAGED_INSTANCE_ID"),
        }

    @app.post("/convert")
    def convert(
        source: UploadFile,
        reference: UploadFile,
        pitchPolicy: str = Form("preserve_original"),
        pitchShiftSemitones: int = Form(0),
        autoShift: bool = Form(False),
    ):
        cfg = _resolve_weight(models_root, CONFIG_FILE)
        svc = _resolve_weight(models_root, SVC_WEIGHTS_FILE)
        if not cfg or not svc:
            raise HTTPException(409, "MISSING_SVC_WEIGHTS: 缺少 SoulX-Singer SVC 权重 model-svc.pt 或 config.yaml")
        if pitchPolicy == "preserve_original" and (autoShift or pitchShiftSemitones != 0):
            raise HTTPException(422, "STRICT_ORIGINAL_CONFLICT: 保持原调模式禁止开启自动移调或非零半音")
        if pitchPolicy == "manual_shift" and autoShift:
            raise HTTPException(422, "MANUAL_AND_AUTO_SHIFT_MUTUALLY_EXCLUSIVE")
        if not worker.acquire(blocking=False):
            raise HTTPException(409, "Busy")
        folder = None
        try:
            folder = Path(tempfile.mkdtemp(prefix="soulx-svc-"))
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
                meta = svc_execute(
                    cfg, svc, src_path, ref_path, out_path, pitchShiftSemitones, autoShift
                )
            except RuntimeError as err:
                raise HTTPException(503, str(err)) from err
            if not out_path.is_file() or out_path.stat().st_size <= 44:
                raise HTTPException(500, "MISSING_OUTPUT_WAV")
            token = secrets.token_hex(16)
            with guard:
                jobs[token] = (folder, out_path)
            return {
                "token": token,
                "pluginId": "local.singing.soulx",
                "operationId": "std/singing.convert",
                "loadedWeightFile": svc.name,
                "loadedWeightSha256": _sha256_file(svc),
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

    @app.post("/relyrics")
    def relyrics(
        source: UploadFile,
        lyricsText: str = Form(...),
        scoreJson: Optional[str] = Form(None),
        reference: Optional[UploadFile] = None,
    ):
        cfg = _resolve_weight(models_root, CONFIG_FILE)
        weights = _resolve_weight(models_root, RELYRICS_WEIGHTS_FILE)
        if not cfg or not weights:
            raise HTTPException(409, "MISSING_RELYRICS_WEIGHTS: 缺少 SoulX-Singer 改词权重 model.pt 或 config.yaml")
        if not lyricsText.strip():
            raise HTTPException(422, "LYRICS_REQUIRED: 改词重唱必须提供新歌词")
        score_payload = json.loads(scoreJson) if scoreJson else None
        if not worker.acquire(blocking=False):
            raise HTTPException(409, "Busy")
        folder = None
        try:
            folder = Path(tempfile.mkdtemp(prefix="soulx-relyrics-"))
            src_path = folder / "source.wav"
            ref_path = None
            out_path = folder / "vocals.wav"
            with src_path.open("wb") as f:
                shutil.copyfileobj(source.file, f)
            if reference is not None:
                ref_path = folder / "reference.wav"
                with ref_path.open("wb") as f:
                    shutil.copyfileobj(reference.file, f)
            try:
                meta = relyrics_execute(
                    cfg, weights, src_path, ref_path, out_path, lyricsText, score_payload
                )
            except RuntimeError as err:
                raise HTTPException(503, str(err)) from err
            if not out_path.is_file() or out_path.stat().st_size <= 44:
                raise HTTPException(500, "MISSING_OUTPUT_WAV")
            token = secrets.token_hex(16)
            with guard:
                jobs[token] = (folder, out_path)
            return {
                "token": token,
                "pluginId": "local.singing.soulx",
                "operationId": "std/singing.relyrics",
                "loadedWeightFile": weights.name,
                "loadedWeightSha256": _sha256_file(weights),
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
