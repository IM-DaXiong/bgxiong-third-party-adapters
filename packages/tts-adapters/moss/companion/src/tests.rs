use super::*;
use std::{
    io::Cursor,
    sync::atomic::{AtomicUsize, Ordering},
};

fn wav(hz: u32, channels: u16, samples: u32) -> Vec<u8> {
    let mut data = Cursor::new(Vec::new());
    {
        let mut writer = hound::WavWriter::new(
            &mut data,
            hound::WavSpec {
                channels,
                sample_rate: hz,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for _ in 0..samples * channels as u32 {
            writer.write_sample(7i16).unwrap();
        }
        writer.finalize().unwrap();
    }
    data.into_inner()
}

fn plain() -> Value {
    json!({"schemaVersion":1,"mode":"plain","text":"中文 Test!"})
}
fn clone_input() -> Value {
    json!({"schemaVersion":1,"mode":"reference_clone","text":"你好。","reference":{"audio":{"mediaId":"sample"}}})
}

#[test]
fn only_supported_models_and_explicit_language_mapping() {
    assert!(Model::parse("../moss_tts_v15").is_err());
    assert_eq!(Model::parse("moss_tts_local"), Ok(Model::Local));
    let mut input = plain();
    input["seed"] = json!("2147483647");
    for (code, full) in [("zh", "Chinese"), ("en", "English")] {
        input["language"] = json!(code);
        let body = Model::V15.payload(&input, None).unwrap();
        assert_eq!(body["model"], "moss_tts_v15");
        assert_eq!(body["input"], "中文 Test!");
        assert_eq!(body["options"], json!({"language":full,"seed":2147483647}));
        assert!(Model::Local.payload(&input, None).is_err());
    }
    input["language"] = json!("fr");
    assert!(Model::V15.payload(&input, None).is_err());
    input.as_object_mut().unwrap().remove("language");
    input["seed"] = json!("4294967295");
    assert!(Model::V15.payload(&input, None).is_err());
    assert_eq!(
        Model::Local.payload(&input, None).unwrap()["options"]["seed"],
        4294967295u32
    );
    for seed in ["-1", "4294967296", "01", "1.5", ""] {
        input["seed"] = json!(seed);
        assert!(Model::Local.payload(&input, None).is_err());
    }
}

#[test]
fn undeclared_inputs_and_foreign_media_never_reach_backend() {
    for key in [
        "instruction",
        "emotionControl",
        "options",
        "rate",
        "voice_ref",
        "path",
        "voiceId",
    ] {
        let mut input = plain();
        input[key] = json!({"path":"C:/private/file.wav"});
        assert!(Model::V15.payload(&input, None).is_err());
    }
    let mut input = clone_input();
    assert!(Model::V15.payload(&input, None).is_err());
    let file = tempfile::NamedTempFile::new().unwrap();
    assert!(Model::V15.payload(&plain(), Some(file.path())).is_err());
    input["reference"]["promptText"] = json!("unverified");
    assert!(Model::V15.payload(&input, Some(file.path())).is_err());
}

#[test]
fn reference_boundary_uses_a_private_path_only_above_five_mib() {
    for delta in [-2i64, 0, 2] {
        let size = (model::INLINE_LIMIT as i64 + delta) as u32;
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), wav(24000, 1, (size - 44) / 2)).unwrap();
        assert_eq!(file.as_file().metadata().unwrap().len(), size as u64);
        validate_reference(file.path()).unwrap();
        let input = Model::V15
            .payload(&clone_input(), Some(file.path()))
            .unwrap();
        if delta > 0 {
            assert_eq!(input["voice_ref"]["type"], "path");
            assert_eq!(input["voice_ref"]["path"], file.path().to_str().unwrap());
        } else {
            assert_eq!(input["voice_ref"]["type"], "base64");
            assert!(input["voice_ref"].get("path").is_none());
        }
    }
}

#[test]
fn verify_audio_instead_of_trusting_http_status() {
    let mut mono = wav(24000, 1, 120);
    let stereo = wav(48000, 2, 90);
    Model::V15.verify(&mono).unwrap();
    Model::Local.verify(&stereo).unwrap();
    assert!(Model::Local.verify(&mono).is_err());
    assert!(Model::V15.verify(&stereo).is_err());
    assert!(Model::V15.verify(&wav(24000, 1, 0)).is_err());
    mono.truncate(46);
    assert!(Model::V15.verify(&mono).is_err());
    let mut input = plain();
    input["outputPreference"] = json!({"channels":2,"sampleRateHz":48000,"mime":"audio/wav"});
    Model::Local.payload(&input, None).unwrap();
    assert!(Model::V15.payload(&input, None).is_err());
}

