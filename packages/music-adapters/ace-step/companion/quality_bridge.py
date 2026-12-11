"""Carry the managed parameter declaration through the pinned ACE-Step 1.5.0 HTTP facade."""
import json
import math
import os
from functools import partial
from pathlib import Path

from fastapi import HTTPException

from model_resources import indexed_shards


CATALOG = json.loads(Path(__file__).with_name("quality-fields.json").read_text("utf-8"))
PLANNERS = next(
    frozenset(row["schema"]["enum"]) for row in CATALOG if row["key"] == "plannerModel"
)
PLANNED_TASKS = {"text2music", "lego", "complete"}


def read_value(raw, schema):
    kind = schema["type"]
    if kind == "boolean":
        value = {"true": True, "false": False, "1": True, "0": False}[str(raw).lower()]
    elif kind == "integer":
        value = int(str(raw))
    elif kind == "number":
        value = float(raw)
    else:
        value = str(raw)
    if "enum" in schema and value not in schema["enum"]:
        raise ValueError("unsupported choice")
    if kind in {"integer", "number"} and not (
        math.isfinite(value) and schema.get("minimum", -math.inf) <= value <= schema.get("maximum", math.inf)
    ):
        raise ValueError("outside supported range")
    if isinstance(value, str) and len(value) > schema.get("maxLength", math.inf):
        raise ValueError("text is too long")
    return value


def attach_controls(req, parser):
    params, config = {}, {}
    model = (req.model or "acestep-v15-turbo").removeprefix("acestep-v15-")
    operation = "generate" if req.task_type == "text2music" else req.task_type
    for row in CATALOG:
        wire, target = row["wire"], row["target"]
        if target == "api" or operation not in row.get("operations", [operation]) or model not in row.get("models", [model]):
            continue
        raw = parser.get(wire)
        if raw is None or (isinstance(raw, str) and not raw.strip()):
            continue
        try:
            value = read_value(raw, row["schema"])
            if wire == "timesteps":
                times = [float(x.strip()) for x in value.split(",")]
                if not (all(0 <= t <= 1 for t in times) and times[0] > 0 and all(a > b for a,b in zip(times,times[1:]))):
                    raise ValueError("expected decreasing steps between 1 and 0")
        except (ValueError, KeyError, TypeError) as exc:
            raise HTTPException(422, detail=f"Invalid {wire}: {exc}") from exc
        if target == "request":
            setattr(req, wire, value)
        elif target == "params":
            params[wire] = value
        elif target == "config":
            config[wire] = value
    if params.get("flow_edit_n_min", 0) > params.get("flow_edit_n_max", 1):
        raise HTTPException(422, detail="Flow edit start must precede end")
    if req.lm_model_path and req.lm_model_path not in PLANNERS:
        raise HTTPException(422, detail="Unknown managed composition model")
    req.lm_backend = "pt"
    if req.task_type not in PLANNED_TASKS:
        req.thinking = False
    if not req.thinking:
        req.use_format = req.sample_mode = False
        req.sample_query = None
        req.use_cot_caption = req.use_cot_language = False
        req.lm_model_path = None
        params["use_cot_metas"] = False
    return req.model_copy(update={"managed_params": params, "managed_config": config})


class JobPlanner:
    """Bind repetition penalty to this job without changing a shared LM handler."""
    def __init__(self, handler, penalty):
        self._handler = handler
        self.generate_with_stop_condition = partial(handler.generate_with_stop_condition, repetition_penalty=penalty)

    def __getattr__(self, key):
        return getattr(self._handler, key)


def require_planner_checkpoint(directory: Path) -> None:
    if (directory / "model.safetensors").is_file():
        return
    index = directory / "model.safetensors.index.json"
    for shard in indexed_shards(index):
        if not (directory / shard).is_file():
            raise FileNotFoundError(directory / shard)


def install_quality_controls(weights):
    from acestep.api import job_blocking_generation as jobs
    from acestep.api.http import release_task_request_parser as http

    build_request = http.build_generate_music_request
    prepare = jobs.prepare_llm_generation_inputs
    build = jobs.build_generation_setup
    run = jobs.run_generation_with_optional_sequential_cover_mode
    startup_model = os.environ["ACESTEP_LM_MODEL_PATH"]

    def request(**kwargs):
        return attach_controls(build_request(**kwargs), kwargs["parser"])

    def prepare_for_job(**kwargs):
        req, state = kwargs["req"], kwargs["app_state"]
        current_name = getattr(state, "_managed_planner", startup_model)
        if req.thinking:
            name = req.lm_model_path or startup_model
            require_planner_checkpoint(weights / name)
            # The managed server has exactly one queued job worker. Only switch here,
            # after the previous job finishes, never while parsing a new submission.
            if state._llm_initialized and current_name != name:
                kwargs["llm_handler"].unload()
                state._llm_initialized = False
            state._llm_init_error = None
            state._llm_lazy_load_disabled = False
            kwargs["ensure_llm_ready_fn"]()
            if not state._llm_initialized:
                raise RuntimeError(state._llm_init_error or "Composition model did not initialize")
            state._managed_planner = name
        elif state._llm_initialized:
            kwargs["llm_handler"].unload()
            state._llm_initialized = False
        return prepare(**kwargs)

    def setup(**kwargs):
        result = build(**kwargs)
        req = kwargs["req"]
        for destination, values in ((result.params, req.managed_params), (result.config, req.managed_config)):
            for key, value in values.items():
                if not hasattr(destination, key):
                    raise ValueError(f"Unsupported ACE-Step parameter: {key}")
                setattr(destination, key, value)
        return result

    def generate(**kwargs):
        req = kwargs["req"]
        if kwargs["llm_handler"] is not None and req.lm_repetition_penalty != 1:
            kwargs["llm_handler"] = JobPlanner(kwargs["llm_handler"], req.lm_repetition_penalty)
        return run(**kwargs)

    http.build_generate_music_request = request
    jobs.prepare_llm_generation_inputs = prepare_for_job
    jobs.build_generation_setup = setup
    jobs.run_generation_with_optional_sequential_cover_mode = generate
