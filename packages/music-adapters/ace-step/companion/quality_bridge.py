"""Carry the managed parameter declaration through the pinned ACE-Step 1.5.0 HTTP facade."""
import json
import logging
import math
import os
import re
from functools import partial
from pathlib import Path

from fastapi import HTTPException

from adaptations import for_job, verify_registered
from model_resources import indexed_shards
from results import candidate_details, write_generation_receipt


CATALOG = json.loads(Path(__file__).with_name("quality-fields.json").read_text("utf-8"))
PLANNERS = next(
    frozenset(row["schema"]["enum"]) for row in CATALOG if row["key"] == "plannerModel"
)
PLANNED_TASKS = {"text2music"}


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
    if "pattern" in schema and not re.fullmatch(schema["pattern"], value):
        raise ValueError("invalid identifier")
    return value


def attach_controls(req, parser):
    params, config, adaptation, results = {}, {}, {}, {}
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
        elif target == "adaptation":
            adaptation[wire] = value
        elif target == "results":
            results[wire] = value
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
    format_only = str(parser.get("bgx_format_only")).lower() in ("true", "1")
    if format_only and not (req.thinking and req.use_format and (req.prompt or req.lyrics)):
        raise HTTPException(422, detail="Provide a caption or lyrics with composition planning to format")
    rewrite_lyrics = str(parser.get("bgx_rewrite_lyrics")).lower() in ("true", "1")
    return req.model_copy(update={"managed_params": params, "managed_config": config,
                                  "managed_format_only": format_only, "managed_adaptation": adaptation,
                                  "managed_results": results, "managed_original_lyrics": None if rewrite_lyrics else req.lyrics})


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
    success = jobs.build_generation_success_response
    analysis = jobs.maybe_handle_analysis_only_modes
    startup_model = os.environ["ACESTEP_LM_MODEL_PATH"]

    def request(**kwargs):
        return attach_controls(build_request(**kwargs), kwargs["parser"])

    def prepare_for_job(**kwargs):
        req, state = kwargs["req"], kwargs["app_state"]
        current_name = getattr(state, "_managed_planner", startup_model)
        req.__dict__["managed_planner_identity"] = None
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
            loaded = Path(kwargs["llm_handler"]._lm_full_model_path).name
            if loaded != name:
                kwargs["llm_handler"].unload()
                state._llm_initialized = False
                raise RuntimeError(f"Requested composition model {name}, loaded {loaded}")
            state._managed_planner = name
            req.__dict__["managed_planner_identity"] = loaded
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
        result.params.managed_planner_identity = getattr(req, "managed_planner_identity", None)
        return result

    def generate(**kwargs):
        req = kwargs["req"]
        planner = kwargs["llm_handler"]
        if planner is not None and req.lm_repetition_penalty != 1:
            kwargs["llm_handler"] = JobPlanner(planner, req.lm_repetition_penalty)
        adaptation = req.managed_adaptation
        identity = adaptation.get("bgx_adaptation_id")
        scale = adaptation.get("bgx_adaptation_scale", 1.0)
        checkpoint = verify_registered(weights.parents[1], identity, req.model) if identity else None
        handler = kwargs["dit_handler"]
        params = kwargs["params"]
        with for_job(handler, checkpoint, scale):
            result = run(**kwargs)
            if result.success:
                params.managed_candidate_details = candidate_details(handler, planner, params, result,
                    align=req.managed_results.get("bgx_aligned_lyrics", False),
                    score=req.managed_results.get("bgx_candidate_quality", False))
        if result.success:
            try:
                write_generation_receipt(request=req, params=kwargs["params"], config=kwargs["config"],
                    result=result, job_id=kwargs["job_id"], declarations=CATALOG)
            except (OSError, ValueError, TypeError, AttributeError, KeyError) as error:
                logging.getLogger(__name__).warning("Could not retain generation evidence for %s: %s",
                    kwargs["job_id"], type(error).__name__)
        return result

    def result_with_actual_model(**kwargs):
        kwargs["lm_model_name"] = kwargs["params"].managed_planner_identity or "disabled"
        result = success(**kwargs)
        details = getattr(kwargs["params"], "managed_candidate_details", [])
        if len(details) == len(result["audio_paths"]):
            result["managed_candidate_details"] = {path: detail for path, detail in zip(result["audio_paths"], details) if detail}
        return result

    def text_operation(**kwargs):
        req = kwargs["req"]
        if req.managed_format_only:
            params = kwargs["params"]
            return {"managed_text_result": {"kind": "format", "caption": params.caption or "",
                    "lyrics": req.managed_original_lyrics if req.managed_original_lyrics is not None else params.lyrics or ""},
                    "audio_paths": []}
        return analysis(**kwargs)

    http.build_generate_music_request = request
    jobs.prepare_llm_generation_inputs = prepare_for_job
    jobs.build_generation_setup = setup
    jobs.run_generation_with_optional_sequential_cover_mode = generate
    jobs.build_generation_success_response = result_with_actual_model
    jobs.maybe_handle_analysis_only_modes = text_operation
