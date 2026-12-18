//! The tray icon: brings the window back, lists the servers that are running,
//! and quits through the same flow as closing the window.

use crate::AppState;
use knife_core::{instance::Status, Event};
use tauri::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Wry};

pub const TRAY_ID: &str = "main";

/// Show, unminimize and focus the main window.
pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// Whether there is a tray icon to bring a hidden window back from.
pub fn available(app: &AppHandle) -> bool {
    app.tray_by_id(TRAY_ID).is_some()
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let servers = active_servers(app);
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip(tooltip(&servers))
        .menu(&build_menu(app, &servers)?)
        .show_menu_on_left_click(false)
        .on_menu_event(on_menu_event)
        .on_tray_icon_event(on_tray_event);
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;

    // Keep the server list current. Rebuilding only when the list changes
    // keeps stats and console events from churning the menu.
    let handle = app.clone();
    let mut rx = app.state::<AppState>().knife.events().subscribe();
    tauri::async_runtime::spawn(async move {
        let mut last = servers;
        loop {
            match rx.recv().await {
                Ok(Event::Runtime(_) | Event::ServerUpdated(_) | Event::ServerRemoved { .. })
                | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Ok(_) => continue,
                Err(_) => break,
            }
            let now = active_servers(&handle);
            if now == last {
                continue;
            }
            last = now.clone();
            let h = handle.clone();
            let _ = handle.run_on_main_thread(move || {
                if let Some(tray) = h.tray_by_id(TRAY_ID) {
                    refresh(&h, &tray, &now);
                }
            });
        }
    });
    Ok(())
}

fn refresh(app: &AppHandle, tray: &TrayIcon, servers: &[(String, String)]) {
    match build_menu(app, servers) {
        Ok(menu) => {
            let _ = tray.set_menu(Some(menu));
        }
        Err(e) => tracing::warn!("could not rebuild the tray menu: {e}"),
    }
    let _ = tray.set_tooltip(Some(tooltip(servers)));
}

/// Servers that are starting, running or stopping, as (id, menu label).
fn active_servers(app: &AppHandle) -> Vec<(String, String)> {
    let knife = &app.state::<AppState>().knife;
    let servers = knife.servers();
    knife
        .runtimes()
        .into_iter()
        .filter(|r| r.status.is_active())
        .filter_map(|r| {
            let name = &servers.iter().find(|s| s.id == r.id)?.name;
            let state = match r.status {
                Status::Starting => "starting",
                Status::Stopping => "stopping",
                _ => "running",
            };
            Some((r.id.to_string(), format!("{name} ({state})")))
        })
        .collect()
}

fn tooltip(servers: &[(String, String)]) -> String {
    match servers.len() {
        0 => "Knife".into(),
        1 => "Knife - 1 server running".into(),
        n => format!("Knife - {n} servers running"),
    }
}

/// Windows menus treat `&` as a mnemonic marker.
fn menu_text(s: &str) -> String {
    if cfg!(windows) {
        s.replace('&', "&&")
    } else {
        s.to_string()
    }
}

fn build_menu(app: &AppHandle, servers: &[(String, String)]) -> tauri::Result<Menu<Wry>> {
    let menu = Menu::new(app)?;
    menu.append(&MenuItem::with_id(app, "show", "Show Knife", true, None::<&str>)?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    if servers.is_empty() {
        menu.append(&MenuItem::with_id(app, "none", "No servers running", false, None::<&str>)?)?;
    }
    for (id, label) in servers {
        menu.append(&MenuItem::with_id(app, format!("server:{id}"), menu_text(label), true, None::<&str>)?)?;
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&MenuItem::with_id(app, "quit", "Quit Knife", true, None::<&str>)?)?;
    Ok(menu)
}

fn on_menu_event(app: &AppHandle, event: MenuEvent) {
    match event.id().as_ref() {
        "show" => show_main(app),
        "quit" => quit(app),
        id => {
            if let Some(server) = id.strip_prefix("server:") {
                show_main(app);
                let _ = app.emit("knife://select-server", server);
            }
        }
    }
}

fn on_tray_event(tray: &TrayIcon, event: TrayIconEvent) {
    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
        show_main(tray.app_handle());
    }
}

/// Quit as the close button does without the tray: running servers are never
/// stopped without asking, so bring the window back and let the UI confirm.
fn quit(app: &AppHandle) {
    if app.state::<AppState>().knife.any_running() {
        show_main(app);
        let _ = app.emit("knife://close-requested", ());
    } else {
        app.exit(0);
    }
}
