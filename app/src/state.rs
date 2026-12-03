//! Managed app state shared by commands, the tray and window events.

use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use baseline_server::oauth::OAuthWaiters;
use baseline_server::RunningServer;
use baseline_service::scheduler::Command;
use baseline_service::Runtime;
use tokio::sync::mpsc;

pub struct AppState {
    pub rt: Arc<Runtime>,
    pub waiters: OAuthWaiters,
    pub hae_token: Arc<RwLock<String>>,
    pub hae_port: u16,
    /// False if the OAuth/HAE listeners could not bind (port in use); shown in Connections.
    pub server_ok: bool,
    pub sched: mpsc::Sender<Command>,
    pub data_dir: PathBuf,
    pub log_dir: PathBuf,
    /// Keeps the listeners alive for the life of the app.
    pub _server: Option<RunningServer>,
}
