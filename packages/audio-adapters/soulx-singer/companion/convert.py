"""SoulX-Singer-SVC local companion entry (L03)."""
from __future__ import annotations

def build_svc_plan(source_wav: str, reference_wav: str, pitch_shift: int = 0, auto_shift: bool = False) -> dict:
    if auto_shift and pitch_shift != 0:
        raise ValueError("auto_shift and explicit pitch_shift are mutually exclusive")
    return {
        "source_wav": source_wav,
        "reference_wav": reference_wav,
        "pitch_shift": pitch_shift,
        "auto_shift": auto_shift,
        "applied_shift_semitones": pitch_shift if not auto_shift else None,
    }
