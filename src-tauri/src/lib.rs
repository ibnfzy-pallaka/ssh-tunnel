mod launch_agent;
mod models;
mod port_recommender;
mod ssh_agent;
mod ssh_config;
mod state_store;
mod tunnel_manager;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Serialize;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, State, WindowEvent};

use models::{
    ConfigDiffPreview, ConfigSnapshot, HostDashboardItem, HostMetadata, PortOwnerInfo,
    PortRecommendation, SaveHostPayload, SshHostEntry, SshKeyInfo, TunnelRuntime, TunnelStatusKind,
};
use tunnel_manager::TunnelManager;

const TRAY_ID: &str = "main-tray";

pub struct AppState {
    pub tunnel_manager: TunnelManager,
    pub ssh_dir: PathBuf,
    pub config_path: PathBuf,
    pub state_path: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardPayload {
    pub snapshot: ConfigSnapshot,
    pub items: Vec<HostDashboardItem>,
    pub ssh_keys: Vec<String>,
    pub ssh_key_infos: Vec<SshKeyInfo>,
    pub launch_at_login: bool,
}

fn default_ssh_dir() -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".ssh")
}

fn build_dashboard_payload(state: &AppState) -> Result<DashboardPayload, String> {
    let snapshot = ssh_config::load_config_snapshot(&state.config_path)?;
    let metadata_map = state_store::load_all(&state.state_path)?;
    let runtime_map = state.tunnel_manager.poll_all(&snapshot.hosts);
    let ssh_keys = ssh_config::list_ssh_keys(&state.ssh_dir);
    let ssh_key_infos = ssh_agent::list_ssh_keys_with_status(&state.ssh_dir);
    let launch_at_login = launch_agent::is_launch_at_login_enabled();

    let items = snapshot
        .hosts
        .iter()
        .cloned()
        .map(|entry| {
            let metadata = metadata_map.get(&entry.host).cloned().unwrap_or_default();
            let runtime = runtime_map
                .get(&entry.host)
                .cloned()
                .unwrap_or_else(|| TunnelRuntime::disconnected(&entry.host));
            HostDashboardItem {
                entry,
                metadata,
                runtime,
            }
        })
        .collect();

    Ok(DashboardPayload {
        snapshot,
        items,
        ssh_keys,
        ssh_key_infos,
        launch_at_login,
    })
}

fn collect_used_ports(hosts: &[SshHostEntry]) -> Vec<u16> {
    let mut ports = Vec::new();
    for h in hosts {
        for fwd in &h.forwards {
            if !ports.contains(&fwd.local_port) {
                ports.push(fwd.local_port);
            }
        }
    }
    ports
}

fn build_tray_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let state = app.state::<AppState>();
    let show_item = MenuItem::with_id(app, "show", "Open SSH Tunnel", true, None::<&str>)?;
    let disconnect_all_item =
        MenuItem::with_id(app, "disconnect_all", "Disconnect All Tunnels", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;

    let mut favorite_items: Vec<MenuItem<tauri::Wry>> = Vec::new();
    if let (Ok(snapshot), Ok(meta_map)) = (
        ssh_config::load_config_snapshot(&state.config_path),
        state_store::load_all(&state.state_path),
    ) {
        let runtimes = state.tunnel_manager.poll_all(&snapshot.hosts);
        for entry in snapshot.hosts.iter().filter(|e| !e.is_wildcard) {
            let is_fav = meta_map.get(&entry.host).is_some_and(|m| m.favorite);
            if !is_fav {
                continue;
            }
            let status = runtimes
                .get(&entry.host)
                .map(|r| &r.status)
                .unwrap_or(&TunnelStatusKind::Disconnected);
            let marker = match status {
                TunnelStatusKind::Connected => "●",
                TunnelStatusKind::Connecting => "◐",
                TunnelStatusKind::Error => "✕",
                TunnelStatusKind::Disconnected => "○",
            };
            let label = meta_map
                .get(&entry.host)
                .and_then(|m| m.alias.as_deref())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&entry.host);
            let item_id = format!("toggle:{}", entry.host);
            let item = MenuItem::with_id(
                app,
                item_id,
                format!("{} {}", marker, label),
                true,
                None::<&str>,
            )?;
            favorite_items.push(item);
            if favorite_items.len() >= 8 {
                break;
            }
        }
    }

    let menu = Menu::new(app)?;
    menu.append(&show_item)?;
    if !favorite_items.is_empty() {
        menu.append(&PredefinedMenuItem::separator(app)?)?;
        for fav in &favorite_items {
            menu.append(fav)?;
        }
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&disconnect_all_item)?;
    menu.append(&quit_item)?;
    Ok(menu)
}

fn refresh_tray_menu(app: &AppHandle) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        if let Ok(menu) = build_tray_menu(app) {
            let _ = tray.set_menu(Some(menu));
        }
    }
}

#[tauri::command]
fn get_dashboard(state: State<AppState>) -> Result<DashboardPayload, String> {
    build_dashboard_payload(&state)
}

