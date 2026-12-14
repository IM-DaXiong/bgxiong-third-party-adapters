import pathlib, sys
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import pytest
from companion.score import build_lyric_score_map

def test_score_handles_long_notes_char_count_delta_and_invalid_alignment():
    notes = [{"midi": 60, "start_ms": 0, "end_ms": 950}, {"midi": 62, "start_ms": 950, "end_ms": 1300}]
    res = build_lyric_score_map(notes, ["风", "起", "了"])
    assert res["mapped"][0]["is_long_note"] is True
    assert any(r["reason"] == "extra_syllables_require_split" for r in res["needs_review"])

    short = build_lyric_score_map(notes, ["风"])
    assert any(r["reason"] == "syllable_shortage" for r in short["needs_review"])

    with pytest.raises(ValueError, match="INVALID_ALIGNMENT"):
        build_lyric_score_map([{"midi": 60, "start_ms": 500, "end_ms": 500}], ["风"])
