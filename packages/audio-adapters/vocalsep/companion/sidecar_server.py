"""Managed local audio separation. Only the host provisions model files."""
from __future__ import annotations

import hashlib
import os
from pathlib import Path
import secrets
import shutil
import tempfile
import threading
from typing import Literal

from fastapi import FastAPI, HTTPException, Request, UploadFile
from fastapi.responses import FileResponse
from starlette.background import BackgroundTask
from starlette.responses import Response

if __package__:
    from .inference import MODELS, infer
else:
    from inference import MODELS, infer

LIMIT = 512 * 1024 * 1024


def application(models: Path, execute=infer):
    app = FastAPI(docs_url=None, redoc_url=None, openapi_url=None)
    worker = threading.Lock()
    guard = threading.Lock()
    jobs = {}

    def expire(token):
        with guard:
            item = jobs.pop(token, None)
        if item:
            shutil.rmtree(item[0], ignore_errors=True)

    @app.middleware("http")
    async def local_requests(request: Request, call_next):
        if request.headers.get("origin") or request.headers.get("host", "").split(":")[0] != "127.0.0.1":
            return Response(status_code=403)
        if request.method == "POST":
            length = request.headers.get("content-length")
            if length and (not length.isdecimal() or int(length) > LIMIT):
                return Response(status_code=413)
        return await call_next(request)

    @app.get("/health")
    def health():
        ready = [model for model, name in MODELS.items() if (models / name).is_file()]
        return {"status": "ok" if ready else "missing", "modelLoaded": bool(ready), "models": ready,
                "instanceId": os.getenv("BGX_MANAGED_INSTANCE_ID")}

    @app.post("/split/{model}/{quality}/{backing}")
    def split(model: str, quality: Literal["standard", "fine"], backing: bool, file: UploadFile):
        if model not in MODELS or not (models / MODELS[model]).is_file():
            raise HTTPException(409, "Requested model is not installed")
        if file.size is None or file.size > LIMIT:
            raise HTTPException(413)
        if not worker.acquire(blocking=False):
            raise HTTPException(409, "Busy")
        folder = None
        try:
            folder = Path(tempfile.mkdtemp(prefix="stems-"))
            source = folder / "source.audio"
            with source.open("wb") as stream:
                shutil.copyfileobj(file.file, stream)
            if not source.stat().st_size:
                raise HTTPException(400, "Empty input")
            execute(models, folder, source, model, quality)
            token = secrets.token_hex(16)
            receipt = {"token": token}
            roles = {"vocals", "instrumental"} if backing else {"vocals"}
            for role in roles:
                output = folder / (role + ".wav")
                if not output.is_file() or output.is_symlink() or output.stat().st_size <= 44:
                    raise HTTPException(500, "Missing output")
                digest = hashlib.sha256()
                with output.open("rb") as stream:
                    for part in iter(lambda: stream.read(1024 * 1024), b""):
                        digest.update(part)
                receipt[role] = {"sha256": digest.hexdigest(), "bytes": str(output.stat().st_size)}
            source.unlink()
            if not backing:
                (folder / "instrumental.wav").unlink(missing_ok=True)
            with guard:
                jobs[token] = (folder, roles)
            timer = threading.Timer(900, expire, args=(token,))
            timer.daemon = True
            timer.start()
            folder = None
            return receipt
        finally:
            worker.release()
            if folder:
                shutil.rmtree(folder, ignore_errors=True)

    @app.get("/results/{token}/{role}")
    def fetch(token: str, role: Literal["vocals", "instrumental"]):
        with guard:
            item = jobs.get(token)
            if not item or role not in item[1]:
                raise HTTPException(404)
            item[1].remove(role)
            last = not item[1]
        return FileResponse(item[0] / (role + ".wav"), media_type="audio/wav", filename=role + ".wav",
                            background=BackgroundTask(expire, token) if last else None)

    return app


if __name__ == "__main__":
    import uvicorn
    uvicorn.run(application(Path(os.environ["BGX_TTS_STORE_ROOT"]) / "models"),
                host="127.0.0.1", port=int(os.environ["BGX_VOCALSEP_PORT"]), access_log=False)