#[tauri::command]
fn save_host(
    payload: SaveHostPayload,
    app: AppHandle,
    state: State<AppState>,
) -> Result<DashboardPayload, String> {
    let original = payload.original_host.as_deref();
    let expected_hash = payload.expected_hash.as_deref();

    ssh_config::upsert_host(&state.config_path, original, expected_hash, &payload.entry)?;

    if let Some(orig) = original {
        if orig != payload.entry.host {
            state_store::rename_metadata(&state.state_path, orig, &payload.entry.host)?;
        }
    }
    let auto_reconnect = payload.metadata.auto_reconnect;
    state_store::upsert_metadata(&state.state_path, &payload.entry.host, payload.metadata)?;
    state
        .tunnel_manager
        .set_auto_reconnect(&payload.entry.host, auto_reconnect);

    refresh_tray_menu(&app);
    build_dashboard_payload(&state)
}

#[tauri::command]
fn preview_host_diff(
    original_host: Option<String>,
    entry: SshHostEntry,
    state: State<AppState>,
) -> Result<ConfigDiffPreview, String> {
    ssh_config::preview_upsert_diff(&state.config_path, original_host.as_deref(), &entry)
}

#[tauri::command]
fn delete_host(
    host: String,
    expected_hash: Option<String>,
    app: AppHandle,
    state: State<AppState>,
) -> Result<DashboardPayload, String> {
    let _ = state.tunnel_manager.stop_tunnel(&host);
    ssh_config::delete_host(&state.config_path, &host, expected_hash.as_deref())?;
    state_store::delete_metadata(&state.state_path, &host)?;
    refresh_tray_menu(&app);
    build_dashboard_payload(&state)
}

#[tauri::command]
fn restore_backup(
    backup_name: String,
    app: AppHandle,
    state: State<AppState>,
) -> Result<DashboardPayload, String> {
    state.tunnel_manager.stop_all();
    ssh_config::restore_backup(&state.config_path, &backup_name)?;
    refresh_tray_menu(&app);
    build_dashboard_payload(&state)
}

#[tauri::command]
fn update_metadata(
    host: String,
    metadata: HostMetadata,
    app: AppHandle,
    state: State<AppState>,
) -> Result<DashboardPayload, String> {
    let auto_reconnect = metadata.auto_reconnect;
    state_store::upsert_metadata(&state.state_path, &host, metadata)?;
    state
        .tunnel_manager
        .set_auto_reconnect(&host, auto_reconnect);
    refresh_tray_menu(&app);
    build_dashboard_payload(&state)
}

#[tauri::command]
fn start_tunnel(
    host: String,
    app: AppHandle,
    state: State<AppState>,
) -> Result<TunnelRuntime, String> {
    let snapshot = ssh_config::load_config_snapshot(&state.config_path)?;
    let entry = snapshot
        .hosts
        .iter()
        .find(|h| h.host == host)
        .ok_or_else(|| format!("Host '{}' not found in ~/.ssh/config", host))?;

    let metadata_map = state_store::load_all(&state.state_path).unwrap_or_default();
    let auto_reconnect = metadata_map
        .get(&host)
        .map(|m| m.auto_reconnect)
        .unwrap_or(false);

    let res = state.tunnel_manager.start_tunnel(entry, auto_reconnect);
    refresh_tray_menu(&app);
    res
}

#[tauri::command]
fn stop_tunnel(
    host: String,
    app: AppHandle,
    state: State<AppState>,
) -> Result<TunnelRuntime, String> {
    let res = state.tunnel_manager.stop_tunnel(&host);
    refresh_tray_menu(&app);
    res
}

#[tauri::command]
fn stop_all_tunnels(app: AppHandle, state: State<AppState>) -> Result<(), String> {
    state.tunnel_manager.stop_all();
    refresh_tray_menu(&app);
    Ok(())
}

#[tauri::command]
fn connect_group(
    group: String,
    app: AppHandle,
    state: State<AppState>,
) -> Result<HashMap<String, TunnelRuntime>, String> {
    let snapshot = ssh_config::load_config_snapshot(&state.config_path)?;
    let metadata_map = state_store::load_all(&state.state_path)?;
    let current = state.tunnel_manager.poll_all(&snapshot.hosts);

    for entry in &snapshot.hosts {
        if entry.is_wildcard {
            continue;
        }
        let meta = metadata_map.get(&entry.host);
        let in_group = meta
            .and_then(|m| m.group.as_deref())
            .is_some_and(|g| g.trim() == group.trim());
        if !in_group {
            continue;
        }
        let is_active = current.get(&entry.host).is_some_and(|r| {
            matches!(
                r.status,
                TunnelStatusKind::Connecting | TunnelStatusKind::Connected
            )
        });
        if !is_active {
            let auto_reconnect = meta.map(|m| m.auto_reconnect).unwrap_or(false);
            let _ = state.tunnel_manager.start_tunnel(entry, auto_reconnect);
        }
    }

    refresh_tray_menu(&app);
    Ok(state.tunnel_manager.poll_all(&snapshot.hosts))
}

