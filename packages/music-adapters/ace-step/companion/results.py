"""Keep generation evidence keyed by the queued task and actual file digest."""

import hashlib
import json
import logging
import math
import os
from pathlib import Path
import tempfile
from uuid import UUID


def quality_scores(handler, planner, params, audio):
    from acestep.core.scoring.lm_score import calculate_pmi_score_per_condition

    codes = handler.convert_src_audio_to_codes(audio["path"])
    if not codes.startswith("<|audio_code_"):
        return {}
    duration = params.duration
    metadata = {"bpm": params.bpm, "keyscale": params.keyscale, "timesignature": params.timesignature,
                "language": params.vocal_language,
                "duration": int(duration) if isinstance(duration, (int, float)) and duration > 0 else None}
    metadata = {key: value for key, value in metadata.items() if value not in (None, "", "unknown")}
    conditions, total, _ = calculate_pmi_score_per_condition(planner, codes, caption=params.caption or "",
        lyrics=params.lyrics or "", metadata=metadata)
    score = {"audioCodes": codes}
    if conditions and math.isfinite(total):
        score["qualityScore"] = {"overall": total, "conditions": {name: value for name, value in conditions.items()
                                                                        if math.isfinite(value)}}
    return score


def candidate_details(handler, planner, params, result, *, align, score):
    fields = {"pred_latent": "pred_latents", "encoder_hidden_states": "encoder_hidden_states",
              "encoder_attention_mask": "encoder_attention_mask", "context_latents": "context_latents",
              "lyric_token_ids": "lyric_token_idss"}
    details = []
    for index, audio in enumerate(result.audios):
        codes = audio.get("params", {}).get("audio_codes")
        item = {"audioCodes": codes} if isinstance(codes, str) and codes else {}
        if score and planner is not None and planner.llm_initialized:
            try:
                item.update(quality_scores(handler, planner, params, audio))
            except (AttributeError, IndexError, KeyError, RuntimeError, TypeError, ValueError) as error:
                logging.getLogger(__name__).warning("Candidate %d quality score unavailable: %s",
                                                    index + 1, type(error).__name__)
        if align and (params.lyrics or "").strip():
            try:
                inputs = {key: result.extra_outputs[slot][index:index + 1] for key, slot in fields.items()}
                inputs.update(vocal_language=params.vocal_language or "en", inference_steps=params.inference_steps, seed=42)
                timed = handler.get_lyric_timestamp(**inputs, total_duration_seconds=inputs["pred_latent"].shape[1] / 25)
                if timed["success"] and timed.get("lrc_text"):
                    item["lyricsLrc"] = timed["lrc_text"]
                alignment = handler.get_lyric_score(**inputs)
                if alignment["success"]:
                    item["alignmentScores"] = {name: float(alignment[key]) for name, key in
                        (("planner", "lm_score"), ("diffusion", "dit_score")) if math.isfinite(alignment[key])}
            except (AttributeError, IndexError, KeyError, RuntimeError, TypeError, ValueError) as error:
                logging.getLogger(__name__).warning("Candidate %d lyric alignment unavailable: %s",
                                                    index + 1, type(error).__name__)
            if "lyricsLrc" not in item:
                item["alignmentUnavailable"] = True
        details.append(item)
    return details


def write_generation_receipt(*, request, params, config, result, job_id, declarations) -> None:
    identity = str(UUID(job_id))
    root = Path(os.environ["ACESTEP_TMPDIR"]) / "managed-receipts"
    root.mkdir(exist_ok=True)
    controls = {}
    destinations = {"request": request, "api": request, "params": params, "config": config, "results": request}
    for row in declarations:
        if row["target"] == "adaptation":
            continue
        # Free-form text may contain the source lyrics or a private audio description.
        if row["schema"]["type"] == "string" and "enum" not in row["schema"]:
            continue
        value = (getattr(request, "managed_results", {}).get(row["wire"]) if row["target"] == "results"
                 else getattr(destinations[row["target"]], row["wire"], None))
        if value is None or isinstance(value, (str, bool, int, float)):
            controls[row["wire"]] = value
    controls["inference_steps"] = params.inference_steps
    controls["seed"] = params.seed
    controls["thinking"] = params.thinking
    controls["timesteps"] = params.timesteps
    controls["audio_format"] = config.audio_format

    outputs = []
    for index, audio in enumerate(result.audios):
        path = Path(audio["path"])
        with path.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        outputs.append({"index": index, "sha256": digest, "byteLength": path.stat().st_size,
                        "seed": audio.get("params", {}).get("seed")})
    adaptation = getattr(request, "managed_adaptation", {})
    adaptation_id = adaptation.get("bgx_adaptation_id")
    receipt = {"jobId": identity, "dit": request.model, "planner": params.managed_planner_identity,
               "adaptation": ({"id": adaptation_id, "scale": adaptation.get("bgx_adaptation_scale", 1.0)}
                              if adaptation_id else None),
               "parameters": controls, "outputs": outputs}
    temporary = None
    try:
        with tempfile.NamedTemporaryFile(dir=root, suffix=".tmp", delete=False) as stream:
            temporary = Path(stream.name)
            stream.write(json.dumps(receipt, allow_nan=False, indent=2).encode("utf8"))
        temporary.replace(root / f"{identity}.json")
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)
