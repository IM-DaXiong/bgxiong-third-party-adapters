"""Check the Windows host launch contract and actual model inference in one process."""
import argparse
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time
import urllib.request
import uuid

import psutil
from smoke import MODELS, submit


def run(sdk, root, store):
    instance = str(uuid.uuid4())
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        port = str(listener.getsockname()[1])
    origin = "http://127.0.0.1:" + port
    env = dict(os.environ, BGX_MANAGED_INSTANCE_ID=instance, BGX_TTS_SIDECAR_PORT=port,
               BGX_TTS_STORE_ROOT=str(store), BGX_EXTERNAL_PROVISIONED="1",
               HF_HUB_OFFLINE="1", TRANSFORMERS_OFFLINE="1", PYTHONNOUSERSITE="1")
    proc = subprocess.Popen(["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass",
                             "-File", r".\start-sidecar.ps1", "--port", port],
                            cwd=root, env=env, creationflags=subprocess.CREATE_NO_WINDOW)
    try:
        client = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        deadline = time.monotonic() + 60
        while True:
            if proc.poll() is not None or time.monotonic() > deadline:
                raise RuntimeError(f"Companion startup failed ({proc.returncode})")
            try:
                with client.open(origin + "/health", timeout=2) as response:
                    state = json.load(response)
                break
            except OSError:
                time.sleep(.2)
        assert state["instanceId"] == instance and state["modelLoaded"] and state["status"] == "ok", state
        assert set(state["models"]) == set(MODELS)
        for model in MODELS:
            for quality in ("standard", "fine"):
                for backing in (False, True):
                    with tempfile.TemporaryDirectory() as tmp:
                        submit(sdk, Path(tmp), model, quality, backing, origin)
    finally:
        if proc.poll() is None:
            children = psutil.Process(proc.pid).children(recursive=True)
            for child in reversed(children):
                try:
                    child.terminate()
                except psutil.NoSuchProcess:
                    pass
            psutil.wait_procs(children, timeout=10)
            proc.terminate()
        proc.wait(timeout=10)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    for arg in ("sdk", "root", "store"):
        parser.add_argument(arg, type=Path)
    args = parser.parse_args()
    run(args.sdk.resolve(), args.root.resolve(), args.store.resolve())
