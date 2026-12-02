//! Tauri shell for Baseline.

pub mod keychain;

#[tauri::command]
fn app_version() -> String {
    baseline_core::version().to_string()
}

pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let result = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![app_version])
        .run(tauri::generate_context!());
    if let Err(e) = result {
        tracing::error!("tauri runtime error: {e}");
        std::process::exit(1);
    }
}
