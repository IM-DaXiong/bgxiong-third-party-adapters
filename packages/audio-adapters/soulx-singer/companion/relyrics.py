"""SoulX-Singer relyrics companion entry (L05). Separate from SVC; never uses SVC to fake relyrics."""
from __future__ import annotations
from .score import build_lyric_score_map

def prepare_relyrics_request(notes: list[dict], new_syllables: list[str]) -> dict:
    return {"operation": "std/singing.relyrics", "score": build_lyric_score_map(notes, new_syllables)}
