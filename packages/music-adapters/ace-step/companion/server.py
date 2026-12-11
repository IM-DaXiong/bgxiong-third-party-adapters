"""Expose the pinned ACE-Step 1.5 server on the managed loopback port."""
from importlib.metadata import version
import json
import os
from pathlib import Path
from uuid import UUID


def main():
    runtime = Path(__file__).resolve().parents[1]
    from runtime_models import RuntimeModels
    models = RuntimeModels(runtime)
    for name in ("acestep-v15-turbo", "Qwen3-Embedding-0.6B", "vae"):
        models.require(name)

    port = int(os.environ["BGX_TTS_SIDECAR_PORT"])
    instance = os.environ["BGX_MANAGED_INSTANCE_ID"]
    temporary = runtime / "jobs"
    temporary.mkdir(exist_ok=True)
    os.environ.update(
        HF_HUB_OFFLINE="1",
        TRANSFORMERS_OFFLINE="1",
        ACESTEP_CHECKPOINTS_DIR=str(models.weights),
        ACESTEP_TMPDIR=str(temporary),
        ACESTEP_NO_INIT="false",
        ACESTEP_CONFIG_PATH="acestep-v15-turbo",
        ACESTEP_LM_MODEL_PATH="acestep-5Hz-lm-1.7B",
        ACESTEP_INIT_LLM="true",
        ACESTEP_LM_BACKEND="pt",
        ACESTEP_QUEUE_WORKERS="1",
        ACESTEP_API_WORKERS="1",
        ACESTEP_CONFIG_PATH2="",
        ACESTEP_CONFIG_PATH3="",
        ACESTEP_OFFLOAD_TO_CPU="true",
        ACESTEP_OFFLOAD_DIT_TO_CPU="true",
    )
    if version("ace-step") != "1.5.0":
        raise RuntimeError("The managed ACE-Step wheel must be 1.5.0")

    import torch
    import uvicorn
    from fastapi import HTTPException, Request
    from fastapi.responses import JSONResponse
    from acestep import api_server
    from acestep.api import startup_model_init

    if not torch.cuda.is_available():
        raise RuntimeError("ACE-Step requires an available CUDA device")

    # This wheel computes the API project path from site-packages.
    # Root it inside this managed package so it uses the verified checkpoints.
    api_server._get_project_root = lambda: str(models.weights.parent)
    models.install(api_server)
    def defer_planner(*, app, **_kwargs):
        app.state._llm_initialized = False
        app.state._llm_lazy_load_disabled = False
    startup_model_init.initialize_llm_at_startup = defer_planner
    from quality_bridge import install_quality_controls
    install_quality_controls(models.weights)
    examples = json.loads((runtime / "companion/examples.json").read_bytes())
    api_server.SIMPLE_EXAMPLE_DATA = examples["simple_mode"]
    api_server.CUSTOM_EXAMPLE_DATA = examples["text2music"]
    app = api_server.create_app()

    async def accepted_job(request):
        body = await request.json()
        try:
            [identity] = body["task_id_list"]
            identity = str(UUID(identity))
        except (KeyError, ValueError, TypeError, AttributeError) as error:
            raise HTTPException(422, detail="Expected one accepted music task ID") from error
        record = app.state.job_store.get(identity)
        if record is None:
            raise HTTPException(404, detail="Music task was not found")
        return identity, record

    @app.post("/managed_candidate_details")
    async def managed_candidate_details(request: Request):
        _, record = await accepted_job(request)
        return api_server._wrap_response((record.result or {}).get("managed_candidate_details", {}))

    @app.post("/managed_text_result")
    async def managed_text_result(request: Request):
        identity, record = await accepted_job(request)
        data = []
        if record.status == "succeeded":
            result = (record.result or {}).get("managed_text_result")
            if result is None:
                raise HTTPException(422, detail="Music task has a different result type")
            data.append(result)
        return api_server._wrap_response([{"task_id": identity, "result": json.dumps(data),
                                           "status": api_server._map_status(record.status)}])

    @app.middleware("http")
    async def managed_routes(request, call_next):
        if request.url.path == "/managed-health" and request.method == "GET":
            return JSONResponse({
                "status": "ok",
                "modelLoaded": bool(getattr(app.state, "_initialized", False)),
                "instanceId": instance,
            })
        if (request.url.path, request.method) not in {
            ("/release_task", "POST"),
            ("/query_result", "POST"),
            ("/managed_text_result", "POST"),
            ("/managed_candidate_details", "POST"),
            ("/create_random_sample", "POST"),
            ("/v1/audio", "GET"),
        }:
            return JSONResponse({"detail": "Unavailable route"}, status_code=404)
        return await call_next(request)

    uvicorn.run(app, host="127.0.0.1", port=port, access_log=False)


if __name__ == "__main__":
    main()
