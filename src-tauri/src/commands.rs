use crate::{
    ddc::{Detection, InputProtocol, Profile, Reading},
    lan::{Lan, LanDevice, Notice, Panel, PeerBinding, Phase},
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
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
use uuid::Uuid;

type Mutex<T> = tokio::sync::Mutex<T>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Local,
    Peer,
}

pub struct AppState {
    pub platform: Arc<Platform>,
    pub store: Arc<Mutex<Store>>,
    pub lan: Lan,
    pub targets: Mutex<SwitchTargets>,
    pub ddc_access: Mutex<()>,
    pub overlay_transition: Mutex<Option<Uuid>>,
    pub shortcut: Arc<Mutex<String>>,
    pub shortcut_registered: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct SwitchTargets {
    // Standalone hotkeys alternate commands without assuming the active input.
    hotkey: Option<Side>,
    paired: Option<Side>,
}

const OVERLAY_PREVIEW_MS: u64 = 500;
const OVERLAY_PREVIEW_TTL_MS: u64 = 1400;
const OVERLAY_ARRIVAL_MS: u64 = 3000;

#[derive(Clone, Serialize)]
#[serde(rename_all = "lowercase")]
enum OverlayPhase {
    Preview,
    Applied,
}

#[derive(Clone, Serialize)]
struct OverlaySource {
    value: u16,
    label: Option<String>,
}

#[derive(Clone, Serialize)]
struct SwitchOverlayPayload {
    id: Uuid,
    phase: OverlayPhase,
    side: Side,
    protocol: InputProtocol,
    local: OverlaySource,
    peer: OverlaySource,
}

async fn show_switch_overlay(
    app: &AppHandle,
    state: &AppState,
    transition: Uuid,
    phase: OverlayPhase,
    config: &Config,
) -> bool {
    let (Some(window), Some(local), Some(peer)) = (
        app.get_webview_window("overlay"),
        config.local_input,
        config.peer_input,
    ) else {
        return false;
    };
    let (side, duration) = match phase {
        OverlayPhase::Preview => (Side::Peer, OVERLAY_PREVIEW_TTL_MS),
        OverlayPhase::Applied => (Side::Local, OVERLAY_ARRIVAL_MS),
    };
    let payload = SwitchOverlayPayload {
        id: transition,
        phase,
        side,
        protocol: config.input_protocol(),
        local: OverlaySource {
            value: local,
            label: config.local_input_label.clone(),
        },
        peer: OverlaySource {
            value: peer,
            label: config.peer_input_label.clone(),
        },
    };
    let mut active = state.overlay_transition.lock().await;
    if window.show().is_err() || app.emit_to("overlay", "switch-overlay", payload).is_err() {
        let _ = window.hide();
        *active = None;
        return false;
    }
    *active = Some(transition);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(duration)).await;
        hide_switch_overlay(&app, &app.state::<AppState>(), Some(transition)).await;
    });
    true
}

