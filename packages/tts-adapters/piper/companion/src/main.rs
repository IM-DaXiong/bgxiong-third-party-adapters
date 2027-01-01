//! Single-use loopback transport. The reviewed CLI and voice map live in the
//! host-authorized store; neither executable paths nor CLI flags come from WASM.
use axum::{
    extract::{Path as RoutePath, State},
    http::{header, HeaderMap, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{io::AsyncWriteExt, net::TcpListener, process::Command, sync::Notify, time::timeout};

struct Session {
    program: PathBuf,
    root: PathBuf,
    voices: Value,
    instance: String,
    taken: AtomicBool,
    done: Notify,
}

fn model(root: &Path, map: &Value, voice: Option<&str>) -> Option<PathBuf> {
    let selected = voice.map(str::trim).filter(|v| !v.is_empty());
    let key = match selected {
        Some(id) => map.get("voices")?.get(id)?.as_str()?,
        None => map.get("modelPath")?.as_str()?,
    };
    // Absolute paths are permitted only in the trusted local map (user imports).
    let path = root.join(key);
    let extension = path.extension().and_then(|s| s.to_str())?;
    (extension.eq_ignore_ascii_case("onnx") && path.is_file()).then_some(path)
}

fn validate(body: &Value) -> Option<(&str, Option<&str>)> {
    let fields = body.as_object()?;
    if fields.keys().any(|key| {
        !matches!(
            key.as_str(),
            "schemaVersion" | "text" | "mode" | "voiceId" | "execution" | "outputPreference"
        )
    }) || body["schemaVersion"] != 1
        || fields.get("mode").is_some_and(|v| v != "plain")
    {
        return None;
    }
    if let Some(execution) = fields.get("execution") {
        if execution
            .as_object()?
            .iter()
            .any(|(name, value)| match name.as_str() {
                "delivery" => value != "complete",
                "runtimeProfile" => value != "cpu",
                _ => true,
            })
        {
            return None;
        }
    }
    if let Some(pref) = fields.get("outputPreference") {
        if pref
            .as_object()?
            .iter()
            .any(|(name, value)| name != "mime" || value != "audio/wav")
        {
            return None;
        }
    }
    let text = body.get("text")?.as_str()?;
    let voice = match body.get("voiceId") {
        Some(v) => Some(v.as_str()?),
        None => None,
    };
    (!text.trim().is_empty()).then_some((text, voice))
}

async fn infer(program: &Path, path: &Path, text: &str) -> io::Result<Vec<u8>> {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    cmd.arg("--model")
        .arg(path)
        .args(["--output_file", "-"])
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn()?;
    let mut stdin = child.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
    let input = text.as_bytes().to_vec();
    let writer = tokio::spawn(async move { stdin.write_all(&input).await });
    let output = child.wait_with_output().await?;
    writer.await??;
    if !output.status.success()
        || output.stdout.len() <= 44
        || !output.stdout.starts_with(b"RIFF")
        || &output.stdout[8..12] != b"WAVE"
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(output.stdout)
}

async fn health(State(s): State<Arc<Session>>) -> Json<Value> {
    let available = !s.taken.load(Ordering::Acquire);
    Json(json!({"modelId":"piper", "instanceId":s.instance,
        "status":if available {"ok"} else {"busy"}, "modelLoaded":available}))
}

async fn speech(
    State(s): State<Arc<Session>>,
    RoutePath(key): RoutePath<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<impl IntoResponse, StatusCode> {
    if headers.get("x-bgx-instance").and_then(|h| h.to_str().ok()) != Some(&s.instance)
        || key.is_empty()
        || !key.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(StatusCode::FORBIDDEN);
    }
    let (text, voice) = validate(&body).ok_or(StatusCode::BAD_REQUEST)?;
    let path = model(&s.root, &s.voices, voice).ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
    if s.taken.swap(true, Ordering::AcqRel) {
        return Err(StatusCode::CONFLICT);
    }
    let result = timeout(Duration::from_secs(590), infer(&s.program, &path, text)).await;
    s.done.notify_one();
    let bytes = result
        .map_err(|_| StatusCode::GATEWAY_TIMEOUT)?
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(([(header::CONTENT_TYPE, "audio/wav")], bytes))
}

async fn serve() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(env::var_os("BGX_TTS_STORE_ROOT").ok_or("Missing store")?);
    let program = root.join(format!("piper{}", env::consts::EXE_SUFFIX));
    let instance = env::var("BGX_MANAGED_INSTANCE_ID")?;
    let port = env::var("BGX_TTS_SIDECAR_PORT")?.parse::<u16>()?;
    let voices: Value = serde_json::from_slice(&fs::read(root.join("voices.json"))?)?;
    let any_voice = voices
        .get("voices")
        .and_then(Value::as_object)
        .is_some_and(|m| m.keys().any(|k| model(&root, &voices, Some(k)).is_some()));
    if !root.is_absolute()
        || instance.is_empty()
        || port == 0
        || !program.is_file()
        || (!any_voice && model(&root, &voices, None).is_none())
    {
        return Err("Missing Piper resources".into());
    }
    let session = Arc::new(Session {
        program,
        root,
        voices,
        instance,
        taken: false.into(),
        done: Notify::new(),
    });
    let app = Router::new()
        .route("/health", get(health))
        .route("/v1/audio/speech/:key", post(speech))
        .with_state(session.clone());
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            let _ = timeout(Duration::from_secs(60), session.done.notified()).await;
        })
        .await?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(serve())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_declared_fields_are_accepted() {
        let input = json!({"schemaVersion":1,"text":" 你好 ","mode":"plain","voiceId":"角色"});
        assert_eq!(validate(&input), Some((" 你好 ", Some("角色"))));
        for (k, v) in [
            ("voiceId", json!(3)),
            ("text", json!("")),
            ("mode", json!("voice_design")),
            ("execution", json!({"delivery":"stream"})),
            ("pitch", json!(0)),
            ("outputPreference", json!({"mime":"audio/mp3"})),
        ] {
            let mut x = input.clone();
            x[k] = v;
            assert!(validate(&x).is_none());
        }
    }

    #[test]
    fn untrusted_input_cannot_choose_files() {
        let root = env::temp_dir().join(format!("bgx-piper-test-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let file = root.join("声音.onnx");
        fs::write(&file, b"fixture").unwrap();
        let map = json!({"voices":{"zh":"声音.onnx"},"modelPath":"声音.onnx"});
        assert_eq!(model(&root, &map, None), Some(file.clone()));
        assert_eq!(model(&root, &map, Some("zh")), Some(file.clone()));
        assert!(model(&root, &map, file.to_str()).is_none());
        assert!(model(&root, &map, Some("../secret")).is_none());
        fs::remove_file(file).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
