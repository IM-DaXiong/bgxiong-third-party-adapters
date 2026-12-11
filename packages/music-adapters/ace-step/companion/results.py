"""Keep generation evidence keyed by the queued task and actual file digest."""

import hashlib
import json
import os
from pathlib import Path
import tempfile
from uuid import UUID


def write_generation_receipt(*, request, params, config, result, job_id, declarations) -> None:
    identity = str(UUID(job_id))
    root = Path(os.environ["ACESTEP_TMPDIR"]) / "managed-receipts"
    root.mkdir(exist_ok=True)
    controls = {}
    destinations = {"request": request, "api": request, "params": params, "config": config}
    for row in declarations:
        # Free-form text may contain the source lyrics or a private audio description.
        if row["schema"]["type"] == "string" and "enum" not in row["schema"]:
            continue
        value = getattr(destinations[row["target"]], row["wire"], None)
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
    receipt = {"jobId": identity, "dit": request.model, "planner": params.managed_planner_identity,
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
