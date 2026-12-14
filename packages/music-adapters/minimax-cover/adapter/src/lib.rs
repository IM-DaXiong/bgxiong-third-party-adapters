pub mod preprocess;

use serde_json::Value;

pub fn validate_step2_generate(input: &Value, entitlement_verified: bool) -> Result<(), &'static str> {
    if !entitlement_verified {
        return Err("ENTITLEMENT_UNVERIFIED");
    }
    if input.get("featureId").is_some() && input.get("sourceAudio").is_some() {
        return Err("FEATURE_AND_SOURCE_MUTUALLY_EXCLUSIVE");
    }
    let lyrics = input["lyrics"].as_str().unwrap_or("");
    let len = lyrics.chars().count();
    if !(10..=1000).contains(&len) {
        return Err("INVALID_LYRICS_LENGTH");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn enforces_9_10_1000_1001_lyrics_bounds_and_24h_feature_ttl() {
        let feat = preprocess::PreprocessedFeature {
            feature_id: "f-1".into(),
            source_digest: "sha-src".into(),
            created_at_ms: 1000,
        };
        assert!(feat.is_valid_for("sha-src", 1000 + preprocess::FEATURE_TTL_MS - 1));
        assert!(!feat.is_valid_for("sha-src", 1000 + preprocess::FEATURE_TTL_MS));
        assert!(!feat.is_valid_for("sha-other", 2000));

        assert_eq!(validate_step2_generate(&json!({"featureId": "f-1", "lyrics": "a".repeat(9)}), true), Err("INVALID_LYRICS_LENGTH"));
        assert_eq!(validate_step2_generate(&json!({"featureId": "f-1", "lyrics": "a".repeat(10)}), true), Ok(()));
        assert_eq!(validate_step2_generate(&json!({"featureId": "f-1", "lyrics": "a".repeat(1000)}), true), Ok(()));
        assert_eq!(validate_step2_generate(&json!({"featureId": "f-1", "lyrics": "a".repeat(1001)}), true), Err("INVALID_LYRICS_LENGTH"));
        assert_eq!(validate_step2_generate(&json!({"featureId": "f-1", "sourceAudio": "s", "lyrics": "a".repeat(20)}), true), Err("FEATURE_AND_SOURCE_MUTUALLY_EXCLUSIVE"));
        assert_eq!(validate_step2_generate(&json!({"featureId": "f-1", "lyrics": "a".repeat(20)}), false), Err("ENTITLEMENT_UNVERIFIED"));
    }
}
