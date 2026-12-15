import pathlib
import sys
import pytest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
from companion.convert import (
    SINGING_CONFIG_FILE,
    SINGING_WEIGHTS_FILE,
    build_params,
    verify_singing_weights,
)


def test_seed_vc_44k_requires_singing_weights_no_speech_fallback(tmp_path):
    params = build_params(semi_tone_shift=0)
    assert params["sample_rate"] == 44100
    assert params["f0_condition"] is True
    assert params["auto_f0_adjust"] is False

    (tmp_path / SINGING_CONFIG_FILE).write_text("sr: 44100\n", encoding="utf-8")
    with pytest.raises(FileNotFoundError, match="SINGING_WEIGHTS_MISSING_NO_SPEECH_FALLBACK"):
        verify_singing_weights(tmp_path)

    (tmp_path / SINGING_WEIGHTS_FILE).write_bytes(b"singing-44k")
    info = verify_singing_weights(tmp_path)
    assert info["sampleRateHz"] == 44100
    assert info["f0Condition"] is True
