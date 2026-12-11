"""Use only registered checkpoint revisions in the managed ACE-Step service."""

import json
from pathlib import Path

from model_resources import load_components, verify_checkpoint, verify_file


class RuntimeModels:
    def __init__(self, runtime: Path):
        catalog = runtime / "companion/model-catalog.json"
        self.components = load_components(catalog)
        self.weights = runtime / "resources/checkpoints"
        self.receipt = runtime / "resources.json"
        self.engine = json.loads(catalog.read_bytes())["engine"]

    def require(self, name: str) -> Path:
        component = self.components.get(name)
        receipt = json.loads(self.receipt.read_bytes())
        if receipt.get("engine") != self.engine:
            raise ValueError("ACE-Step runtime engine differs from the locked wheel")
        if component is None or receipt["checkpointRevisions"].get(name) != component["revision"]:
            raise ValueError(f"Checkpoint is not prepared in this runtime: {name}")
        directory = self.weights / name
        verify_checkpoint(directory, component, verify_bytes=False)
        # These are loaded as Python, JSON, tokenizer configuration, or torch metadata.
        for entry in component["files"]:
            relative = Path(entry["path"]).relative_to(name)
            if relative.suffix != ".safetensors":
                verify_file(directory / relative, entry)
        return directory

    def install(self, api_server) -> None:
        handler_type = api_server.AceStepHandler
        def local_checkpoint(model_name, checkpoint_dir):
            if Path(checkpoint_dir).resolve() != self.weights.resolve():
                raise ValueError("ACE-Step requested a different checkpoint directory")
            return str(self.require(model_name))

        def verify_model_code(config_path, checkpoint_path):
            # ACE-Step normally replaces files with wheel-bundled model code.
            # Each managed snapshot keeps the code checked with its own weights.
            local_checkpoint(config_path, checkpoint_path)

        def verify_runtime_models(_handler, *, checkpoint_path, config_path, prefer_source, vae_variant=None):
            # The upstream bootstrap probe requires its default planner and may
            # rewrite checkpoints even when Hugging Face is offline.
            if vae_variant not in (None, "official"):
                raise ValueError(f"Unregistered ACE-Step VAE variant: {vae_variant}")
            for name in (config_path, "vae", "Qwen3-Embedding-0.6B"):
                local_checkpoint(name, checkpoint_path)

        def select_generation_handler(*, app_state, requested_model, get_model_name, job_id, log_fn):
            current = get_model_name(app_state._config_path)
            if requested_model == current and app_state.handler.model is not None:
                return app_state.handler, current
            self.require(requested_model)
            replacement = handler_type()
            status, initialized = replacement.initialize_service(
                config_path=requested_model, **app_state._service_init_kwargs,
            )
            if not initialized:
                raise RuntimeError(f"Could not load {requested_model}: {status}")
            retired = app_state.handler
            app_state.handler = replacement
            app_state._config_path = requested_model
            # The upstream lifespan retains a reference to its startup handler.
            # Clear the retired weights here even when that handler remains alive.
            retired.model = retired.vae = retired.text_encoder = retired.text_tokenizer = None
            retired.config = retired.silence_latent = None
            retired._release_system_memory()
            log_fn(f"ACE-Step job {job_id}: loaded DiT {requested_model}")
            return replacement, requested_model

        api_server._ensure_model_downloaded = local_checkpoint
        handler_type._ensure_models_present = verify_runtime_models
        handler_type._sync_model_code_if_needed = staticmethod(verify_model_code)
        api_server.select_generation_handler = select_generation_handler
