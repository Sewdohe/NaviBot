//! The web panel: an optional HTTP front end for [`Admin`], switched on and
//! configured from the TUI's Web view.

mod auth;
mod routes;

use crate::admin::Admin;
use crate::hub::LogHub;
use crate::types::LogLevel;
use auth::Auth;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinHandle;

pub const MIN_PASSWORD: usize = 8;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct WebConfig {
    pub enabled: bool,
    pub port: u16,
    /// false: only reachable from this machine. true: from the whole network.
    pub network: bool,
    /// Argon2 hash. The password itself is never stored.
    pub password_hash: String,
}

impl Default for WebConfig {
    fn default() -> Self {
        // 6284 spells NAVI on a phone keypad
        Self { enabled: false, port: 6284, network: false, password_hash: String::new() }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum WebStatus {
    Off,
    Running(String),
    Failed(String),
}

#[derive(Clone)]
pub struct Web(Arc<Inner>);

struct Inner {
    file: PathBuf,
    admin: Admin,
    hub: LogHub,
    config: Mutex<WebConfig>,
    status: Mutex<WebStatus>,
    server: tokio::sync::Mutex<Option<Server>>,
}

struct Server {
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

/// What every request handler gets.
#[derive(Clone)]
struct Shared {
    admin: Admin,
    hub: LogHub,
    auth: Arc<Auth>,
    stop: watch::Receiver<bool>,
}

impl Web {
    pub fn new(file: PathBuf, admin: Admin, hub: LogHub) -> Self {
        Self(Arc::new(Inner {
            config: Mutex::new(read_config(&file)),
            file,
            admin,
            hub,
            status: Mutex::new(WebStatus::Off),
            server: Default::default(),
        }))
    }

    pub fn config(&self) -> WebConfig {
        self.0.config.lock().unwrap().clone()
    }

    pub fn status(&self) -> WebStatus {
        self.0.status.lock().unwrap().clone()
    }

    /// Start with the saved settings, with NAVI_WEB_* variables taking priority.
    /// Those are for containers and are never written to web.json.
    pub async fn start_from_disk(&self) {
        let mut config = self.config();
        let var = |name| std::env::var(name).ok().filter(|v: &String| !v.is_empty());
        if let Some(port) = var("NAVI_WEB_PORT") {
            match port.parse() {
                Ok(port) => config.port = port,
                Err(_) => self.0.admin.log(LogLevel::Warn, "NAVI_WEB_PORT isn't a valid port, ignoring it"),
            }
        }
        if let Some(network) = var("NAVI_WEB_NETWORK") {
            config.network = network == "true" || network == "1";
        }
        if let Some(password) = var("NAVI_WEB_PASSWORD") {
            match hash(password).await {
                Ok(h) => {
                    config.password_hash = h;
                    config.enabled = true;
                }
                Err(e) => return self.fail(e),
            }
        }
        *self.0.config.lock().unwrap() = config.clone();
        self.restart(&config).await;
    }

    /// Save new settings from the TUI and restart the panel with them.
    pub async fn apply(&self, mut config: WebConfig, password: Option<String>) {
        if let Some(password) = password {
            match hash(password).await {
                Ok(h) => config.password_hash = h,
                Err(e) => return self.fail(e),
            }
        }
        if let Err(e) = write_config(&self.0.file, &config) {
            return self.fail(format!("couldn't save web.json: {}", e));
        }
        *self.0.config.lock().unwrap() = config.clone();
        self.restart(&config).await;
    }

    pub async fn stop(&self) {
        if let Some(mut server) = self.0.server.lock().await.take() {
            let _ = server.stop.send(true);
            // Give open requests a moment, then drop them so the port is free
            if tokio::time::timeout(Duration::from_secs(2), &mut server.task).await.is_err() {
                server.task.abort();
            }
        }
        *self.0.status.lock().unwrap() = WebStatus::Off;
    }

    fn fail(&self, error: String) {
        self.0.admin.log(LogLevel::Error, format!("Web panel: {}", error));
        *self.0.status.lock().unwrap() = WebStatus::Failed(error);
    }

    async fn restart(&self, config: &WebConfig) {
        self.stop().await;
        if !config.enabled {
            return;
        }
        if config.password_hash.is_empty() {
            return self.fail("set a password first".into());
        }
        let ip = if config.network { Ipv4Addr::UNSPECIFIED } else { Ipv4Addr::LOCALHOST };
        let listener = match tokio::net::TcpListener::bind(SocketAddr::from((ip, config.port))).await {
            Ok(l) => l,
            Err(e) => return self.fail(format!("couldn't open port {}: {}", config.port, e)),
        };

        let (stop, stopped) = watch::channel(false);
        let app = routes::router(Shared {
            admin: self.0.admin.clone(),
            hub: self.0.hub.clone(),
            auth: Arc::new(Auth::new(config.password_hash.clone())),
            stop: stopped.clone(),
        });
        let mut on_stop = stopped;
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = on_stop.wait_for(|stop| *stop).await;
                })
                .await;
        });
        *self.0.server.lock().await = Some(Server { stop, task });

        let host = if config.network { lan_ip() } else { "localhost".into() };
        let url = format!("http://{}:{}", host, config.port);
        self.0.admin.log(LogLevel::Info, format!("Web panel is up at {}", url));
        *self.0.status.lock().unwrap() = WebStatus::Running(url);
    }
}

async fn hash(password: String) -> Result<String, String> {
    if password.chars().count() < MIN_PASSWORD {
        return Err(format!("the password needs at least {} characters", MIN_PASSWORD));
    }
    tokio::task::spawn_blocking(move || auth::hash_password(&password))
        .await
        .map_err(|e| e.to_string())?
}

fn read_config(file: &Path) -> WebConfig {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn write_config(file: &Path, config: &WebConfig) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(file)?.write_all(serde_json::to_string_pretty(config)?.as_bytes())
}

/// The address other devices would use. Connecting a UDP socket only picks a
/// route; nothing is sent.
fn lan_ip() -> String {
    UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| {
            s.connect("192.0.2.1:9")?;
            s.local_addr()
        })
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|_| "<this machine's IP>".into())
}

#[cfg(test)]
mod tests;
