"""Loopback speech endpoint shared by installed managed Python engines."""
from __future__ import annotations

import asyncio
import contextlib
import hmac
import logging
import os
import re
import tempfile
from pathlib import Path

from fastapi import FastAPI, HTTPException, Request, Response
import uvicorn

INSTANCE = os.environ.get("BGX_MANAGED_INSTANCE_ID", "")
LOG = logging.getLogger("speech")
SLOTS = {"speaker": "reference", "emotion": "emotionControl"}


def create_app(engine, store: Path, instance: str) -> FastAPI:
    if not instance:
        raise ValueError("managed instance required")
    lock = asyncio.Lock()
    pending: dict[str, dict[str, Path]] = {}
    timers = {}

    def release(key):
        timer = timers.pop(key, None)
        if timer:
            timer.cancel()
        for source in pending.pop(key, {}).values():
            source.unlink(missing_ok=True)

    @contextlib.asynccontextmanager
    async def lifespan(app):
        with tempfile.TemporaryDirectory(prefix="bgx-speech-") as directory:
            app.state.directory = Path(directory)
            app.state.model = await asyncio.to_thread(engine.load, store)
            try:
                yield
            finally:
                for key in list(pending):
                    release(key)

    app = FastAPI(lifespan=lifespan, docs_url=None, redoc_url=None, openapi_url=None)

    @app.get("/health")
    async def health():
        ready = getattr(app.state, "model", None) is not None
        return {"status": "ok" if ready else "loading", "modelLoaded": ready,
                "instanceId": instance, "modelId": engine.MODEL}

    def authorize(request, key):
        if not re.fullmatch(r"[a-f0-9]+", key) or not hmac.compare_digest(
            request.headers.get("x-bgx-instance", ""), instance
        ):
            raise HTTPException(403)

    @app.post("/v1/audio/speech/{key}/{slot}")
    async def upload(request: Request, key: str, slot: str):
        authorize(request, key)
        if slot not in engine.SLOTS or not request.headers.get("content-type", "").startswith("audio/"):
            raise HTTPException(400)
        async with lock:
            if slot in pending.get(key, {}):
                raise HTTPException(409)
            # No caller-supplied path or filename ever crosses the media boundary.
            if key in timers:
                timers.pop(key).cancel()
            try:
                with tempfile.NamedTemporaryFile(dir=app.state.directory, suffix=".wav", delete=False) as dest:
                    pending.setdefault(key, {})[slot] = Path(dest.name)
                    async for chunk in request.stream():
                        dest.write(chunk)
                    if dest.tell() == 0:
                        raise HTTPException(400)
            except BaseException:
                release(key)
                raise
            timers[key] = asyncio.get_running_loop().call_later(600, release, key)
            return {"accepted": True}

    @app.post("/v1/audio/speech/{key}")
    async def speech(request: Request, key: str):
        authorize(request, key)
        async with lock:
            if key in timers:
                timers.pop(key).cancel()
            try:
                body = await request.json()
                if not isinstance(body, dict) or body.get("schemaVersion") != 1:
                    raise ValueError("schema")
                if not isinstance(body.get("text"), str) or not body["text"].strip():
                    raise ValueError("text")
                roles = pending.get(key, {})
                if {slot for slot, name in SLOTS.items() if "audio" in body.get(name, {})} != roles.keys():
                    raise ValueError("media slots")
                execution = body.get("execution", {})
                if execution.get("runtimeProfile", "gpu") != "gpu":
                    raise ValueError("runtime profile")
                if execution.get("delivery", "complete") != "complete":
                    raise ValueError("delivery")
                fmt = body.get("outputPreference", {})
                if fmt.get("mime", "audio/wav") != "audio/wav" or fmt.get("channels", 1) != 1:
                    raise ValueError("output format")
                if fmt.get("sampleRateHz", engine.sample_rate(app.state.model)) != engine.sample_rate(app.state.model):
                    raise ValueError("sample rate")
                kwargs = engine.parameters(body, roles)
                wav = await asyncio.to_thread(engine.render, app.state.model, kwargs)
                if len(wav) <= 44 or wav[:4] != b"RIFF" or wav[8:12] != b"WAVE":
                    raise RuntimeError("empty or invalid WAV")
                return Response(wav, media_type="audio/wav")
            except (KeyError, ValueError, TypeError) as e:
                LOG.warning("invalid speech request (%s)", type(e).__name__)
                raise HTTPException(400, "invalid speech input") from e
            except Exception as e:
                LOG.error("speech synthesis failed (%s)", type(e).__name__)
                raise HTTPException(500, "speech synthesis failed") from e
            finally:
                release(key)
    return app


if __name__ == "__main__":
    os.environ.update(HF_HUB_OFFLINE="1", TRANSFORMERS_OFFLINE="1", MODELSCOPE_OFFLINE="1")
    import engine

    uvicorn.run(create_app(engine, Path(os.environ["BGX_TTS_STORE_ROOT"]), INSTANCE),
                host="127.0.0.1", port=int(os.environ["BGX_TTS_SIDECAR_PORT"]), access_log=False)