#[tauri::command]
fn disconnect_group(
    group: String,
    app: AppHandle,
    state: State<AppState>,
) -> Result<HashMap<String, TunnelRuntime>, String> {
    let snapshot = ssh_config::load_config_snapshot(&state.config_path)?;
    let metadata_map = state_store::load_all(&state.state_path)?;

    for entry in &snapshot.hosts {
        let in_group = metadata_map
            .get(&entry.host)
            .and_then(|m| m.group.as_deref())
            .is_some_and(|g| g.trim() == group.trim());
        if in_group {
            let _ = state.tunnel_manager.stop_tunnel(&entry.host);
        }
    }

    refresh_tray_menu(&app);
    Ok(state.tunnel_manager.poll_all(&snapshot.hosts))
}

#[tauri::command]
fn poll_tunnels(state: State<AppState>) -> Result<HashMap<String, TunnelRuntime>, String> {
    let snapshot = ssh_config::load_config_snapshot(&state.config_path)?;
    Ok(state.tunnel_manager.poll_all(&snapshot.hosts))
}

#[tauri::command]
fn recommend_ports(
    preset: Option<String>,
    count: Option<usize>,
    state: State<AppState>,
) -> Result<Vec<PortRecommendation>, String> {
    let snapshot = ssh_config::load_config_snapshot(&state.config_path)?;
    let used_ports = collect_used_ports(&snapshot.hosts);
    Ok(port_recommender::recommend_ports(
        preset.as_deref(),
        &used_ports,
        count.unwrap_or(6),
    ))
}

#[tauri::command]
fn check_port_available(port: u16) -> bool {
    port_recommender::is_port_available(port)
}

#[tauri::command]
fn inspect_port_owner(port: u16) -> Option<PortOwnerInfo> {
    port_recommender::inspect_port_owner(port)
}

#[tauri::command]
fn add_ssh_key_to_agent(
    key_path: String,
    state: State<AppState>,
) -> Result<Vec<SshKeyInfo>, String> {
    ssh_agent::add_ssh_key(Path::new(&key_path))?;
    Ok(ssh_agent::list_ssh_keys_with_status(&state.ssh_dir))
}

#[tauri::command]
fn get_launch_at_login() -> bool {
    launch_agent::is_launch_at_login_enabled()
}

#[tauri::command]
fn set_launch_at_login(enabled: bool) -> Result<bool, String> {
    launch_agent::set_launch_at_login(enabled)
}

#[tauri::command]
fn submit_auth_prompt(
    prompt_id: String,
    secret: Option<String>,
    state: State<AppState>,
) -> Result<(), String> {
    state.tunnel_manager.submit_auth_prompt(&prompt_id, secret)
}

pub fn try_handle_askpass_cli() -> Option<i32> {
    tunnel_manager::try_handle_askpass_cli()
}

fn setup_tray(app: &tauri::App) -> tauri::Result<()> {
    let menu = build_tray_menu(app.handle())?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip("SSH Tunnel Manager")
        .on_menu_event(|app, event| {
            let id = event.id.as_ref();
            if id == "show" {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            } else if id == "disconnect_all" {
                let state = app.state::<AppState>();
                state.tunnel_manager.stop_all();
                refresh_tray_menu(app);
            } else if id == "quit" {
                let state = app.state::<AppState>();
                state.tunnel_manager.stop_all();
                app.exit(0);
            } else if let Some(host) = id.strip_prefix("toggle:") {
                let state = app.state::<AppState>();
                if let Ok(snapshot) = ssh_config::load_config_snapshot(&state.config_path) {
                    if let Some(entry) = snapshot.hosts.iter().find(|h| h.host == host) {
                        let status = state.tunnel_manager.poll_status(host, Some(entry)).status;
                        if matches!(
                            status,
                            TunnelStatusKind::Connected | TunnelStatusKind::Connecting
                        ) {
                            let _ = state.tunnel_manager.stop_tunnel(host);
                        } else {
                            let auto_reconnect = state_store::load_all(&state.state_path)
                                .ok()
                                .and_then(|m| m.get(host).map(|x| x.auto_reconnect))
                                .unwrap_or(false);
                            let _ = state.tunnel_manager.start_tunnel(entry, auto_reconnect);
                        }
                        refresh_tray_menu(app);
                    }
                }
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    builder.build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let ssh_dir = default_ssh_dir();
            let config_path = ssh_dir.join("config");
            let state_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| ssh_dir.join(".ssh-tunnel"));
            let state_path = state_dir.join("state.json");

            app.manage(AppState {
                tunnel_manager: TunnelManager::new(),
                ssh_dir,
                config_path,
                state_path,
            });

            setup_tray(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let _ = window.hide();
                api.prevent_close();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_dashboard,
            save_host,
            preview_host_diff,
            delete_host,
            restore_backup,
            update_metadata,
            start_tunnel,
            stop_tunnel,
            stop_all_tunnels,
            connect_group,
            disconnect_group,
            poll_tunnels,
            recommend_ports,
            check_port_available,
            inspect_port_owner,
            add_ssh_key_to_agent,
            get_launch_at_login,
            set_launch_at_login,
            submit_auth_prompt,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
