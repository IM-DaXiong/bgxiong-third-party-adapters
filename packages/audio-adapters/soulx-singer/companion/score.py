"""Score, phoneme, duration, and lyric alignment builder for SoulX-Singer relyrics (L05)."""
from __future__ import annotations

def build_lyric_score_map(notes: list[dict], new_syllables: list[str]) -> dict:
    if not notes:
        raise ValueError("INVALID_ALIGNMENT: empty note sequence")
    if not new_syllables:
        raise ValueError("INVALID_ALIGNMENT: empty new_syllables")
    mapped = []
    needs_review = []
    for idx, note in enumerate(notes):
        if note["end_ms"] <= note["start_ms"]:
            raise ValueError(f"INVALID_ALIGNMENT: non-positive note duration at index {idx}")
        syl = new_syllables[idx] if idx < len(new_syllables) else ""
        duration_ms = note["end_ms"] - note["start_ms"]
        is_long_note = duration_ms >= 800
        if idx >= len(new_syllables):
            needs_review.append({"index": idx, "reason": "syllable_shortage"})
        mapped.append({
            "index": idx,
            "midi": note["midi"],
            "start_ms": note["start_ms"],
            "end_ms": note["end_ms"],
            "syllable": syl,
            "is_long_note": is_long_note,
        })
    if len(new_syllables) > len(notes):
        needs_review.append({"index": len(notes) - 1, "reason": "extra_syllables_require_split"})
    return {"mapped": mapped, "needs_review": needs_review}