#[test]
fn expiry_removes_unclaimed_references_and_rejects_late_synthesis() {
    let mut state = Requests::default();
    let file = tempfile::NamedTempFile::new().unwrap().into_temp_path();
    let location = file.to_path_buf();
    let now = Instant::now();
    state.pending.insert("a0".into(), (file, now));
    state.expire(now + TTL);
    assert!(!location.exists());
    assert_eq!(state.take("a0".into()).unwrap_err(), CONFLICT);
}

#[test]
fn missing_weights_fail_before_launch_and_leave_empty_store_untouched() {
    let root = tempfile::tempdir().unwrap();
    let result = Engine::launch(Model::V15, root.path(), root.path());
    assert_eq!(result.err(), Some("selected model is not installed"));
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
}

async fn serve(app: Router) -> u16 {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    port
}

async fn fake(loaded: bool, valid: bool) -> (Engine, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let upstream=Router::new()
        .route("/v1/models",get(move ||async move{
            Json(json!({"data":[{"id":"moss_tts_v15","family":"moss_tts_v15","configured":true,"loaded":loaded}]}))
        }))
        .route("/v1/audio/speech",post(move |Json(body):Json<Value>|{
            let count=count.clone();
            async move{
                assert_eq!(body["model"],"moss_tts_v15");
                if body["voice_ref"].is_object(){
                    assert_eq!(body["voice_ref"]["type"],"base64");
                }
                count.fetch_add(1,Ordering::SeqCst);
                ([("content-type","audio/wav")],if valid{wav(24000,1,80)}else{b"not audio".to_vec()})
            }
        }));
    (
        Engine::new(Model::V15, serve(upstream).await).unwrap(),
        calls,
    )
}

#[tokio::test]
async fn readiness_requires_inference_and_loaded_model() {
    for (loaded, valid) in [(false, true), (true, false), (true, true)] {
        let (engine, calls) = fake(loaded, valid).await;
        assert_eq!(engine.warmup().await.is_ok(), loaded && valid);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn loopback_authentication_upload_cleanup_and_single_use() {
    let (engine, calls) = fake(true, true).await;
    let session = Session::new("unit-test".into(), engine).unwrap();
    let loading = health(State(session.clone())).await.0;
    assert_eq!(loading["modelLoaded"], false);
    assert_eq!(loading["status"], "loading");
    session.initialize().await.unwrap();
    let port = serve(routes(session.clone())).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let root = format!("http://127.0.0.1:{port}/v1/audio/speech");
    let post = |key: &str| {
        client
            .post(format!("{root}/{key}"))
            .header("X-Bgx-Instance", "unit-test")
            .header("X-Bgx-Model", "moss_tts_v15")
    };
    let send = |key: &str| {
        post(key)
            .header("Content-Type", "audio/wav")
            .body(wav(24000, 1, 100))
    };
    let file_count = || session.directory.path().read_dir().unwrap().count();
    let status = client
        .get(format!("http://127.0.0.1:{port}/health"))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(status["modelLoaded"], true);
    assert_eq!(status["modelId"], "moss_tts_v15");
    assert_eq!(
        client
            .post(format!("{root}/10"))
            .header("X-Bgx-Instance", "unit-test")
            .header("X-Bgx-Model", "moss_tts_local")
            .json(&plain())
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        client
            .post(format!("{root}/10"))
            .json(&plain())
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send("10/emotion").send().await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send("10/speaker").send().await.unwrap().status(),
        StatusCode::OK
    );
    assert_eq!(
        send("10/speaker").send().await.unwrap().status(),
        StatusCode::CONFLICT
    );
    assert_eq!(file_count(), 1);
    assert_eq!(
        post("10")
            .json(&clone_input())
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(file_count(), 0);
    assert_eq!(
        post("10").json(&plain()).send().await.unwrap().status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        send("10/speaker").send().await.unwrap().status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        send("20/speaker").send().await.unwrap().status(),
        StatusCode::OK
    );
    assert_eq!(
        post("20").json(&plain()).send().await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(file_count(), 0);
    assert_eq!(
        post("30").json(&plain()).send().await.unwrap().status(),
        StatusCode::OK
    );
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}
