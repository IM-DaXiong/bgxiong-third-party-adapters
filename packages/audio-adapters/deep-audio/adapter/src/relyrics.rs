pub fn validate_relyrics_granularity(line_timed_requested: bool, provider_supports_line_timed: bool) -> Result<&'static str, &'static str> {
    if line_timed_requested && !provider_supports_line_timed {
        return Err("LINE_TIMED_UNSUPPORTED_USE_FULL_SONG");
    }
    Ok(if line_timed_requested { "lineTimed" } else { "fullSong" })
}
