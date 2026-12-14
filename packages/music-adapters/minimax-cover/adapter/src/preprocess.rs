pub const FEATURE_TTL_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreprocessedFeature {
    pub feature_id: String,
    pub source_digest: String,
    pub created_at_ms: i64,
}

impl PreprocessedFeature {
    pub fn is_valid_for(&self, current_source_digest: &str, now_ms: i64) -> bool {
        self.source_digest == current_source_digest
            && now_ms >= self.created_at_ms
            && (now_ms - self.created_at_ms) < FEATURE_TTL_MS
    }
}
