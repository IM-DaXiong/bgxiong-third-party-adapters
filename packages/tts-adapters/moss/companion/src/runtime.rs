use crate::model::Model;
use reqwest::Client;
use serde_json::{json, Value};
use std::{
    net::{Ipv4Addr, TcpListener},
    path::Path,
    process::Stdio,
    time::Duration,
};
use tokio::process::{Child, Command};

/// Place the native server under this session's lifetime even on abrupt
/// desktop shutdown. Children inherit the job, but not its last handle.
#[cfg(windows)]
pub fn session_job(child: &Child) -> Result<std::os::windows::io::OwnedHandle, &'static str> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::JobObjects::*;
    let process = child
        .raw_handle()
        .ok_or("native server handle unavailable")?;
    // SAFETY: null parameters create an anonymous, non-inheritable job handle.
    // The handle is moved to OwnedHandle exactly once, then borrowed until exit.
    unsafe {
        let raw = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if raw.is_null() {
            return Err("cannot create managed process job");
        }
        let job = OwnedHandle::from_raw_handle(raw);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of_val(&limits) as u32,
        ) == 0
            || AssignProcessToJobObject(job.as_raw_handle(), process) == 0
        {
            return Err("cannot bind managed process job");
        }
        Ok(job)
    }
}

#[derive(Clone)]
pub struct Engine {
    pub model: Model,
    client: Client,
    origin: String,
}

impl Engine {
    pub fn new(model: Model, port: u16) -> Result<Self, &'static str> {
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(590))
            .build()
            .map_err(|_| "HTTP client unavailable")?;
        Ok(Self {
            model,
            client,
            origin: format!("http://127.0.0.1:{port}"),
        })
    }
    pub fn launch(
        model: Model,
        location: &Path,
        store: &Path,
    ) -> Result<(Self, Child), &'static str> {
        let root = store
            .canonicalize()
            .map_err(|_| "model store unavailable")?;
        let path = root
            .join(format!("{}.gguf", model.id()))
            .canonicalize()
            .map_err(|_| "selected model is not installed")?;
        if path != root.join(format!("{}.gguf", model.id()))
            || !path.is_file()
            || path.metadata().map_or(true, |m| m.len() == 0)
        {
            return Err("invalid model location");
        }
        // No shell, search path, model manager, extra backend or user-supplied arguments.
        let server = location.join("audiocpp_server.exe");
        if !server.is_file() {
            return Err("native runtime not installed");
        }
        let socket =
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|_| "no private server port")?;
        let port = socket
            .local_addr()
            .map_err(|_| "invalid server address")?
            .port();
        let engine = Self::new(model, port)?;
        let mut command = Command::new(server);
        command
            .current_dir(location)
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .env_clear();
        for key in ["SystemRoot", "WINDIR", "TEMP", "TMP"] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        command
            .args([
                "--no-ui",
                "--backend",
                "cpu",
                "--host",
                "127.0.0.1",
                "--port",
                &port.to_string(),
                "--task",
                "tts",
                "--mode",
                "offline",
                "--model-id",
                model.id(),
                "--family",
                model.id(),
                "--model",
            ])
            .arg(path)
            .args([
                "--max-loaded-models",
                "1",
                "--idle-unload-ms",
                "0",
                "--session-option",
                &format!("{}.weight_type=native", model.id()),
            ]);
        #[cfg(windows)]
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        drop(socket);
        let child = command
            .spawn()
            .map_err(|_| "cannot start native speech server")?;
        Ok((engine, child))
    }
    async fn registered(&self, loaded: bool) -> bool {
        let Ok(response) = self
            .client
            .get(format!("{}/v1/models", self.origin))
            .timeout(Duration::from_secs(3))
            .send()
            .await
        else {
            return false;
        };
        if !response.status().is_success() {
            return false;
        }
        let Ok(body) = response.json::<Value>().await else {
            return false;
        };
        body["data"].as_array().is_some_and(|rows| {
            rows.len() == 1
                && rows.iter().any(|row| {
                    row["id"] == self.model.id()
                        && row["family"] == self.model.id()
                        && row["configured"] == true
                        && (!loaded || row["loaded"] == true)
                })
        })
    }

    pub async fn warmup(&self) -> Result<(), &'static str> {
        while !self.registered(false).await {
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        // A successful /health or registry entry alone never grants readiness.
        let body = self.model.payload(
            &json!({"schemaVersion":1,"mode":"plain","text":"你好。"}),
            None,
        )?;
        self.speak(&body).await?;
        if !self.registered(true).await {
            return Err("selected model did not load");
        }
        Ok(())
    }

    pub async fn speak(&self, payload: &Value) -> Result<Vec<u8>, &'static str> {
        let response = self
            .client
            .post(format!("{}/v1/audio/speech", self.origin))
            .json(payload)
            .send()
            .await
            .map_err(|_| "speech transport failed")?;
        if !response.status().is_success()
            || !response
                .headers()
                .get("content-type")
                .and_then(|h| h.to_str().ok())
                .is_some_and(|m| m.split(';').next() == Some("audio/wav"))
        {
            return Err("native inference rejected");
        }
        let wav = response.bytes().await.map_err(|_| "incomplete response")?;
        self.model.verify(&wav)?;
        Ok(wav.to_vec())
    }
}
