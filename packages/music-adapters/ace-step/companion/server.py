"""Expose the pinned ACE-Step 1.5 server on the managed loopback port."""
from importlib.metadata import version
import os
from pathlib import Path


def main():
    runtime = Path(__file__).resolve().parents[1]
    resource_root = runtime / "resources"
    weights = resource_root / "checkpoints"
    for entry in (
        "acestep-v15-turbo/model.safetensors",
        "acestep-5Hz-lm-0.6B/model.safetensors",
        "Qwen3-Embedding-0.6B/model.safetensors",
        "vae/diffusion_pytorch_model.safetensors",
    ):
        if not (weights / entry).is_file():
            raise FileNotFoundError(weights / entry)

    port = int(os.environ["BGX_TTS_SIDECAR_PORT"])
    instance = os.environ["BGX_MANAGED_INSTANCE_ID"]
    temporary = runtime / "jobs"
    temporary.mkdir(exist_ok=True)
    os.environ.update(
        HF_HUB_OFFLINE="1",
        TRANSFORMERS_OFFLINE="1",
        ACESTEP_CHECKPOINTS_DIR=str(weights),
        ACESTEP_TMPDIR=str(temporary),
        ACESTEP_NO_INIT="false",
        ACESTEP_CONFIG_PATH="acestep-v15-turbo",
        ACESTEP_LM_MODEL_PATH="acestep-5Hz-lm-1.7B",
        ACESTEP_INIT_LLM="auto",
        ACESTEP_LM_BACKEND="pt",
        ACESTEP_QUEUE_WORKERS="1",
    )
    base_model = weights / "acestep-v15-base" / "model.safetensors"
    os.environ["ACESTEP_CONFIG_PATH2"] = "acestep-v15-base" if base_model.is_file() else ""
    xl_model = weights / "acestep-v15-xl-sft" / "model.safetensors.index.json"
    os.environ["ACESTEP_CONFIG_PATH3"] = "acestep-v15-xl-sft" if xl_model.is_file() else ""
    if xl_model.is_file():
        # The API initializes each registered checkpoint; move inactive weights off GPU.
        os.environ["ACESTEP_OFFLOAD_TO_CPU"] = "true"
        os.environ["ACESTEP_OFFLOAD_DIT_TO_CPU"] = "true"
    if version("ace-step") != "1.5.0":
        raise RuntimeError("The managed ACE-Step wheel must be 1.5.0")

    import torch
    import uvicorn
    from fastapi.responses import JSONResponse
    from acestep import api_server

    if not torch.cuda.is_available():
        raise RuntimeError("ACE-Step requires an available CUDA device")

    # This wheel computes the API project path from site-packages.
    # Root it inside this managed package so it uses the verified checkpoints.
    api_server._get_project_root = lambda: str(resource_root)
    from quality_bridge import install_quality_controls
    install_quality_controls(weights)
    app = api_server.create_app()

    @app.middleware("http")
    async def managed_routes(request, call_next):
        if request.url.path == "/managed-health" and request.method == "GET":
            return JSONResponse({
                "status": "ok",
                "modelLoaded": (bool(getattr(app.state, "_initialized", False))
                                and (not base_model.is_file() or bool(getattr(app.state, "_initialized2", False)))
                                and (not xl_model.is_file() or bool(getattr(app.state, "_initialized3", False)))),
                "instanceId": instance,
            })
        if (request.url.path, request.method) not in {
            ("/release_task", "POST"),
            ("/query_result", "POST"),
            ("/v1/audio", "GET"),
        }:
            return JSONResponse({"detail": "Unavailable route"}, status_code=404)
        return await call_next(request)

    uvicorn.run(app, host="127.0.0.1", port=port, access_log=False)


if __name__ == "__main__":
    main()
