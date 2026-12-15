import pathlib
import sys
import pytest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
from companion.convert import build_svc_plan, verify_svc_weights, health_probe
from companion.relyrics import verify_relyrics_weights


def test_soulx_svc_and_relyrics_weights_are_isolated(tmp_path):
    (tmp_path / "config.yaml").write_text("sample_rate: 24000\n", encoding="utf-8")
    (tmp_path / "model-svc.pt").write_bytes(b"svc-weights")

    # G2 succeeds while G3 fails because model.pt is missing
    probe = health_probe(tmp_path)
    assert probe["ready"] is True
    assert probe["operationId"] == "std/singing.convert"

    with pytest.raises(FileNotFoundError, match="model.pt"):
        verify_relyrics_weights(tmp_path)

    # Now add model.pt and remove model-svc.pt -> G3 succeeds while G2 fails
    (tmp_path / "model.pt").write_bytes(b"relyrics-weights")
    (tmp_path / "model-svc.pt").unlink()
    relyrics_info = verify_relyrics_weights(tmp_path)
    assert relyrics_info["operationId"] == "std/singing.relyrics"

    with pytest.raises(FileNotFoundError, match="model-svc.pt"):
        verify_svc_weights(tmp_path)


def test_soulx_svc_plan_enforces_mutual_exclusion():
    plan = build_svc_plan("src.wav", "ref.wav", pitch_shift=0, auto_shift=False)
    assert plan["separate_reference_f0"] is True
    assert plan["applied_shift_semitones"] == 0
    with pytest.raises(ValueError, match="mutually exclusive"):
        build_svc_plan("src.wav", "ref.wav", pitch_shift=2, auto_shift=True)
