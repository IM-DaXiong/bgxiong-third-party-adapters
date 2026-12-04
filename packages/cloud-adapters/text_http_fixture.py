"""Encode a recorded complete answer as provider SSE for the package HTTP fixtures."""
import json


def stream_response(value):
    if "error" in value:
        frames = [value]
    elif "choices" in value:
        choice = value["choices"][0]
        base = {key: value[key] for key in ("model", "id")}
        frames = [
            {**base, "choices": [{"index": 0, "delta": choice["message"], "finish_reason": None}]},
            {**base, "choices": [{"index": 0, "delta": {}, "finish_reason": choice["finish_reason"]}]},
        ]
        if "usage" in value:
            frames.append({**base, "choices": [], "usage": value["usage"]})
        frames.append("[DONE]")
    else:
        start = {key: val for key, val in value.items() if key not in {"stop_reason", "content"}}
        frames = [{"type": "message_start", "message": {**start, "content": []}}]
        for index, block in enumerate(value["content"]):
            frames.append({"type": "content_block_start", "index": index, "content_block": block})
            frames.append({"type": "content_block_stop", "index": index})
        frames.extend([{"type": "message_delta", "delta": {"stop_reason": value["stop_reason"]}},
                       {"type": "message_stop"}])
    return "".join("data: " + (frame if isinstance(frame, str) else json.dumps(frame)) + "\n\n"
                   for frame in frames).encode()
