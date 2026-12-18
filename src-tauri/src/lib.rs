//! Knife desktop shell. All server management lives in `knife-core`; this crate
//! only exposes it to the web front end and forwards events.

mod commands;
mod tray;

use knife_core::Knife;
use std::sync::Arc;
use tauri::{Emitter, Manager};

pub struct AppState {
    pub knife: Arc<Knife>,
}

fn init_logging(dir: &std::path::Path) -> Option<tracing_appender::non_blocking::WorkerGuard> {
    use tracing_subscriber::{fmt, prelude::*, EnvFilter};
    std::fs::create_dir_all(dir).ok()?;
    let appender = tracing_appender::rolling::daily(dir, "knife.log");
    let (writer, guard) = tracing_appender::non_blocking(appender);
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,knife_core=info"));
    tracing_subscriber::registry()
        .with(filter)
        .with(fmt::layer().with_writer(writer).with_ansi(false))
        .with(fmt::layer().with_writer(std::io::stderr))
        .try_init()
        .ok()?;
    Some(guard)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
/// A `portable` file next to the executable switches Knife to portable mode:
/// all data (settings, servers, Java, logs) lives in a `data` folder beside it.
pub fn portable_data_dir() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    dir.join("portable").is_file().then(|| dir.join("data"))
}

pub fn run() {
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| tray::show_main(app)))
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init());

    builder
        .setup(|app| {
            let data_dir = match portable_data_dir() {
                Some(dir) => dir,
                None => app.path().app_data_dir()?,
            };
            let guard = init_logging(&data_dir.join("logs"));
            // Keep the log writer alive for the app's lifetime.
            app.manage(LogGuard(std::sync::Mutex::new(guard)));
            tracing::info!("Knife {} starting, data in {}", env!("CARGO_PKG_VERSION"), data_dir.display());
            let knife = Knife::open(&data_dir).map_err(|e| Box::<dyn std::error::Error>::from(e.to_string()))?;
            app.manage(AppState { knife: knife.clone() });

            // Forward core events to the UI.
            let handle = app.handle().clone();
            let mut rx = knife.events().subscribe();
            tauri::async_runtime::spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(event) => {
                            let _ = handle.emit("knife://event", &event);
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                            tracing::warn!("UI event stream lagged by {n} events");
                            let _ = handle.emit("knife://resync", ());
                        }
                        Err(_) => break,
                    }
                }
            });
            let k = knife.clone();
            tauri::async_runtime::spawn(async move { k.start_background() });

            // A missing tray (some Linux desktops) only disables close-to-tray.
            if let Err(e) = tray::create(app.handle()) {
                tracing::warn!("could not create the tray icon: {e}");
            }

            #[cfg(target_os = "macos")]
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.set_title("");
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<AppState>();
                if state.knife.settings().close_to_tray && tray::available(window.app_handle()) {
                    // Hide instead of quitting; servers keep running and the
                    // tray brings the window back.
                    api.prevent_close();
                    let _ = window.hide();
                } else if state.knife.any_running() {
                    // Never terminate running servers silently: ask the UI first.
                    api.prevent_close();
                    let _ = window.emit("knife://close-requested", ());
                }
            }
        })
        .invoke_handler(commands::handler())
        .build(tauri::generate_context!())
        .expect("error while building Knife")
        .run(|app, event| {
            // Clicking the Dock icon brings back a window hidden to the tray.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = &event {
                tray::show_main(app);
            }
            if let tauri::RunEvent::ExitRequested { api, code, .. } = &event {
                // Exits requested by the OS/session end while servers run: stop them first.
                let state = app.state::<AppState>();
                if code.is_none() && state.knife.any_running() {
                    api.prevent_exit();
                    let knife = state.knife.clone();
                    let handle = app.clone();
                    tauri::async_runtime::spawn(async move {
                        knife.stop_all().await;
                        handle.exit(0);
                    });
                }
            }
        });
}

struct LogGuard(#[allow(dead_code)] std::sync::Mutex<Option<tracing_appender::non_blocking::WorkerGuard>>);
