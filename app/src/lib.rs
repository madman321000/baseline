//! Tauri shell for Baseline: opens the DB, starts the local server (OAuth callback + HAE receiver) and
//! the sync scheduler, and exposes typed commands to the UI. Closing the window hides it; the tray keeps
//! the receiver alive.

pub mod commands;
pub mod keychain;
pub mod state;

use std::path::PathBuf;
use std::sync::{Arc, OnceLock, RwLock};

use anyhow::Context;
use baseline_server::oauth::OAuthWaiters;
use baseline_server::{ServerEvent, ServerState};
use baseline_service::scheduler::{self, Changed, Command};
use baseline_service::{Endpoints, Runtime};
use baseline_store::Store;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, WindowEvent};
use tokio::sync::mpsc;

use crate::state::AppState;

/// Event the UI listens to; payload `"status"` or `"data"`.
pub const CHANGED_EVENT: &str = "baseline://changed";

pub fn emit_changed(app: &AppHandle, what: &str) {
    if let Err(e) = app.emit(CHANGED_EVENT, what) {
        tracing::debug!("emit failed: {e}");
    }
}

pub fn set_autostart(app: &AppHandle, on: bool) {
    use tauri_plugin_autostart::ManagerExt;
    let al = app.autolaunch();
    let r = if on { al.enable() } else { al.disable() };
    if let Err(e) = r {
        tracing::warn!("launch at login: {e}");
    }
}

fn log_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Library/Logs/Baseline")
}

static LOG_GUARD: OnceLock<tracing_appender::non_blocking::WorkerGuard> = OnceLock::new();

fn init_tracing(dir: &std::path::Path) {
    use tracing_subscriber::prelude::*;
    let filter =
        tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
    let file = std::fs::create_dir_all(dir).ok().map(|_| {
        let (w, guard) =
            tracing_appender::non_blocking(tracing_appender::rolling::daily(dir, "baseline.log"));
        let _ = LOG_GUARD.set(guard);
        tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(w)
    });
    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer())
        .with(file)
        .try_init();
}

/// `BASELINE_DATA_DIR` if set (dev sandbox, tests), else the app data dir.
fn data_dir(app: &AppHandle) -> anyhow::Result<PathBuf> {
    let dir = match std::env::var_os("BASELINE_DATA_DIR") {
        Some(d) => PathBuf::from(d),
        None => app.path().app_data_dir().context("no app data dir")?,
    };
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    Ok(dir)
}

async fn init(app: AppHandle, data_dir: PathBuf, log_dir: PathBuf) -> anyhow::Result<AppState> {
    let store = Store::open(&data_dir.join("baseline.sqlite"))
        .await
        .context("opening the database")?;
    let rt = Arc::new(
        Runtime::new(
            store.clone(),
            Arc::new(keychain::Keychain),
            Endpoints::default(),
        )
        .await?,
    );
    let settings = rt.settings();
    let token = commands::initial_hae_token(&rt)?;
    let hae_token = Arc::new(RwLock::new(token));
    let waiters = OAuthWaiters::default();
    let (ev_tx, mut ev_rx) = mpsc::channel::<ServerEvent>(32);
    let server = match baseline_server::start(
        ServerState {
            store,
            hae_token: hae_token.clone(),
            events: ev_tx,
            oauth: waiters.clone(),
        },
        settings.oauth_port,
        settings.hae_port,
    )
    .await
    {
        Ok(s) => {
            tracing::info!(oauth = %s.oauth_addr, hae = %s.hae_addr, "server listening");
            Some(s)
        }
        Err(e) => {
            tracing::error!("local server failed to start: {e}");
            None
        }
    };

    let (sched_tx, sched_rx) = mpsc::channel::<Command>(8);
    let fwd = sched_tx.clone();
    tauri::async_runtime::spawn(async move {
        while let Some(ServerEvent::HaeIngested { window, .. }) = ev_rx.recv().await {
            let _ = fwd.send(Command::Ingested(window)).await;
        }
    });
    let handle = app.clone();
    let notify: Arc<dyn Fn(Changed) + Send + Sync> = Arc::new(move |c| {
        emit_changed(
            &handle,
            match c {
                Changed::Status => "status",
                Changed::Data => "data",
            },
        )
    });
    tauri::async_runtime::spawn(scheduler::run(rt.clone(), sched_rx, notify));

    Ok(AppState {
        rt,
        waiters,
        hae_token,
        hae_port: settings.hae_port,
        server_ok: server.is_some(),
        sched: sched_tx,
        data_dir,
        log_dir,
        _server: server,
    })
}

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn tray(app: &tauri::App) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open Baseline", true, None::<&str>)?;
    let sync = MenuItem::with_id(app, "sync", "Sync now", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Baseline", true, Some("CmdOrCtrl+Q"))?;
    let menu = Menu::with_items(app, &[&open, &sync, &quit])?;
    let mut b = TrayIconBuilder::with_id("main")
        .tooltip("Baseline")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            "open" => show_main(app),
            "sync" => {
                if let Some(st) = app.try_state::<AppState>() {
                    let _ = st.sched.try_send(Command::SyncNow);
                }
            }
            "quit" => app.exit(0),
            _ => {}
        });
    if let Some(icon) = app.default_window_icon() {
        b = b.icon(icon.clone());
    }
    b.build(app)?;
    Ok(())
}

pub fn run() {
    let logs = log_dir();
    init_tracing(&logs);
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .setup(move |app| {
            let dir = data_dir(app.handle())?;
            let state =
                tauri::async_runtime::block_on(init(app.handle().clone(), dir, logs.clone()))?;
            app.manage(state);
            tray(app)?;
            Ok(())
        })
        .on_window_event(|w, ev| match ev {
            WindowEvent::CloseRequested { api, .. } => {
                // Keep running in the tray so the HAE receiver stays up.
                let _ = w.hide();
                api.prevent_close();
            }
            WindowEvent::Focused(true) => {
                if let Some(st) = w.app_handle().try_state::<AppState>() {
                    let _ = st.sched.try_send(Command::SyncIfStale);
                }
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_info,
            commands::get_settings,
            commands::save_settings,
            commands::today_view,
            commands::training_load,
            commands::running,
            commands::strength,
            commands::recovery,
            commands::fuel,
            commands::weight_goal,
            commands::activities,
            commands::unlinked_records,
            commands::merge_activities,
            commands::unmerge_activity,
            commands::reset_activity,
            commands::connections,
            commands::set_client_secret,
            commands::connect,
            commands::cancel_connect,
            commands::disconnect,
            commands::sync_now,
            commands::repcount_status,
            commands::import_repcount_csv,
            commands::hae_info,
            commands::rotate_hae,
        ])
        .build(tauri::generate_context!());
    let app = match app {
        Ok(a) => a,
        Err(e) => {
            tracing::error!("failed to start: {e}");
            std::process::exit(1);
        }
    };
    app.run(|app, ev| {
        #[cfg(target_os = "macos")]
        if let tauri::RunEvent::Reopen { .. } = ev {
            show_main(app);
        }
        let _ = (app, &ev);
    });
}
