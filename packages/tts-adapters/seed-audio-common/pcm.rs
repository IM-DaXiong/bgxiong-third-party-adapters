use alloc::vec::Vec;

/// Both Seed Audio generation APIs return interleaved stereo signed 16-bit little-endian PCM.
/// The project player requires a container; the unmodified samples are also kept as an attachment.
pub(crate) fn wrap_for_playback(samples: &[u8], sample_rate: u32) -> Option<Vec<u8>> {
    const FRAME_BYTES: u32 = 4;
    let data_len = u32::try_from(samples.len()).ok()?;
    if sample_rate == 0 || data_len == 0 || data_len % FRAME_BYTES != 0 {
        return None;
    }
    let riff_len = data_len.checked_add(36)?;
    let byte_rate = sample_rate.checked_mul(FRAME_BYTES)?;
    let mut wav = Vec::with_capacity(44 + samples.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_len.to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&(FRAME_BYTES as u16).to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(samples);
    Some(wav)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_preserves_stereo_pcm_samples() {
        let raw = [17, 0, 20, 0, 128, 255, 60, 0];
        let wav = wrap_for_playback(&raw, 16_000).unwrap();
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(&wav[22..24], &2u16.to_le_bytes());
        assert_eq!(&wav[24..28], &16_000u32.to_le_bytes());
        assert_eq!(&wav[34..36], &16u16.to_le_bytes());
        assert_eq!(&wav[44..], &raw);
        assert!(wrap_for_playback(&raw[..7], 16_000).is_none());
    }
}
