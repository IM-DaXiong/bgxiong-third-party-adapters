use super::*;
use serde_json::json;

#[test]
fn kits_enforces_account_isolation_file_limits_and_http_error_mapping() {
    let v = voices::KitsVoiceRef {
        account_scope: "acct-a".into(),
        voice_model_id: "vm-100".into(),
        title: "Voice A".into(),
    };
    assert!(voices::validate_account_bound_voice(&v, "acct-a").is_ok());
    assert_eq!(voices::validate_account_bound_voice(&v, "acct-b").unwrap_err(), "ACCOUNT_SCOPE_MISMATCH");

    let ok = convert::build_convert_request(
        &json!({"voiceModelId": "vm-100", "pitchShift": 0, "conversionStrength": 0.5, "modelVolumeMix": 0.5}),
        "wav",
        1024,
    ).unwrap();
    assert_eq!(ok["voiceModelId"], "vm-100");

    assert_eq!(convert::build_convert_request(&json!({"voiceModelId": "vm-100"}), "wav", convert::MAX_FILE_BYTES + 1).unwrap_err().0, "INVALID_INPUT");
    assert_eq!(convert::build_convert_request(&json!({"voiceModelId": "vm-100", "key": "D minor"}), "wav", 1024).unwrap_err().0, "INVALID_INPUT");
    assert_eq!(query::map_http_error(401), "UNAUTHORIZED");
    assert_eq!(query::map_http_error(422), "INVALID_INPUT");
    assert_eq!(query::map_http_error(429), "RATE_LIMITED");
    assert_eq!(query::map_job_response(&json!({"status": "success", "outputFileUrl": ""})), query::KitsStatus::ExpiredUrlNeedsRefresh);
}
