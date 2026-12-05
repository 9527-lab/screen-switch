use crate::{
    ddc::{Detection, InputProtocol, Profile, Reading},
    lan::{Lan, LanDevice, Notice, Panel, PeerBinding, Phase, Port},
    model::{platform, Config},
    platform::Platform,
    store::{SharingRevisions, SharingSetting, SharingSettings, Store},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;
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
    pub sharing: crate::sharing::Sharing,
    pub clipboard: Arc<crate::peer_services::Clipboard>,
    pub overlay_transition: Mutex<Option<Uuid>>,
    pub shortcut: Arc<Mutex<String>>,
    pub shortcut_registered: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct SwitchTargets {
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
    device: String,
    platform: String,
    #[serde(flatten)]
    port: Port,
}

#[derive(Clone, Serialize)]
struct SwitchOverlayPayload {
    id: Uuid,
    phase: OverlayPhase,
    side: Side,
    left: Side,
    local: OverlaySource,
    peer: OverlaySource,
}

async fn show_switch_overlay(
    app: &AppHandle,
    state: &AppState,
    transition: Uuid,
    phase: OverlayPhase,
    binding: &PeerBinding,
    plan: &SwitchPlan,
) -> bool {
    let Some(window) = app.get_webview_window("overlay") else {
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
        left: if binding.local_is_left(state.lan.local().id) {
            Side::Local
        } else {
            Side::Peer
        },
        local: OverlaySource {
            device: state.lan.local().name.clone(),
            platform: state.lan.local().platform.clone(),
            port: plan.local.clone(),
        },
        peer: OverlaySource {
            device: binding.peer.name.clone(),
            platform: binding.peer.platform.clone(),
            port: plan.peer.clone(),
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

/// Keep Finder/Explorer focused, and never take over an active switch animation.
pub(crate) async fn show_clipboard_status(app: &AppHandle, status: &'static str) {
    let state = app.state::<AppState>();
    let Some(window) = app.get_webview_window("overlay") else { return; };
    let mut active = state.overlay_transition.lock().await;
    if active.is_some() { return; }
    if window.show().is_err() || app.emit_to("overlay", "clipboard-paste-status", status).is_err() {
        let _ = window.hide();
        return;
    }
    let id = Uuid::new_v4();
    *active = Some(id);
    drop(active);
    tokio::time::sleep(Duration::from_secs(4)).await;
    hide_switch_overlay(app, &state, Some(id)).await;
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingSnapshot {
    local: LanDevice,
    binding: Option<PeerBinding>,
    local_port: Option<Port>,
}

async fn pairing_snapshot(state: &AppState) -> PairingSnapshot {
    let store = state.store.lock().await;
    PairingSnapshot {
        local: state.lan.local().clone(),
        binding: store.value.peer_binding.clone(),
        local_port: Port::from_config(&store.value.config),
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
pub async fn request_pairing(state: State<'_, AppState>, id: Uuid) -> Result<(), String> {
    let store = state.store.lock().await;
    if store.value.peer_binding.is_some() {
        return Err("请先解除现有绑定 / Unbind the current device first".into());
    }
    let result = state.lan.begin(id);
    tracing::info!(target: "screenswitch", event = "pairing_requested", ok = result.is_ok());
    result.map_err(|error| format!("{error:#}"))
}

#[tauri::command]
pub async fn confirm_pairing(state: State<'_, AppState>, id: Uuid) -> Result<(), String> {
    let result = state.lan.confirm(id);
    tracing::info!(target: "screenswitch", event = "pairing_confirmed_locally", ok = result.is_ok());
    result.map_err(|error| format!("{error:#}"))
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
        if state.lan.start_input(app).await.is_err() {
            tracing::warn!(target: "screenswitch", event = "input_listener_failed");
        }
        tracing::info!(target: "screenswitch", event = "pairing_saved");
        *state.targets.lock().await = SwitchTargets::default();
        hide_switch_overlay(app, state, None).await;
        publish_pairing(app, state).await;
    }
}

#[tauri::command]
pub async fn unbind_peer(
    app: AppHandle,
    state: State<'_, AppState>,
    peer_id: Uuid,
    pairing_id: Option<Uuid>,
) -> Result<(), String> {
    let _access = state.ddc_access.lock().await;
    {
        let mut store = state.store.lock().await;
        let binding = store
            .value
            .peer_binding
            .clone()
            .filter(|binding| binding.peer.id == peer_id && binding.pairing_id == pairing_id)
            .ok_or("当前绑定已变更 / The pairing has changed")?;
        store
            .save_revocation(state.lan.last_known_binding(binding), true)
            .map_err(|error| format!("{error:#}"))?;
    }
    tracing::info!(target: "screenswitch", event = "pairing_removed", sync = "queued");
    clear_pairing_runtime(&app, &state).await;
    Ok(())
}

// The receiver retries if DDC is busy. Never stall the LAN listener while a
// switch is waiting on its peer, and only acknowledge after persistence.
pub(crate) async fn apply_peer_unbind(
    app: &AppHandle,
    state: &AppState,
    binding: &PeerBinding,
) -> bool {
    let Ok(_access) = state.ddc_access.try_lock() else {
        return false;
    };
    let was_active = {
        let mut store = state.store.lock().await;
        if store
            .value
            .revoked_bindings
            .iter()
            .any(|entry| entry.binding.same_pairing(binding))
        {
            return true;
        }
        let active = store
            .value
            .peer_binding
            .as_ref()
            .is_some_and(|current| current.same_pairing(binding));
        let matching_pending = state
            .lan
            .pending_binding(binding.peer.id, binding.pairing_id)
            .is_some_and(|current| current.same_pairing(binding));
        if !active && !matching_pending {
            return false;
        }
        match store.save_revocation(binding.clone(), false) {
            Ok(active) => active,
            Err(_) => {
                tracing::warn!(target: "screenswitch", event = "pairing_remote_remove_save_failed");
                return false;
            }
        }
    };
    if was_active {
        clear_pairing_runtime(app, state).await;
    } else if let Some(id) = binding.pairing_id {
        state.lan.cancel(Some(id)).await;
    }
    tracing::info!(target: "screenswitch", event = "pairing_removed", sync = "received");
    true
}

pub(crate) async fn acknowledge_unbind(state: &AppState, binding: &PeerBinding) {
    match state.store.lock().await.confirm_revocation(binding) {
        Ok(true) => tracing::info!(target: "screenswitch", event = "pairing_remove_acknowledged"),
        Ok(false) => {}
        Err(_) => tracing::warn!(target: "screenswitch", event = "pairing_remove_ack_save_failed"),
    }
}

async fn clear_pairing_runtime(app: &AppHandle, state: &AppState) {
    state.sharing.stop().await;
    let locale = state.store.lock().await.value.locale.clone();
    crate::desktop::refresh_tray_menu(app, &locale);
    state.lan.cancel(None).await;
    *state.targets.lock().await = SwitchTargets::default();
    hide_switch_overlay(app, state, None).await;
    publish_pairing(app, state).await;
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
        if store.value.peer_binding.as_ref() != Some(&binding) {
            return;
        }
        store.value.config.clone()
    };
    if !state.lan.accept_ui_notice(&notice) {
        return;
    }
    tracing::info!(target: "screenswitch", event = "switch_notice", transition = %notice.transition,
        phase = ?notice.phase, sender_target = ?notice.side);
    let plan = SwitchPlan::new(Port::from_config(&config), notice.port);
    match notice.phase {
        Phase::Probe | Phase::Ready | Phase::Wake | Phase::WakeReady | Phase::WakeFailed => {}
        Phase::Preview => {
            if let Ok(plan) = plan {
                show_switch_overlay(
                    app, state, notice.transition, OverlayPhase::Preview, &binding, &plan,
                )
                .await;
            }
        }
        Phase::Cancel => hide_switch_overlay(app, state, Some(notice.transition)).await,
        Phase::Applied => {
            let local_target = match notice.side {
                Side::Local => Side::Peer,
                Side::Peer => Side::Local,
            };
            let Ok(plan) = plan else { return };
            state.targets.lock().await.paired = Some(local_target);
            publish_pairing(app, state).await;
            if local_target == Side::Local {
                show_switch_overlay(
                    app, state, notice.transition, OverlayPhase::Applied, &binding, &plan,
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
    let result = state.platform.list().await;
    tracing::info!(target: "screenswitch", event = "display_scan_result", ok = result.is_ok());
    result.map_err(|e| format!("{e:#}"))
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

    for reading in &readings {
        tracing::info!(target: "screenswitch", event = "ddc_probe_result", protocol = ?reading.protocol, read_ok = reading.error.is_none(), value_reported = reading.current_input.is_some());
    }
    Ok(Detection::new(
        display_id,
        identity,
        readings,
        saved_profile,
    ))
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

        if let Some(identity) = request.identity.as_deref() {
            if let Some(local_input) = config.local_input {
                store.upsert_profile(Profile {
                    identity: identity.to_string(),
                    name: request.name.unwrap_or_default(),
                    platform: platform().to_string(),
                    protocol: config.input_protocol(),
                    local_input,
                    local_input_label: config.local_input_label.clone(),
                });
            } else {
                store
                    .value
                    .profiles
                    .retain(|profile| !profile.identity.eq_ignore_ascii_case(identity));
            }
        }
        if let Err(error) = store.save() {
            tracing::warn!(target: "screenswitch", event = "display_config_save_failed");
            store.value = previous;
            return Err(format!("{error:#}"));
        }
        drop(store);
        tracing::info!(target: "screenswitch", event = "display_config_saved", protocol = ?config.input_protocol(), input_configured = config.local_input.is_some(), route_changed = !same_inputs);
        if !same_inputs {
            state.sharing.stop().await;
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
) -> Result<String, String> {
    let side = match target.as_str() {
        "local" => Side::Local,
        "peer" => Side::Peer,
        _ => return Err("未知切换目标".into()),
    };
    apply_side(&app, state.inner(), side).await
}

#[tauri::command]
pub async fn toggle(app: AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    toggle_side(&app, state.inner()).await
}

async fn toggle_side(app: &AppHandle, state: &AppState) -> Result<String, String> {
    let _access = state.ddc_access.lock().await;
    let next = match state.targets.lock().await.paired {
        None | Some(Side::Local) => Side::Peer,
        Some(Side::Peer) => Side::Local,
    };
    apply_side_locked(app, state, next).await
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

pub async fn apply_side(app: &AppHandle, state: &AppState, side: Side) -> Result<String, String> {
    let _access = state.ddc_access.lock().await;
    apply_side_locked(app, state, side).await
}

fn same_route(left: &Config, right: &Config) -> bool {
    left.display_id == right.display_id
        && left.input_protocol() == right.input_protocol()
        && left.local_input == right.local_input
}

#[derive(Debug, PartialEq, Eq)]
struct SwitchPlan {
    local: Port,
    peer: Port,
    peer_ddc_value: u16,
}

impl SwitchPlan {
    fn new(local: Option<Port>, peer: Option<Port>) -> Result<Self, &'static str> {
        let (local, peer) = match (local, peer) {
            (Some(local), Some(peer)) => (local, peer),
            (None, None) => return Err("switchMissingBoth"),
            (None, Some(_)) => return Err("switchMissingLocal"),
            (Some(_), None) => return Err("switchMissingPeer"),
        };
        let peer_ddc_value = peer
            .for_protocol(local.protocol)
            .ok_or("switchProtocolMismatch")?;
        if local.value == peer_ddc_value {
            return Err("switchSourceConflict");
        }
        Ok(Self {
            local,
            peer,
            peer_ddc_value,
        })
    }
}

async fn apply_side_locked(
    app: &AppHandle,
    state: &AppState,
    side: Side,
) -> Result<String, String> {
    let (config, binding, share_input) = {
        let store = state.store.lock().await;
        (
            store.value.config.clone(),
            store.value.peer_binding.clone(),
            store.value.sharing.input,
        )
    };
    let transition = Uuid::new_v4();
    tracing::info!(target: "screenswitch", event = "switch_requested", %transition, target_side = ?side);
    let binding = binding.ok_or_else(|| {
        tracing::warn!(target: "screenswitch", event = "switch_blocked", %transition, reason = "unbound");
        "switchUnbound"
    })?;
    let local_port = Port::from_config(&config);
    // A signed live reply with no port means the peer is online but not set up.
    let (address, ready) = state
        .lan
        .ready_peer(&binding, transition, side, share_input)
        .await
        .ok_or_else(|| {
            tracing::warn!(target: "screenswitch", event = "switch_blocked", %transition, reason = "peer_no_signed_reply");
            if local_port.is_none() { "switchOfflineMissingLocal" } else { "switchOffline" }
        })?;
    let peer_port = ready.port;
    let plan = SwitchPlan::new(local_port, peer_port).map_err(|reason| {
        tracing::warn!(target: "screenswitch", event = "switch_blocked", %transition, reason);
        reason
    })?;
    if share_input && ready.share_input {
        use crate::permissions::DeskflowFirewallIssue as Firewall;
        #[cfg(windows)]
        if side == Side::Peer {
            if let Some(issue) = crate::permissions::deskflow_firewall_issue(state).await {
                tracing::warn!(target: "screenswitch", event = "switch_blocked_by_deskflow_firewall", %transition, ?issue, peer = false);
                return Err(match issue {
                    Firewall::AuthorizationRequired => "switchDeskflowFirewallRequired",
                    Firewall::PrivateNetworkRequired => "switchDeskflowFirewallRequired",
                    Firewall::NotEffective | Firewall::Unverified => "switchDeskflowFirewallCheck",
                }.into());
            }
        }
        if side == Side::Local {
            if let Some(issue) = ready.deskflow_firewall {
                tracing::warn!(target: "screenswitch", event = "switch_blocked_by_deskflow_firewall", %transition, ?issue, peer = true);
                return Err(match issue {
                    Firewall::AuthorizationRequired => "switchPeerDeskflowFirewallRequired",
                    Firewall::PrivateNetworkRequired => "switchPeerDeskflowFirewallRequired",
                    Firewall::NotEffective | Firewall::Unverified => "switchPeerDeskflowFirewallCheck",
                }.into());
            }
        }
    }
    let value = match side {
        Side::Local => plan.local.value,
        Side::Peer => plan.peer_ddc_value,
    };

    match side {
        Side::Local => {
            if crate::display_wake::prepare(false).await.is_err() {
                tracing::warn!(target: "screenswitch", event = "display_wake_failed", %transition, peer = false);
                return Err("switchLocalWakeFailed".into());
            }
        }
        Side::Peer => {
            match state
                .lan
                .wake_peer(&binding, address, transition, plan.peer.clone())
                .await
            {
                Some(true) => {}
                result => {
                    tracing::warn!(target: "screenswitch", event = "peer_display_wake_not_confirmed", %transition, ?result);
                    return Err("switchPeerWakeFailed".into());
                }
            }
        }
    }
    tracing::info!(target: "screenswitch", event = "display_wake_prepared", %transition, target_side = ?side);
    let signal_settle = tokio::time::Instant::now() + crate::display_wake::SETTLE;

    let preview = if side == Side::Peer {
        show_switch_overlay(app, state, transition, OverlayPhase::Preview, &binding, &plan).await
    } else {
        state
            .lan
            .notify(
                &binding,
                address,
                transition,
                Phase::Preview,
                side,
                Some(plan.local.clone()),
            )
            .await
    };
    tracing::info!(target: "screenswitch", event = "switch_preview_result", %transition, shown = preview);
    if preview {
        tokio::time::sleep(Duration::from_millis(OVERLAY_PREVIEW_MS)).await;
    }

    // Run the cut-away preview during the same warm-up window.
    tokio::time::sleep_until(signal_settle).await;

    // Firewall permissions were preflighted without starting Deskflow. Keep
    // the existing video-only fallback for failures that require a live session.
    tracing::info!(target: "screenswitch", event = "ddc_write_requested", %transition, protocol = ?plan.local.protocol, input_value = value);
    if let Err(error) = state
        .platform
        .input_with_protocol(&config.display_id, value, plan.local.protocol)
        .await
    {
        tracing::warn!(target: "screenswitch", event = "ddc_write_failed", %transition);
        if side == Side::Local {
            state
                .lan
                .notify(&binding, address, transition, Phase::Cancel, side, None)
                .await;
        } else {
            hide_switch_overlay(app, state, Some(transition)).await;
        }
        return Err(format!("{error:#}"));
    }

    tracing::info!(target: "screenswitch", event = "ddc_write_returned_ok", %transition);
    state.sharing.stop().await;
    state.targets.lock().await.paired = Some(side);
    let notified = state
        .lan
        .notify(
            &binding,
            address,
            transition,
            Phase::Applied,
            side,
            Some(plan.local.clone()),
        )
        .await;
    tracing::info!(target: "screenswitch", event = "switch_applied_notification", %transition, notified);
    if side == Side::Local {
        show_switch_overlay(app, state, transition, OverlayPhase::Applied, &binding, &plan).await;
    }
    publish_pairing(app, state).await;
    if share_input && ready.share_input {
        let target = match side {
            Side::Local => state.lan.local().id,
            Side::Peer => binding.peer.id,
        };
        let route = async {
            let control = crate::input_control::Control::prepare(
                state, binding, address, transition, target, plan.local, plan.peer,
            )
            .await?;
            control.finish(&state.lan).await
        }
        .await;
        if let Err(error) = route {
            state.sharing.stop().await;
            let stage = crate::input_control::failure_stage(&error);
            let reason = error.downcast_ref::<crate::sharing::RouteFailure>();
            tracing::warn!(target: "screenswitch", event = "input_route_unavailable_after_ddc", %transition, ?stage, ?reason);
            let warning = match error.downcast_ref::<crate::sharing::RouteFailure>() {
                Some(crate::sharing::RouteFailure::MacAccessibility) => "shareVideoOnlyMacPermission",
                None if stage == Some(crate::input_control::Stage::PeerAcceptance) => {
                    "shareVideoOnlyHandshake"
                }
                None => "shareVideoOnly",
            };
            return Ok(warning.into());
        }
    } else {
        tracing::info!(target: "screenswitch", event = "input_route_skipped", %transition, local_enabled = share_input, peer_enabled = ready.share_input);
    }
    tracing::info!(target: "screenswitch", event = "switch_completed", %transition, target_side = ?side);
    Ok(match side {
        Side::Local => "local",
        Side::Peer => "peer",
    }
    .into())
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
                crate::desktop::show_switch_feedback(&app, toggle_side(&app, state.inner()).await);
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
            tracing::warn!(target: "screenswitch", event = "shortcut_registration_failed");
            Err(format!("快捷键注册失败：{e:#}"))
        }
    }
}

/// Temporarily release the global switch shortcut while the recorder is
/// listening. Otherwise, the OS-level handler would swallow the registered
/// combo before it reaches the webview, preventing it from being recorded again.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn port(protocol: InputProtocol, value: u16) -> Option<Port> {
        Some(Port {
            protocol,
            value,
            label: None,
        })
    }

    #[test]
    fn switch_rejects_missing_sources_by_side() {
        let local = port(InputProtocol::Standard, 17);
        let peer = port(InputProtocol::Standard, 15);
        assert_eq!(SwitchPlan::new(None, None), Err("switchMissingBoth"));
        assert_eq!(SwitchPlan::new(None, peer), Err("switchMissingLocal"));
        assert_eq!(SwitchPlan::new(local, None), Err("switchMissingPeer"));
    }

    #[test]
    fn switch_only_translates_known_values_across_protocols() {
        use InputProtocol::{InputAlt, Standard};
        let plan = SwitchPlan::new(port(Standard, 17), port(InputAlt, 208)).unwrap();
        assert_eq!(plan.peer_ddc_value, 15);
        assert_eq!(plan.peer, port(InputAlt, 208).unwrap());
        assert_eq!(
            SwitchPlan::new(port(Standard, 17), port(InputAlt, 144)),
            Err("switchSourceConflict")
        );
        assert_eq!(
            SwitchPlan::new(port(Standard, 17), port(InputAlt, 23)),
            Err("switchProtocolMismatch")
        );
        assert_eq!(
            SwitchPlan::new(port(Standard, 17), port(Standard, 23))
                .unwrap()
                .peer_ddc_value,
            23
        );
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharingSnapshot {
    local: crate::store::SharingSettings,
    logs_available: bool,
    peer_name: Option<String>,
}

async fn current_sharing(state: &AppState) -> SharingSnapshot {
    let store = state.store.lock().await;
    let binding = store.value.peer_binding.as_ref();
    let peer = binding.and_then(|b| state.lan.peer_services(b)).map(|(_, settings)| settings);
    SharingSnapshot {
        local: store.value.sharing,
        logs_available: store.value.sharing.diagnostics && peer.is_some_and(|settings| settings.diagnostics),
        peer_name: binding.map(|b| b.peer.name.clone()),
    }
}

#[tauri::command]
pub async fn sharing_settings(state: State<'_, AppState>) -> Result<SharingSnapshot, String> {
    Ok(current_sharing(&state).await)
}

#[tauri::command]
pub async fn set_sharing_setting(
    state: State<'_, AppState>,
    setting: SharingSetting,
    enabled: bool,
) -> Result<SharingSnapshot, String> {
    // Serialize only changes affecting an in-progress Deskflow/DDC switch.
    let _input = if matches!(setting, SharingSetting::Input) {
        Some(state.ddc_access.lock().await)
    } else {
        None
    };
    {
        let mut store = state.store.lock().await;
        let was_recording = store.value.sharing.diagnostics;
        store.set_sharing(setting, enabled, state.lan.local().id)
            .map_err(|error| format!("{error:#}"))?;
        if matches!(setting, SharingSetting::Diagnostics) {
            if was_recording && !enabled {
                tracing::info!(target: "screenswitch", event = "diagnostic_session_stopped");
            }
            crate::diagnostics::set_enabled(enabled);
            if !was_recording && enabled {
                tracing::info!(target: "screenswitch", event = "diagnostic_session_started", build = env!("CARGO_PKG_VERSION"), platform = std::env::consts::OS, arch = std::env::consts::ARCH, paired = store.value.peer_binding.is_some(), input = store.value.sharing.input, clipboard = store.value.sharing.clipboard);
            }
        }
    }
    if matches!(setting, SharingSetting::Input) && !enabled {
        state.sharing.stop().await;
    }
    tracing::info!(target: "screenswitch", event = "sharing_settings_changed", ?setting, enabled);
    Ok(current_sharing(&state).await)
}

pub(crate) async fn sync_peer_sharing(
    state: &AppState,
    binding: &PeerBinding,
    values: SharingSettings,
    revisions: SharingRevisions,
) {
    let _switch = state.ddc_access.lock().await;
    let stop = {
        let mut store = state.store.lock().await;
        let previous = store.value.sharing;
        match store.sync_sharing(binding, values, revisions) {
            Ok(true) => {},
            Ok(false) => return,
            Err(_) => {
                tracing::warn!(target: "screenswitch", event = "sharing_sync_save_failed");
                return;
            }
        }
        previous.input && !store.value.sharing.input
    };
    if stop {
        state.sharing.stop().await;
    }
    tracing::info!(target: "screenswitch", event = "sharing_synced_from_peer");
}

async fn check_log_export(state: &AppState, include_peer: bool) -> Result<(), String> {
    let snapshot = current_sharing(state).await;
    if !snapshot.local.diagnostics {
        return Err("logsLocalUnavailable".into());
    }
    if include_peer && !snapshot.logs_available {
        return Err("logsPeerUnavailable".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn export_diagnostics(
    window: WebviewWindow,
    state: State<'_, AppState>,
    include_peer: bool,
    title: String,
) -> Result<bool, String> {
    if window.label() != "main" {
        return Err("logsExportFailed".into());
    }
    check_log_export(&state, include_peer).await?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    window.dialog().file()
        .set_title(title)
        .set_parent(&window)
        .set_file_name(if include_peer { "ScreenSwitch-local-and-peer.log" } else { "ScreenSwitch-local.log" })
        .add_filter("ScreenSwitch", &["log"])
        .save_file(move |path| { let _ = tx.send(path); });
    let Some(path) = rx.await.map_err(|_| "logsExportFailed")? else {
        return Ok(false);
    };
    let path = path.into_path().map_err(|_| "logsExportFailed")?;
    check_log_export(&state, include_peer).await?;
    let peer = if include_peer {
        Some(crate::peer_services::diagnostics(&state).await.map_err(|_| "logsPeerUnavailable")?)
    } else {
        None
    };
    // Revalidate the exact pairing before using the received snapshot.
    let store = state.store.lock().await;
    if !store.value.sharing.diagnostics {
        return Err("logsLocalUnavailable".into());
    }
    if let Some((binding, _)) = &peer {
        if !crate::peer_services::diagnostics_authorized(&state.lan, &store.value, binding) {
            return Err("logsPeerUnavailable".into());
        }
    }
    drop(store);
    tokio::task::spawn_blocking(move || {
        let local = crate::diagnostics::snapshot(crate::diagnostics::EXPORT_LIMIT)?;
        crate::diagnostics::save_export(&path, &local, peer.as_ref().map(|(_, bytes)| bytes.as_slice()))
    })
    .await.map_err(|_| "logsExportFailed")?
    .map_err(|_| "logsExportFailed")?;
    Ok(true)
}

#[tauri::command]
pub async fn clear_diagnostics(window: WebviewWindow) -> Result<(), String> {
    if window.label() != "main" {
        return Err("logsClearFailed".into());
    }
    tokio::task::spawn_blocking(crate::diagnostics::clear)
        .await.map_err(|_| "logsClearFailed")?
        .map_err(|_| "logsClearFailed".into())
}
