"""Seed-VC 44.1kHz singing-only companion entry (L04)."""
def build_params(semi_tone_shift: int = 0) -> dict:
    return {"sample_rate": 44100, "f0_condition": True, "auto_f0_adjust": False, "semi_tone_shift": semi_tone_shift}
