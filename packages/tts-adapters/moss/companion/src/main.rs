//! Native managed speech session. It never locates, downloads, or installs models.
mod model;
mod runtime;
use axum::{
    body::Body,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use http_body_util::BodyExt;
use model::{validate_reference, Model};
use runtime::Engine;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    env,
    net::Ipv4Addr,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tempfile::TempPath;
use tokio::{io::AsyncWriteExt, net::TcpListener, sync::Mutex};

const TTL: Duration = Duration::from_secs(600);
type Error = (StatusCode, &'static str);
const INVALID: Error = (StatusCode::BAD_REQUEST, "invalid speech request");
const CONFLICT: Error = (StatusCode::CONFLICT, "speech key already used");
const IO: Error = (StatusCode::INTERNAL_SERVER_ERROR, "media staging failed");

#[derive(Default)]
struct Requests {
    pending: HashMap<String, (TempPath, Instant)>,
    consumed: HashSet<String>,
}

impl Requests {
    fn expire(&mut self, now: Instant) {
        self.pending.retain(|key, (_, since)| {
            if now.duration_since(*since) >= TTL {
                self.consumed.insert(key.clone());
                false
            } else {
                true
            }
        });
    }
    fn take(&mut self, key: String) -> Result<Option<TempPath>, Error> {
        self.expire(Instant::now());
        if !self.consumed.insert(key.clone()) {
            return Err(CONFLICT);
        }
        Ok(self.pending.remove(&key).map(|(file, _)| file))
    }
}

struct Session {
    instance: String,
    engine: Engine,
    ready: AtomicBool,
    requests: Mutex<Requests>,
    running: Mutex<()>,
    directory: tempfile::TempDir,
}
impl Session {
    fn new(instance: String, engine: Engine) -> Result<Arc<Self>, &'static str> {
        Ok(Arc::new(Self {
            instance,
            engine,
            ready: AtomicBool::new(false),
            requests: Mutex::default(),
            running: Mutex::default(),
            directory: tempfile::Builder::new()
                .prefix("bgx-moss-")
                .tempdir()
                .map_err(|_| "cannot create private media directory")?,
        }))
    }
    async fn initialize(&self) -> Result<(), &'static str> {
        tokio::time::timeout(Duration::from_secs(590), self.engine.warmup())
            .await
            .map_err(|_| "model warmup timed out")??;
        self.ready.store(true, Ordering::Release);
        Ok(())
    }
    fn authorize(&self, headers: &HeaderMap, key: &str) -> Result<(), Error> {
        let allowed = |name: &str, expected: &str| {
            let mut values = headers.get_all(name).iter();
            values
                .next()
                .is_some_and(|v| bool::from(v.as_bytes().ct_eq(expected.as_bytes())))
                && values.next().is_none()
        };
        if key.is_empty()
            || key.len() % 2 != 0
            || !key.bytes().all(|c| matches!(c,b'0'..=b'9'|b'a'..=b'f'))
            || !allowed("x-bgx-instance", &self.instance)
            || !allowed("x-bgx-model", self.engine.model.id())
        {
            return Err((StatusCode::FORBIDDEN, "invalid speech session"));
        }
        if !self.ready.load(Ordering::Acquire) {
            return Err((StatusCode::SERVICE_UNAVAILABLE, "model loading"));
        }
        Ok(())
    }
}

fn mime(headers: &HeaderMap) -> &str {
    headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(';').next())
        .unwrap_or("")
        .trim()
}

async fn health(State(session): State<Arc<Session>>) -> Json<Value> {
    let ready = session.ready.load(Ordering::Acquire);
    Json(
        json!({"status":if ready {"ok"}else{"loading"},"modelLoaded":ready,
        "instanceId":session.instance,"modelId":session.engine.model.id()}),
    )
}

async fn upload(
    State(session): State<Arc<Session>>,
    Path((key, slot)): Path<(String, String)>,
    headers: HeaderMap,
    mut body: Body,
) -> Result<Json<Value>, Error> {
    session.authorize(&headers, &key)?;
    if slot != "speaker" || !matches!(mime(&headers), "audio/wav" | "audio/x-wav" | "audio/wave") {
        return Err(INVALID);
    }
    {
        let state = session.requests.lock().await;
        if state.consumed.contains(&key) || state.pending.contains_key(&key) {
            return Err(CONFLICT);
        }
    }
    let (file, path) = tempfile::Builder::new()
        .suffix(".wav")
        .tempfile_in(session.directory.path())
        .map_err(|_| IO)?
        .into_parts();
    let mut file = tokio::fs::File::from_std(file);
    while let Some(frame) = body.frame().await {
        if let Ok(bytes) = frame.map_err(|_| INVALID)?.into_data() {
            file.write_all(&bytes).await.map_err(|_| IO)?;
        }
    }
    file.flush().await.map_err(|_| IO)?;
    drop(file);
    validate_reference(&path).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let mut state = session.requests.lock().await;
    if state.consumed.contains(&key) || state.pending.contains_key(&key) {
        return Err(CONFLICT);
    }
    state.pending.insert(key, (path, Instant::now()));
    Ok(Json(json!({"accepted":true})))
}

async fn synthesize(
    State(session): State<Arc<Session>>,
    Path(key): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> Result<impl IntoResponse, Error> {
    session.authorize(&headers, &key)?;
    let speaker = session.requests.lock().await.take(key)?;
    if mime(&headers) != "application/json" {
        return Err(INVALID);
    }
    let bytes = axum::body::to_bytes(body, 8 * 1024 * 1024)
        .await
        .map_err(|_| INVALID)?;
    let request: Value = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    let _guard = session.running.lock().await;
    let payload = session
        .engine
        .model
        .payload(&request, speaker.as_deref())
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let wav = session
        .engine
        .speak(&payload)
        .await
        .map_err(|e| (StatusCode::BAD_GATEWAY, e))?;
    Ok(([("Content-Type", "audio/wav")], wav))
}

fn routes(session: Arc<Session>) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/v1/audio/speech/:key/:slot", post(upload))
        .route("/v1/audio/speech/:key", post(synthesize))
        .with_state(session)
}

async fn run() -> Result<(), &'static str> {
    let field = |name| env::var(name).map_err(|_| "missing managed speech setting");
    let instance = field("BGX_MANAGED_INSTANCE_ID")?;
    if instance.is_empty() || !instance.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("invalid instance ID");
    }
    let model = Model::parse(&field("BGX_TTS_MODEL_ID")?)?;
    let port = field("BGX_TTS_SIDECAR_PORT")?
        .parse::<u16>()
        .ok()
        .filter(|p| *p > 0)
        .ok_or("invalid managed port")?;
    let store = env::var_os("BGX_TTS_STORE_ROOT")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or("invalid model store")?;
    let exe = env::current_exe().map_err(|_| "cannot resolve session executable")?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .await
        .map_err(|_| "managed port unavailable")?;
    let (engine, mut child) = Engine::launch(
        model,
        exe.parent().ok_or("runtime directory missing")?,
        &store,
    )?;
    #[cfg(windows)]
    let _job = runtime::session_job(&child)?;
    let session = Session::new(instance, engine)?;
    let manage = async {
        session.initialize().await?;
        loop {
            tokio::time::sleep(Duration::from_secs(20)).await;
            session.requests.lock().await.expire(Instant::now());
        }
    };
    tokio::select! {
        _=child.wait()=>Err("native server exited"),
        result=manage=>result,
        result=axum::serve(listener,routes(session.clone()))=>result.map_err(|_|"speech session exited"),
    }
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> std::process::ExitCode {
    match run().await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("MOSS: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