async fn hide_switch_overlay(app: &AppHandle, state: &AppState, transition: Option<Uuid>) {
    let mut active = state.overlay_transition.lock().await;
    if active.is_some() && (transition.is_none() || *active == transition) {
        *active = None;
        if let Some(window) = app.get_webview_window("overlay") {
            let _ = window.hide();
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingSnapshot {
    local: LanDevice,
    binding: Option<PeerBinding>,
    last_target: Option<Side>,
}

async fn pairing_snapshot(state: &AppState) -> PairingSnapshot {
    let store = state.store.lock().await;
    let binding = store
        .value
        .peer_binding
        .clone()
        .filter(|binding| binding.matches(&store.value.config));
    let last_target = if binding.is_some() {
        state.targets.lock().await.paired
    } else {
        None
    };
    PairingSnapshot {
        local: state.lan.local().clone(),
        binding,
        last_target,
    }
}

async fn publish_pairing(app: &AppHandle, state: &AppState) {
    let _ = app.emit_to("main", "pairing-changed", pairing_snapshot(state).await);
}

#[tauri::command]
pub async fn pairing_state(state: State<'_, AppState>) -> Result<PairingSnapshot, String> {
    Ok(pairing_snapshot(&state).await)
}

#[tauri::command]
pub async fn lan_panel(app: AppHandle, state: State<'_, AppState>) -> Result<Panel, String> {
    let visible = app
        .get_webview_window("main")
        .is_some_and(|window| window.is_visible().unwrap_or(false));
    if visible {
        state
            .lan
            .start(&app)
            .await
            .map_err(|error| format!("{error:#}"))?;
    }
    let store = state.store.lock().await;
    Ok(state.lan.panel(visible, store.value.peer_binding.as_ref()))
}

#[tauri::command]
pub async fn request_pairing(
    state: State<'_, AppState>,
    id: Uuid,
    config: Config,
) -> Result<(), String> {
    config.validate().map_err(|error| format!("{error:#}"))?;
    let store = state.store.lock().await;
    if store.value.peer_binding.is_some() {
        return Err("请先解除现有绑定 / Unbind the current device first".into());
    }
    if !same_route(&store.value.config, &config) {
        return Err("请先保存显示器与输入源配置 / Save the display and input mapping first".into());
    }
    state
        .lan
        .begin(id, &store.value.config)
        .map_err(|error| format!("{error:#}"))
}

#[tauri::command]
pub async fn confirm_pairing(state: State<'_, AppState>, id: Uuid) -> Result<(), String> {
    let store = state.store.lock().await;
    state
        .lan
        .confirm(id, &store.value.config)
        .map_err(|error| format!("{error:#}"))
}

#[tauri::command]
pub async fn cancel_pairing(state: State<'_, AppState>, id: Uuid) -> Result<(), String> {
    state.lan.cancel(Some(id)).await;
    Ok(())
}

pub async fn finish_pairing(app: &AppHandle, state: &AppState) {
    // Keep receiving packets while a switch is waiting for its LAN reply.
    let Ok(_access) = state.ddc_access.try_lock() else {
        return;
    };
    let saved = {
        let mut store = state.store.lock().await;
        state.lan.persist_pairing(&mut store)
    };
    if saved {
        *state.targets.lock().await = SwitchTargets::default();
        hide_switch_overlay(app, state, None).await;
        publish_pairing(app, state).await;
    }
}

#[tauri::command]
pub async fn unbind_peer(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let _access = state.ddc_access.lock().await;
    {
        let mut store = state.store.lock().await;
        let previous = store.value.peer_binding.take();
        if let Err(error) = store.save() {
            store.value.peer_binding = previous;
            return Err(format!("{error:#}"));
        }
    }
    state.lan.cancel(None).await;
    *state.targets.lock().await = SwitchTargets::default();
    hide_switch_overlay(&app, &state, None).await;
    publish_pairing(&app, &state).await;
    Ok(())
}

pub async fn receive_lan_notice(
    app: &AppHandle,
    state: &AppState,
    binding: PeerBinding,
    notice: Notice,
) {
    let _access = state.ddc_access.lock().await;
    let config = {
        let store = state.store.lock().await;
        if store.value.peer_binding.as_ref() != Some(&binding)
            || !binding.matches(&store.value.config)
        {
            return;
        }
        store.value.config.clone()
    };
    if !state.lan.accept_ui_notice(&notice) {
        return;
    }
    match notice.phase {
        Phase::Probe | Phase::Ready => {}
        Phase::Preview => {
            show_switch_overlay(
                app,
                state,
                notice.transition,
                OverlayPhase::Preview,
                &config,
            )
            .await;
        }
        Phase::Cancel => hide_switch_overlay(app, state, Some(notice.transition)).await,
        Phase::Applied => {
            let local_target = match notice.side {
                Side::Local => Side::Peer,
                Side::Peer => Side::Local,
            };
            *state.targets.lock().await = SwitchTargets {
                hotkey: Some(local_target),
                paired: Some(local_target),
            };
            publish_pairing(app, state).await;
            if local_target == Side::Local {
                show_switch_overlay(
                    app,
                    state,
                    notice.transition,
                    OverlayPhase::Applied,
                    &config,
                )
                .await;
            } else {
                hide_switch_overlay(app, state, Some(notice.transition)).await;
            }
        }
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
pub async fn state(app: AppHandle, state: State<'_, AppState>) -> Result<StateSnapshot, String> {
    let config = state.store.lock().await.value.config.clone();
    let shortcut = state.shortcut.lock().await.clone();
    let available = state.platform.available().await;
    let autostart = app.autolaunch().is_enabled().unwrap_or(false);
    Ok(StateSnapshot {
        platform: platform(),
        available,
        config,
        autostart,
        shortcut,
        shortcut_registered: state.shortcut_registered.load(Ordering::Acquire),
        locale: state.store.lock().await.value.locale.clone(),
    })
}

#[tauri::command]
pub async fn scan_displays(state: State<'_, AppState>) -> Result<Value, String> {
    state.platform.list().await.map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub async fn detect(
    display_id: String,
    identity: Option<String>,
    state: State<'_, AppState>,
) -> Result<Detection, String> {
    let _access = state.ddc_access.lock().await;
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
    app: AppHandle,
    display_id: String,
    protocol: String,
    value: u16,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let protocol = parse_protocol(&protocol)?;
    let _access = state.ddc_access.lock().await;
    state
        .platform
        .input_with_protocol(&display_id, value, protocol)
        .await
        .map_err(|e| format!("{e:#}"))?;
    *state.targets.lock().await = SwitchTargets::default();
    hide_switch_overlay(&app, &state, None).await;
    publish_pairing(&app, &state).await;
    Ok(())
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
        let _access = state.ddc_access.lock().await;
        let mut store = state.store.lock().await;
        let previous = store.value.clone();
        let same_inputs = same_route(&previous.config, &config);
        store.value.config = config.clone();
        if !same_inputs {
            store.value.peer_binding = None;
        }

        if let Some(identity) = request.identity.as_deref() {
            let profile = Profile {
                identity: identity.to_string(),
                name: request.name.unwrap_or_default(),
                platform: platform().to_string(),
                protocol: config.input_protocol(),
                local_input: config.local_input.unwrap_or_default(),
                peer_input: config.peer_input.unwrap_or_default(),
                local_input_label: config.local_input_label.clone(),
                peer_input_label: config.peer_input_label.clone(),
            };
            store.upsert_profile(profile);
        }
        if let Err(error) = store.save() {
            store.value = previous;
            return Err(format!("{error:#}"));
        }
        drop(store);
        if !same_inputs {
            state.lan.cancel(None).await;
            *state.targets.lock().await = SwitchTargets::default();
            hide_switch_overlay(&app, &state, None).await;
        }
        publish_pairing(&app, &state).await;
    }

    register_shortcut(&app, state.inner(), &config.shortcut).await?;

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
    apply_side(&app, state.inner(), side, config).await
}

#[tauri::command]
pub async fn toggle(app: AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    toggle_side(&app, state.inner()).await
}

async fn toggle_side(app: &AppHandle, state: &AppState) -> Result<String, String> {
    let _access = state.ddc_access.lock().await;
    let next = match state.targets.lock().await.hotkey {
        None | Some(Side::Local) => Side::Peer,
        Some(Side::Peer) => Side::Local,
    };
    let config = state.store.lock().await.value.config.clone();
    apply_side_locked(app, state, next, config).await
}

#[tauri::command]
pub async fn set_theme(window: tauri::WebviewWindow, theme: String) -> Result<(), String> {
    let resolved: Option<tauri::Theme> = match theme.as_str() {
        "light" => Some(tauri::Theme::Light),
        "dark" => Some(tauri::Theme::Dark),
        _ => None,
    };
    window.set_theme(resolved).map_err(|e| format!("{e:#}"))?;
    crate::desktop::apply_theme(&window, theme.as_str());
    Ok(())
}

#[tauri::command]
pub async fn set_autostart(app: AppHandle, enabled: bool) -> Result<bool, String> {
    let launcher = app.autolaunch();
    if enabled {
        launcher.enable().map_err(|e| format!("{e:#}"))?;
    } else {
        launcher.disable().map_err(|e| format!("{e:#}"))?;
    }
    Ok(launcher.is_enabled().unwrap_or(false))
}

pub async fn apply_side(
    app: &AppHandle,
    state: &AppState,
    side: Side,
    config: Option<Config>,
) -> Result<String, String> {
    let _access = state.ddc_access.lock().await;
    let config = match config {
        Some(config) => config,
        None => state.store.lock().await.value.config.clone(),
    };
    apply_side_locked(app, state, side, config).await
}

fn same_route(left: &Config, right: &Config) -> bool {
    left.display_id == right.display_id
        && left.input_protocol() == right.input_protocol()
        && left.local_input == right.local_input
        && left.peer_input == right.peer_input
}

async fn apply_side_locked(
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
    let (saved_route, binding) = {
        let store = state.store.lock().await;
        (
            same_route(&store.value.config, &config),
            store
                .value
                .peer_binding
                .clone()
                .filter(|binding| binding.matches(&config)),
        )
    };
    let transition = Uuid::new_v4();
    let ready_peer = match &binding {
        Some(binding) => state.lan.ready_peer(binding, transition, side).await,
        None => None,
    };
    let paired = binding.as_ref().zip(ready_peer);
    if let Some((binding, address)) = paired {
        let preview = if side == Side::Peer {
            show_switch_overlay(app, state, transition, OverlayPhase::Preview, &config).await
        } else {
            state
                .lan
                .notify(binding, address, transition, Phase::Preview, side)
                .await
        };
        if preview {
            tokio::time::sleep(Duration::from_millis(OVERLAY_PREVIEW_MS)).await;
        }
    }

    if let Err(error) = state
        .platform
        .input_with_protocol(&config.display_id, value, config.input_protocol())
        .await
    {
        if let Some((binding, address)) = paired {
            if side == Side::Local {
                state
                    .lan
                    .notify(binding, address, transition, Phase::Cancel, side)
                    .await;
            } else {
                hide_switch_overlay(app, state, Some(transition)).await;
            }
        }
        return Err(format!("{error:#}"));
    }

    {
        let mut targets = state.targets.lock().await;
        targets.hotkey = saved_route.then_some(side);
        targets.paired = paired.is_some().then_some(side);
    }
    if let Some((binding, address)) = paired {
        state
            .lan
            .notify(binding, address, transition, Phase::Applied, side)
            .await;
        if side == Side::Local {
            show_switch_overlay(app, state, transition, OverlayPhase::Applied, &config).await;
        }
    } else {
        hide_switch_overlay(app, state, None).await;
    }
    if binding.is_some() || !saved_route {
        publish_pairing(app, state).await;
    }
    Ok(match side {
        Side::Local => "local",
        Side::Peer => "peer",
    }
    .to_owned())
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

    let result = plugin.on_shortcut(shortcut, move |app, _shortcut, event| {
        if event.state() == ShortcutState::Pressed {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                let state = app.state::<AppState>();
                let _ = toggle_side(&app, state.inner()).await;
            });
        }
    });

    match result {
        Ok(()) => {
            *state.shortcut.lock().await = shortcut.to_string();
            state.shortcut_registered.store(true, Ordering::Release);
            Ok(())
        }
        Err(e) => {
            state.shortcut_registered.store(false, Ordering::Release);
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
    state
        .store
        .lock()
        .await
        .save()
        .map_err(|e| format!("{e:#}"))?;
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
