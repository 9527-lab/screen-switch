use crate::{
    ddc::{Detection, InputProtocol, Profile, Reading},
    model::{platform, Config},
    platform::Platform,
    store::Store,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

type Mutex<T> = tokio::sync::Mutex<T>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Local,
    Peer,
}

pub struct AppState {
    pub platform: Arc<Platform>,
    pub store: Arc<Mutex<Store>>,
    pub side: Arc<Mutex<Side>>,
    pub shortcut: Arc<Mutex<String>>,
    pub shortcut_registered: Arc<AtomicBool>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SideChangedPayload {
    side: String,
}

fn side_name(side: Side) -> &'static str {
    match side {
        Side::Local => "local",
        Side::Peer => "peer",
    }
}

/// Show the Command+Tab style overlay and notify every webview about the new
/// active input. This is intentionally fire-and-forget: a failed overlay must
/// never make the actual DDC switch look like it failed.
fn notify_switch(app: &AppHandle, side: Side) {
    let payload = SideChangedPayload {
        side: side_name(side).to_string(),
    };

    if let Some(window) = app.get_webview_window("overlay") {
        // Keep the overlay floating above every other window without stealing
        // keyboard focus from the app the user is currently typing in.
        let _ = window.set_always_on_top(true);
        let _ = window.show();
        let _ = window.unminimize();
        // Emit after the native window is visible so the webview can play the
        // pop animation while it is actually on screen.
        let _ = app.emit("side-changed", payload);
    } else {
        eprintln!("[screenswitch] 找不到 overlay 窗口，无法显示切换动画");
        let _ = app.emit("side-changed", payload);
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StateSnapshot {
    pub platform: &'static str,
    pub available: bool,
    pub config: Config,
    pub autostart: bool,
    pub shortcut: String,
    pub shortcut_registered: bool,
    pub current_side: String,
    pub locale: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveRequest {
    pub config: Config,
    pub identity: Option<String>,
    pub name: Option<String>,
}

#[tauri::command]
pub async fn state(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<StateSnapshot, String> {
    let config = state.store.lock().await.value.config.clone();
    let shortcut = state.shortcut.lock().await.clone();
    let available = state.platform.available().await;
    let autostart = app
        .autolaunch()
        .is_enabled()
        .unwrap_or(false);
    let current_side = match *state.side.lock().await {
        Side::Local => "local",
        Side::Peer => "peer",
    }
    .to_string();
    Ok(StateSnapshot {
        platform: platform(),
        available,
        config,
        autostart,
        shortcut,
        shortcut_registered: state.shortcut_registered.load(Ordering::Acquire),
        current_side,
        locale: state.store.lock().await.value.locale.clone(),
    })
}

#[tauri::command]
pub async fn scan_displays(state: State<'_, AppState>) -> Result<Value, String> {
    state
        .platform
        .list()
        .await
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub async fn detect(
    display_id: String,
    identity: Option<String>,
    state: State<'_, AppState>,
) -> Result<Detection, String> {
    let mut readings = Vec::new();

    match state
        .platform
        .current_input_with_protocol(&display_id, InputProtocol::Standard)
        .await
    {
        Ok(current) => readings.push(Reading {
            protocol: InputProtocol::Standard,
            current_input: current,
            error: None,
        }),
        Err(e) => readings.push(Reading {
            protocol: InputProtocol::Standard,
            current_input: None,
            error: Some(format!("{e:#}")),
        }),
    }

    if platform() == "darwin" {
        match state
            .platform
            .current_input_with_protocol(&display_id, InputProtocol::InputAlt)
            .await
        {
            Ok(current) => readings.push(Reading {
                protocol: InputProtocol::InputAlt,
                current_input: current,
                error: None,
            }),
            Err(e) => readings.push(Reading {
                protocol: InputProtocol::InputAlt,
                current_input: None,
                error: Some(format!("{e:#}")),
            }),
        }
    }

    let saved_profile = match identity.as_deref() {
        Some(id) => state.store.lock().await.profile_for(id).cloned(),
        None => None,
    };

    Ok(Detection::new(
        display_id,
        identity,
        readings,
        saved_profile,
    ))
}

#[tauri::command]
pub async fn test_input(
    display_id: String,
    protocol: String,
    value: u16,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let protocol = parse_protocol(&protocol)?;
    state
        .platform
        .input_with_protocol(&display_id, value, protocol)
        .await
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub async fn save(
    app: AppHandle,
    state: State<'_, AppState>,
    request: SaveRequest,
) -> Result<(), String> {
    let config = request.config;
    config.validate().map_err(|e| format!("{e:#}"))?;

    {
        let mut store = state.store.lock().await;
        store.value.config = config.clone();

        if let Some(identity) = request.identity.as_deref() {
            let profile = Profile {
                identity: identity.to_string(),
                name: request.name.unwrap_or_default(),
                platform: platform().to_string(),
                protocol: config.input_protocol(),
                local_input: config.local_input.unwrap_or_default(),
                peer_input: config.peer_input.unwrap_or_default(),
            };
            store.upsert_profile(profile);
        }
        store.save().map_err(|e| format!("{e:#}"))?;
    }

    register_shortcut(&app, state.inner(), &config.shortcut).await?;

    // Reset the "which side am I on" guess to Local after a config change.
    *state.side.lock().await = Side::Local;

    Ok(())
}

#[tauri::command]
pub async fn switch(
    app: AppHandle,
    state: State<'_, AppState>,
    target: String,
    config: Option<Config>,
) -> Result<String, String> {
    let side = match target.as_str() {
        "local" => Side::Local,
        "peer" => Side::Peer,
        _ => return Err("未知切换目标".into()),
    };
    match config {
        Some(cfg) => apply_side_with_config(&app, state.inner(), side, cfg).await,
        None => apply_side(&app, state.inner(), side).await,
    }
}

#[tauri::command]
pub async fn toggle(app: AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    let next = match *state.side.lock().await {
        Side::Local => Side::Peer,
        Side::Peer => Side::Local,
    };
    apply_side(&app, state.inner(), next).await
}

#[tauri::command]
pub async fn set_theme(window: tauri::WebviewWindow, theme: String) -> Result<(), String> {
    let resolved: Option<tauri::Theme> = match theme.as_str() {
        "light" => Some(tauri::Theme::Light),
        "dark" => Some(tauri::Theme::Dark),
        _ => None,
    };
    window
        .set_theme(resolved)
        .map_err(|e| format!("{e:#}"))?;
    crate::desktop::apply_theme(&window, theme.as_str());
    Ok(())
}

#[tauri::command]
pub async fn set_autostart(
    app: AppHandle,
    enabled: bool,
) -> Result<bool, String> {
    let launcher = app.autolaunch();
    if enabled {
        launcher.enable().map_err(|e| format!("{e:#}"))?;
    } else {
        launcher.disable().map_err(|e| format!("{e:#}"))?;
    }
    Ok(launcher.is_enabled().unwrap_or(false))
}

pub async fn apply_side(app: &AppHandle, state: &AppState, side: Side) -> Result<String, String> {
    let config = state.store.lock().await.value.config.clone();
    apply_side_with_config(app, state, side, config).await
}

async fn apply_side_with_config(
    app: &AppHandle,
    state: &AppState,
    side: Side,
    config: Config,
) -> Result<String, String> {
    config.validate().map_err(|e| format!("{e:#}"))?;

    let value = match side {
        Side::Local => config.local_input.unwrap(),
        Side::Peer => config.peer_input.unwrap(),
    };
    let protocol = config.input_protocol();
    state
        .platform
        .input_with_protocol(&config.display_id, value, protocol)
        .await
        .map_err(|e| format!("{e:#}"))?;

    *state.side.lock().await = side;
    notify_switch(app, side);
    Ok(match side {
        Side::Local => "local".into(),
        Side::Peer => "peer".into(),
    })
}

/// (Re)register the global switch shortcut. The previous binding is released
/// first so a changed shortcut never leaks a stale handler.
pub async fn register_shortcut(
    app: &AppHandle,
    state: &AppState,
    shortcut: &str,
) -> Result<(), String> {
    let plugin = app.global_shortcut();

    let previous = state.shortcut.lock().await.clone();
    let already_registered = state.shortcut_registered.load(Ordering::Acquire);

    if !previous.is_empty() && previous != shortcut {
        let _ = plugin.unregister(previous.as_str());
    } else if already_registered && previous == shortcut {
        // The handler is already installed for this exact combo. Calling
        // `on_shortcut` again would try to register the same OS hotkey a
        // second time and fail with `RegisterEventHotKey failed`.
        return Ok(());
    }

    let side = state.side.clone();
    let platform = state.platform.clone();
    let store = state.store.clone();
    let registered = state.shortcut_registered.clone();

    let result = plugin.on_shortcut(shortcut, move |app, _shortcut, event| {
        if event.state() != ShortcutState::Pressed {
            return;
        }
        let app = app.clone();
        let side = side.clone();
        let platform = platform.clone();
        let store = store.clone();
        tauri::async_runtime::spawn(async move {
            let config = store.lock().await.value.config.clone();
            if config.validate().is_err() {
                return;
            }
            let next = match *side.lock().await {
                Side::Local => Side::Peer,
                Side::Peer => Side::Local,
            };
            let value = match next {
                Side::Local => config.local_input.unwrap(),
                Side::Peer => config.peer_input.unwrap(),
            };
            if platform
                .input_with_protocol(&config.display_id, value, config.input_protocol())
                .await
                .is_ok()
            {
                *side.lock().await = next;
                notify_switch(&app, next);
            }
        });
    });

    match result {
        Ok(()) => {
            *state.shortcut.lock().await = shortcut.to_string();
            registered.store(true, Ordering::Release);
            Ok(())
        }
        Err(e) => {
            registered.store(false, Ordering::Release);
            Err(format!("快捷键注册失败：{e:#}"))
        }
    }
}

/// Temporarily release the global switch shortcut while the recorder is
/// listening. Without this, pressing the currently registered combo (for example
/// the default Cmd+Shift+ArrowRight) would be swallowed by the OS-level handler
/// and never reach the webview, making it impossible to record that combo again.
#[tauri::command]
pub async fn set_shortcut_paused(
    app: AppHandle,
    state: State<'_, AppState>,
    paused: bool,
) -> Result<bool, String> {
    if paused {
        let previous = state.shortcut.lock().await.clone();
        if !previous.is_empty() {
            let plugin = app.global_shortcut();
            let _ = plugin.unregister(previous.as_str());
        }
        state.shortcut_registered.store(false, Ordering::Release);
        Ok(false)
    } else {
        let shortcut = state.shortcut.lock().await.clone();
        if shortcut.is_empty() {
            return Ok(false);
        }
        register_shortcut(&app, state.inner(), &shortcut).await?;
        Ok(state.shortcut_registered.load(Ordering::Acquire))
    }
}

#[tauri::command]
pub fn dismiss_overlay(app: AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("overlay") {
        let _ = window.hide();
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncRequest {
    pub display_id: String,
    pub local_input: Option<u16>,
    pub peer_input: Option<u16>,
    pub protocol: String,
}

/// Read the monitor's current physical input and, when it matches one of the
/// two configured inputs, align the in-memory side without performing a DDC
/// write. This keeps the UI truthful after an external switch.
#[tauri::command]
pub async fn sync_state(
    state: State<'_, AppState>,
    request: SyncRequest,
) -> Result<Option<String>, String> {
    if request.display_id.is_empty()
        || request.local_input.is_none()
        || request.peer_input.is_none()
    {
        return Ok(None);
    }
    let protocol = parse_protocol(&request.protocol)?;
    let mut current = state
        .platform
        .current_input_with_protocol(&request.display_id, protocol)
        .await
        .ok()
        .flatten();

    // Several displays (including the user's U27G4) expose a readable value
    // only through the standard DDC input-source register. `input-alt` often
    // cannot be read back even though it can be written, so fall back to the
    // standard register rather than silently treating the state as unknown.
    if current.is_none() && protocol != InputProtocol::Standard {
        current = state
            .platform
            .current_input_with_protocol(&request.display_id, InputProtocol::Standard)
            .await
            .ok()
            .flatten();
    }

    let side = if current == request.local_input {
        Some(Side::Local)
    } else if current == request.peer_input {
        Some(Side::Peer)
    } else {
        None
    };

    if let Some(side) = side {
        *state.side.lock().await = side;
        Ok(Some(side_name(side).to_string()))
    } else {
        Ok(None)
    }
}

/// Persist the UI language and refresh the native tray menu so it follows the
/// selected locale without a restart.
#[tauri::command]
pub async fn set_locale(
    app: AppHandle,
    state: State<'_, AppState>,
    locale: String,
) -> Result<String, String> {
    let locale = match locale.as_str() {
        "en-US" => "en-US".to_string(),
        _ => "zh-CN".to_string(),
    };
    state.store.lock().await.value.locale = locale.clone();
    state.store.lock().await.save().map_err(|e| format!("{e:#}"))?;
    crate::desktop::refresh_tray_menu(&app, &locale);
    Ok(locale)
}

fn parse_protocol(value: &str) -> Result<InputProtocol, String> {
    match value {
        "standard" => Ok(InputProtocol::Standard),
        "input-alt" => Ok(InputProtocol::InputAlt),
        other => Err(format!("未知协议：{other}")),
    }
}

