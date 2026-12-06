use crate::{
    ddc::{Detection, InputProtocol, Profile, Reading},
    lan::{InputAlert, Lan, LanDevice, Notice, Panel, PeerBinding, Phase, Port},
    model::{platform, Config},
    platform::Platform,
    sharing::EngineHealth,
    store::{SharingRevisions, SharingSetting, SharingSettings, Store, SwitchRecord},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, State, WebviewWindow};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::DialogExt;
use uuid::Uuid;

mod wake_sync;
pub(crate) use wake_sync::SwitchKind;
use wake_sync::WakeSync;

type Mutex<T> = tokio::sync::Mutex<T>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Local,
    Peer,
}

impl Side {
    fn opposite(self) -> Self {
        match self {
            Self::Local => Self::Peer,
            Self::Peer => Self::Local,
        }
    }
}

pub struct AppState {
    pub platform: Arc<Platform>,
    pub store: Arc<Mutex<Store>>,
    pub lan: Lan,
    pub targets: Mutex<SwitchTargets>,
    pub ddc_access: Mutex<()>,
    pub sharing: crate::sharing::Sharing,
    pub clipboard: Arc<crate::peer_services::Clipboard>,
    pub(crate) overlay_transition: Mutex<Option<ActiveOverlay>>,
    pub(crate) wake_sync: WakeSync,
    pub(crate) shortcut: Mutex<crate::shortcut::Listener>,
}

#[derive(Clone)]
pub(crate) struct DesiredInputSession {
    pub(crate) transition: Uuid,
    pub(crate) binding: PeerBinding,
    pub(crate) peer_address: SocketAddr,
    pub(crate) target_id: Uuid,
    pub(crate) local_port: Port,
    pub(crate) peer_port: Port,
}

#[derive(Default)]
pub struct SwitchTargets {
    pub(crate) record: Option<SwitchRecord>,
    pub(crate) updated_at: Option<Instant>,
    pub(crate) desired_input: Option<DesiredInputSession>,
    pub(crate) route_released: bool,
}

impl SwitchTargets {
    pub(crate) fn side(&self) -> Option<Side> {
        self.record.map(|record| record.side)
    }

    fn release_route(&mut self, transition: Uuid) -> bool {
        if self
            .record
            .is_none_or(|record| record.transition != transition)
            || self.route_released
        {
            return false;
        }
        self.route_released = true;
        self.desired_input = None;
        true
    }
}

const PEER_WAIT: Duration = Duration::from_secs(8);
const OVERLAY_WAKING_TTL_MS: u64 = 12_000;
const OVERLAY_WAKING_MIN_MS: u64 = 350;
const OVERLAY_PREVIEW_MS: u64 = 500;
const OVERLAY_PREVIEW_TTL_MS: u64 = 1400;
const OVERLAY_ARRIVAL_MS: u64 = 3000;
const OVERLAY_ALERT_MS: u64 = 6000;
const OVERLAY_RECOVERED_MS: u64 = 2400;

#[derive(Clone, Serialize)]
#[serde(rename_all = "lowercase")]
enum OverlayPhase {
    Preview,
    Applied,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct ActiveOverlay {
    transition: Uuid,
    // Each phase replaces the previous frame, even under the same transition ID.
    revision: Uuid,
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

#[derive(Clone, Serialize)]
struct InputAlertPayload {
    id: Uuid,
    alert: InputAlert,
}

#[derive(Clone, Serialize)]
struct WakeOverlayPayload<'a> {
    id: Uuid,
    phase: &'static str,
    device: &'a str,
}

fn center_overlay(window: &WebviewWindow) {
    let monitor = window
        .cursor_position()
        .ok()
        .and_then(|p| window.monitor_from_point(p.x, p.y).ok().flatten())
        .or_else(|| window.primary_monitor().ok().flatten());
    if let (Some(monitor), Ok(size)) = (monitor, window.outer_size()) {
        let area = monitor.work_area();
        let x = area.position.x + (area.size.width.saturating_sub(size.width) / 2) as i32;
        let y = area.position.y + (area.size.height.saturating_sub(size.height) / 2) as i32;
        let _ = window.set_position(PhysicalPosition::new(x, y));
    }
}

pub(crate) async fn show_input_alert_overlay(app: &AppHandle, state: &AppState, alert: InputAlert) {
    let warning_key = match alert {
        InputAlert::MacPermission => Some("shareVideoOnlyMacPermission"),
        InputAlert::Handshake => Some("shareVideoOnlyHandshake"),
        InputAlert::Failed => Some("shareVideoOnly"),
        InputAlert::Disconnected => Some("inputShareDisconnected"),
        InputAlert::Reconnecting | InputAlert::Recovered => None,
    };
    if let Some(key) = warning_key {
        let _ = app.emit_to("main", "switch-warning", key);
    }
    let id = Uuid::new_v4();
    let duration = match alert {
        InputAlert::Recovered => OVERLAY_RECOVERED_MS,
        InputAlert::Reconnecting => 8000,
        _ => OVERLAY_ALERT_MS,
    };
    show_overlay(
        app,
        state,
        id,
        duration,
        "input-alert-overlay",
        InputAlertPayload { id, alert },
    )
    .await;
}

async fn show_switch_overlay(
    app: &AppHandle,
    state: &AppState,
    transition: Uuid,
    phase: OverlayPhase,
    binding: &PeerBinding,
    plan: &SwitchPlan,
) -> bool {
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
    show_overlay(app, state, transition, duration, "switch-overlay", payload).await
}

async fn show_wake_overlay(
    app: &AppHandle,
    state: &AppState,
    transition: Uuid,
    device: &str,
    waiting: bool,
) -> bool {
    show_overlay(
        app,
        state,
        transition,
        OVERLAY_WAKING_TTL_MS,
        "switch-overlay",
        WakeOverlayPayload {
            id: transition,
            phase: if waiting { "waiting" } else { "waking" },
            device,
        },
    )
    .await
}

async fn show_overlay(
    app: &AppHandle,
    state: &AppState,
    transition: Uuid,
    duration: u64,
    event: &str,
    payload: impl Serialize + Clone,
) -> bool {
    let Some(window) = app.get_webview_window("overlay") else {
        return false;
    };
    let mut active = state.overlay_transition.lock().await;
    center_overlay(&window);
    if app.emit_to("overlay", event, payload).is_err() || window.show().is_err() {
        return false;
    }
    let frame = ActiveOverlay {
        transition,
        revision: Uuid::new_v4(),
    };
    *active = Some(frame);
    drop(active);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(duration)).await;
        let state = app.state::<AppState>();
        let mut active = state.overlay_transition.lock().await;
        if *active == Some(frame) {
            clear_overlay(&app, &mut active);
        }
    });
    true
}

async fn hide_switch_overlay(app: &AppHandle, state: &AppState, transition: Option<Uuid>) {
    let mut active = state.overlay_transition.lock().await;
    if active.is_some_and(|frame| transition.is_none_or(|id| frame.transition == id)) {
        clear_overlay(app, &mut active);
    }
}

fn clear_overlay(app: &AppHandle, active: &mut Option<ActiveOverlay>) {
    *active = None;
    if let Some(window) = app.get_webview_window("overlay") {
        let _ = window.hide();
    }
}

async fn stop_sharing_and_restore_shortcut(app: &AppHandle, state: &AppState) {
    state.sharing.stop().await;
    crate::shortcut::set_host_yielded(app, state, false).await;
}

// The DDC lock serializes these updates with switches and route changes.
pub(crate) async fn record_switch(state: &AppState, transition: Uuid, side: Side) {
    let record = SwitchRecord { side, transition };
    let now = Instant::now();
    {
        let mut targets = state.targets.lock().await;
        if targets.record == Some(record) {
            return;
        }
        *targets = SwitchTargets {
            record: Some(record),
            updated_at: Some(now),
            ..Default::default()
        };
    }
    if side == Side::Local {
        crate::system_wake::mark_display_awake();
    }
    state.wake_sync.invalidate(now);
    let mut store = state.store.lock().await;
    store.value.last_switch = Some(record);
    if let Err(error) = store.save() {
        tracing::warn!(target: "screenswitch", event = "switch_record_save_failed", %transition, %error);
    }
}

async fn release_local_route(app: &AppHandle, state: &AppState) {
    let record = {
        let mut targets = state.targets.lock().await;
        targets.desired_input = None;
        targets.route_released = true;
        targets.record
    };
    let binding = state.store.lock().await.value.peer_binding.clone();
    if let (Some(record), Some(binding)) = (record, binding) {
        if let Some(address) = state.lan.peer_address(&binding) {
            state
                .lan
                .notify_session_release(&binding, address, record.transition)
                .await;
        }
    }
    stop_sharing_and_restore_shortcut(app, state).await;
}

async fn persist_and_notify_power_transition(
    app: &AppHandle,
    state: &AppState,
    power_state: crate::wake_manager::PeerPowerState,
) {
    let allow_wifi = state.store.lock().await.value.wol.allow_wifi_wowlan;
    let profile = tokio::task::spawn_blocking(move || {
        crate::wake_manager::refresh_local_capability(allow_wifi).to_profile()
    })
    .await
    .ok();
    let (record, binding) = {
        let mut store = state.store.lock().await;
        if let Some(profile) = profile.as_ref() {
            store.value.local_wake_profile = Some(profile.clone());
            let _ = store.save();
        }
        let targets = state.targets.lock().await;
        (targets.record, store.value.peer_binding.clone())
    };
    if let Some(binding) = binding {
        let transition = record.map_or_else(Uuid::new_v4, |r| r.transition);
        state
            .lan
            .notify_power_release(&binding, transition, power_state, profile)
            .await;
    }
    release_local_route(app, state).await;
}

pub(crate) async fn handle_system_sleep(app: &AppHandle, source: &'static str, at: Instant) {
    let state = app.state::<AppState>();
    let Ok(_access) = tokio::time::timeout(Duration::from_secs(3), state.ddc_access.lock()).await
    else {
        return;
    };
    if state
        .targets
        .lock()
        .await
        .updated_at
        .is_some_and(|switched| switched >= at)
        || !crate::system_wake::system_asleep()
    {
        return;
    }
    let previous = state.targets.lock().await.side();
    persist_and_notify_power_transition(app, &state, crate::wake_manager::PeerPowerState::Sleeping)
        .await;
    hide_switch_overlay(app, &state, None).await;
    publish_pairing(app, &state).await;
    tracing::info!(target: "screenswitch", event = "system_sleep_route_released", source, ?previous);
}

#[cfg(windows)]
pub(crate) async fn handle_system_shutdown(app: &AppHandle, source: &'static str) {
    let state = app.state::<AppState>();
    let _access = tokio::time::timeout(Duration::from_secs(2), state.ddc_access.lock()).await;
    persist_and_notify_power_transition(
        app,
        &state,
        crate::wake_manager::PeerPowerState::PoweredOff,
    )
    .await;
    tracing::info!(target: "screenswitch", event = "system_shutdown_notified", source);
}

pub(crate) async fn handle_display_sleep(app: &AppHandle, source: &'static str, at: Instant) {
    let state = app.state::<AppState>();
    let Ok(_access) = tokio::time::timeout(Duration::from_secs(3), state.ddc_access.lock()).await
    else {
        return;
    };
    let paired = {
        let targets = state.targets.lock().await;
        if targets.updated_at.is_some_and(|switched| switched >= at)
            || !crate::system_wake::display_asleep()
        {
            return;
        }
        targets.side()
    };
    let has_engine = state.sharing.health().await != EngineHealth::Stopped;
    // Only release when THIS computer was the displayed side (not when it is
    // the Host forwarding input to an actively displayed Peer whose own monitor
    // is awake while our unused local panel turned off).
    if paired == Some(Side::Peer) || (!has_engine && paired.is_none()) {
        return;
    }
    release_local_route(app, &state).await;
    hide_switch_overlay(app, &state, None).await;
    publish_pairing(app, &state).await;
    tracing::info!(target: "screenswitch", event = "display_sleep_route_released", source, ?paired);
}

pub(crate) async fn handle_display_wake(
    app: &AppHandle,
    source: &'static str,
    wake_at: Instant,
    slept_at: Instant,
) {
    let state = app.state::<AppState>();
    // A Host forwarding to the displayed peer keeps its session; its own
    // panel waking up says nothing about where the user is.
    if state.targets.lock().await.desired_input.is_none() && !crate::system_wake::display_asleep() {
        state.wake_sync.resume(wake_at, slept_at);
        tracing::info!(target: "screenswitch", event = "display_wake_sync_armed", source);
    }
}

pub(crate) async fn reset_route_after_wake(
    app: &AppHandle,
    source: &'static str,
    wake_at: Instant,
) {
    let state = app.state::<AppState>();
    // A switch may already be resuming when the wake notification arrives. Wait
    // for that serialized operation to finish, then discard only pre-wake routes.
    let access = tokio::time::timeout(Duration::from_secs(30), state.ddc_access.lock()).await;
    let Ok(_access) = access else {
        tracing::warn!(target: "screenswitch", event = "system_wake_route_reset_deferred", source);
        return;
    };
    {
        let targets = state.targets.lock().await;
        if targets.updated_at.is_some_and(|at| at >= wake_at) {
            tracing::info!(target: "screenswitch", event = "system_wake_route_preserved", source);
            return;
        }
    }
    let previous = state.targets.lock().await.side();
    release_local_route(app, &state).await;
    hide_switch_overlay(app, &state, None).await;
    publish_pairing(app, &state).await;
    tracing::info!(target: "screenswitch", event = "system_wake_route_reset", source, ?previous);
}

pub(crate) fn start_wake_sync(app: &AppHandle) {
    app.state::<AppState>().wake_sync.start(Instant::now());
    crate::physical_input::start();
    tauri::async_runtime::spawn(supervise_wake_sync(app.clone()));
}

async fn supervise_wake_sync(app: AppHandle) {
    let state = app.state::<AppState>();
    loop {
        tokio::time::sleep(Duration::from_millis(180)).await;
        if !state
            .wake_sync
            .ready(Instant::now(), crate::physical_input::last_activity())
            || crate::system_wake::system_asleep()
        {
            continue;
        }
        {
            let Ok(_access) = state.ddc_access.try_lock() else {
                continue;
            };
            let (config, binding) = {
                let store = state.store.lock().await;
                (store.value.config.clone(), store.value.peer_binding.clone())
            };
            let (Some(binding), Some(port)) = (binding, Port::from_config(&config)) else {
                state.wake_sync.invalidate(Instant::now());
                continue;
            };
            let transition = Uuid::new_v4();
            if !state.wake_sync.begin(
                transition,
                Instant::now(),
                SwitchKind::Wake,
                crate::physical_input::last_activity(),
            ) {
                continue;
            }
            sync_local_after_wake(&app, &state, transition, config, binding, port).await;
            state.wake_sync.finish();
        }
        // A simultaneous handoff may hold the lock on the other device. Wait
        // before retrying so its Applied/Synced notice can settle the route.
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

async fn sync_local_after_wake(
    app: &AppHandle,
    state: &AppState,
    transition: Uuid,
    config: Config,
    binding: PeerBinding,
    port: Port,
) {
    let reply = state.lan.request_wake_sync(&binding, transition).await;
    let address = match reply {
        Some((address, true)) => Some(address),
        Some((_, false)) => return,
        None if state.lan.is_peer_online(&binding) => return,
        None => None,
    };
    let result = async {
        if crate::system_wake::display_asleep() {
            if crate::display_wake::prepare(false).await.is_err() {
                return Err("switchLocalWakeFailed".into());
            }
            tokio::time::sleep(crate::display_wake::SETTLE).await;
        }
        // Also write when the record says Local: the monitor may have auto-switched.
        commit_input(state, transition, &config, port.value, port.protocol).await
    }
    .await;
    if let Err(error) = result {
        if let Some(address) = address {
            state
                .lan
                .notify(
                    &binding,
                    address,
                    transition,
                    Phase::Cancel,
                    Side::Local,
                    None,
                )
                .await;
        }
        if error != "switchBusy" && state.wake_sync.should_warn() {
            tracing::warn!(target: "screenswitch", event = "wake_sync_failed", %transition, %error);
            let _ = app.emit_to("main", "switch-warning", "switchWakeSyncFailed");
        }
        return;
    }
    release_local_route(app, state).await;
    record_switch(state, transition, Side::Local).await;
    if let Some(address) = address {
        state
            .lan
            .notify(
                &binding,
                address,
                transition,
                Phase::Synced,
                Side::Local,
                Some(port),
            )
            .await;
    }
    hide_switch_overlay(app, state, None).await;
    publish_pairing(app, state).await;
    tracing::info!(target: "screenswitch", event = "display_synced_to_local_input", %transition);
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingSnapshot {
    local: LanDevice,
    binding: Option<PeerBinding>,
    local_port: Option<Port>,
    peer_effective_power_state: crate::wake_manager::PeerPowerState,
}

async fn pairing_snapshot(state: &AppState) -> PairingSnapshot {
    let store = state.store.lock().await;
    let peer_effective_power_state = store
        .value
        .peer_binding
        .as_ref()
        .map_or(crate::wake_manager::PeerPowerState::Unknown, |binding| {
            state.lan.effective_peer_power_state(binding)
        });
    PairingSnapshot {
        local: state.lan.local().clone(),
        binding: store.value.peer_binding.clone(),
        local_port: Port::from_config(&store.value.config),
        peer_effective_power_state,
    }
}

async fn publish_pairing(app: &AppHandle, state: &AppState) {
    let _ = app.emit_to("main", "pairing-changed", pairing_snapshot(state).await);
    #[cfg(target_os = "macos")]
    crate::tray::invalidate(app);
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
    state.wake_sync.invalidate(Instant::now());
    stop_sharing_and_restore_shortcut(app, state).await;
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
    if notice.phase == Phase::InputStatus {
        let valid_binding = {
            let store = state.store.lock().await;
            store.value.peer_binding.as_ref() == Some(&binding)
        };
        if !valid_binding || !state.lan.accept_ui_notice(&notice) {
            return;
        }
        if let Some(alert) = notice.input_alert {
            if state.targets.lock().await.side() != Some(Side::Peer) {
                show_input_alert_overlay(app, state, alert).await;
            }
        }
        return;
    }
    let _access = state.ddc_access.lock().await;
    let config = {
        let store = state.store.lock().await;
        if store.value.peer_binding.as_ref() != Some(&binding) {
            return;
        }
        store.value.config.clone()
    };
    if notice.phase == Phase::Release {
        if notice.power_state.is_some() || notice.wake_profile.is_some() {
            let mut store = state.store.lock().await;
            if let Some(stored_binding) = store.value.peer_binding.as_mut() {
                if stored_binding.same_pairing(&binding) {
                    if let Some(profile) = notice.wake_profile {
                        stored_binding.wake_profile =
                            Some(crate::wake_manager::merge_wake_profile(
                                stored_binding.wake_profile.as_ref(),
                                profile,
                            ));
                    }
                    if let Some(power_state) = notice.power_state {
                        stored_binding.peer_power_state = Some(power_state);
                        stored_binding.peer_power_updated_ms = Some(
                            std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_millis() as u64,
                        );
                    }
                    let _ = store.save();
                }
            }
        }
        // This release is idempotent and cannot retire any other switch's route.
        if state.targets.lock().await.release_route(notice.transition) {
            stop_sharing_and_restore_shortcut(app, state).await;
            tracing::info!(target: "screenswitch", event = "input_session_peer_released", transition = %notice.transition);
        }
        publish_pairing(app, state).await;
        return;
    }
    let has_claim = state.wake_sync.has_peer(notice.transition, Instant::now());
    let local_target = notice.side.opposite();
    let applied_after_control = notice.phase == Phase::Applied
        && state.targets.lock().await.record
            == Some(SwitchRecord {
                side: local_target,
                transition: notice.transition,
            });
    if !has_claim && !applied_after_control {
        return;
    }
    if !state.lan.accept_ui_notice(&notice) {
        return;
    }
    tracing::info!(target: "screenswitch", event = "switch_notice", transition = %notice.transition,
        phase = ?notice.phase, sender_target = ?notice.side);
    let plan = SwitchPlan::new(Port::from_config(&config), notice.port);
    match notice.phase {
        Phase::Probe
        | Phase::Ready
        | Phase::Wake
        | Phase::WakeReady
        | Phase::WakeFailed
        | Phase::SyncProbe
        | Phase::Busy
        | Phase::InputStatus
        | Phase::Release => {}
        Phase::Waking if notice.side == Side::Local => {
            show_wake_overlay(app, state, notice.transition, &binding.peer.name, false).await;
        }
        Phase::Waking => {}
        Phase::Preview => {
            if let Ok(plan) = plan {
                show_switch_overlay(
                    app,
                    state,
                    notice.transition,
                    OverlayPhase::Preview,
                    &binding,
                    &plan,
                )
                .await;
            }
        }
        Phase::Cancel => {
            state.wake_sync.cancel_peer(notice.transition);
            hide_switch_overlay(app, state, Some(notice.transition)).await;
        }
        Phase::Synced => {
            if notice.side == Side::Local && plan.is_ok() {
                state.wake_sync.cancel_peer(notice.transition);
                record_switch(state, notice.transition, Side::Peer).await;
                stop_sharing_and_restore_shortcut(app, state).await;
                hide_switch_overlay(app, state, None).await;
                publish_pairing(app, state).await;
            }
        }
        Phase::Applied => {
            let Ok(plan) = plan else { return };
            if local_target == Side::Local {
                state.sharing.stop_if_host().await;
                crate::shortcut::set_host_yielded(app, state, false).await;
            }
            state.wake_sync.cancel_peer(notice.transition);
            record_switch(state, notice.transition, local_target).await;
            if !notice.share_input {
                stop_sharing_and_restore_shortcut(app, state).await;
            }
            publish_pairing(app, state).await;
            if local_target == Side::Local {
                show_switch_overlay(
                    app,
                    state,
                    notice.transition,
                    OverlayPhase::Applied,
                    &binding,
                    &plan,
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
    #[serde(flatten)]
    shortcut: crate::shortcut::Status,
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
    let (config, locale, shortcut) = {
        let listener = state.shortcut.lock().await;
        let store = state.store.lock().await;
        (
            store.value.config.clone(),
            store.value.locale.clone(),
            listener.status(store.value.shortcut_enabled),
        )
    };
    let available = state.platform.available().await;
    let autostart = app.autolaunch().is_enabled().unwrap_or(false);
    Ok(StateSnapshot {
        platform: platform(),
        available,
        config,
        autostart,
        shortcut,
        locale,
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
    config
        .shortcut
        .parse::<tauri_plugin_global_shortcut::Shortcut>()
        .map_err(|error| format!("快捷键格式无效 / Invalid shortcut: {error}"))?;

    {
        let _access = state.ddc_access.lock().await;
        let mut store = state.store.lock().await;
        let previous = store.value.clone();
        let same_inputs = same_route(&previous.config, &config);
        store.value.config = config.clone();
        if !same_inputs {
            store.value.last_switch = None;
        }
        if let Some(name) = request.name.filter(|name| !name.trim().is_empty()) {
            store.value.display_name = name;
        } else if previous.config.display_id != config.display_id {
            store.value.display_name.clear();
        }

        if let Some(identity) = request.identity.as_deref() {
            if let Some(local_input) = config.local_input {
                let name = store.value.display_name.clone();
                store.upsert_profile(Profile {
                    identity: identity.to_string(),
                    name,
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
        let shortcut_changed = previous.config.shortcut != config.shortcut;
        drop(store);
        tracing::info!(target: "screenswitch", event = "display_config_saved", protocol = ?config.input_protocol(), input_configured = config.local_input.is_some(), route_changed = !same_inputs);
        if !same_inputs {
            state.wake_sync.invalidate(Instant::now());
            stop_sharing_and_restore_shortcut(&app, &state).await;
            *state.targets.lock().await = SwitchTargets::default();
            hide_switch_overlay(&app, &state, None).await;
        } else if shortcut_changed && state.sharing.health().await != EngineHealth::Stopped {
            stop_sharing_and_restore_shortcut(&app, &state).await;
        }
        publish_pairing(&app, &state).await;
    }

    crate::shortcut::refresh(&app, &state).await?;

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

pub(crate) async fn toggle_side(app: &AppHandle, state: &AppState) -> Result<String, String> {
    let _access = state.ddc_access.lock().await;
    // The direction comes from the most recent successful switch record.
    // Monitor input readback is never used: many displays report wrong values.
    let next = match state.targets.lock().await.side() {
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
    let transition = Uuid::new_v4();
    if !state
        .wake_sync
        .begin(transition, Instant::now(), SwitchKind::Manual, None)
    {
        return Err("switchBusy".into());
    }
    let result = apply_transition(app, state, side, transition).await;
    state.wake_sync.finish();
    if result.is_err() {
        hide_switch_overlay(app, state, Some(transition)).await;
    }
    result
}

async fn apply_transition(
    app: &AppHandle,
    state: &AppState,
    side: Side,
    transition: Uuid,
) -> Result<String, String> {
    let (config, binding, share_input) = {
        let store = state.store.lock().await;
        (
            store.value.config.clone(),
            store.value.peer_binding.clone(),
            store.value.sharing.input,
        )
    };
    tracing::info!(target: "screenswitch", event = "switch_requested", %transition, target_side = ?side);
    let binding = binding.ok_or_else(|| {
        tracing::warn!(target: "screenswitch", event = "switch_blocked", %transition, reason = "unbound");
        "switchUnbound"
    })?;
    let local_port = Port::from_config(&config);
    // A signed live reply with no port means the peer is online but not set up.
    let mut reply = state
        .lan
        .ready_peer(&binding, transition, side, share_input)
        .await;
    let mut wol_attempted = false;
    if reply.is_none() && side == Side::Peer && local_port.is_some() {
        let wol_settings = state.store.lock().await.value.wol.clone();
        show_wake_overlay(app, state, transition, &binding.peer.name, true).await;
        if binding.wol_enabled
            && crate::wake_manager::peer_has_wake_targets(&binding, wol_settings.allow_wifi_wowlan)
        {
            wol_attempted = true;
            reply = crate::wake_manager::wake_peer(
                &state.lan,
                &binding,
                transition,
                side,
                share_input,
                &wol_settings,
            )
            .await;
        } else {
            // Silence cannot distinguish suspend, app exit, and a network fault.
            // Keep the current output and let the user wake the peer while we retry.
            reply = tokio::time::timeout(PEER_WAIT, async {
                loop {
                    tokio::time::sleep(Duration::from_millis(350)).await;
                    if let Some(ready) = state
                        .lan
                        .ready_peer(&binding, transition, side, share_input)
                        .await
                    {
                        break ready;
                    }
                }
            })
            .await
            .ok();
        }
    }
    let Some((address, ready)) = reply else {
        if side == Side::Local {
            let Some(local_port) = local_port else {
                tracing::warn!(target: "screenswitch", event = "switch_blocked", %transition, reason = "peer_offline_missing_local");
                return Err("switchOfflineMissingLocal".into());
            };
            if crate::display_wake::prepare(false).await.is_err() {
                tracing::warn!(target: "screenswitch", event = "display_wake_failed", %transition, peer = false);
                return Err("switchLocalWakeFailed".into());
            }
            tokio::time::sleep(crate::display_wake::SETTLE).await;
            commit_input(
                state,
                transition,
                &config,
                local_port.value,
                local_port.protocol,
            )
            .await?;
            release_local_route(app, state).await;
            record_switch(state, transition, Side::Local).await;
            publish_pairing(app, state).await;
            tracing::info!(target: "screenswitch", event = "switch_completed_offline_local", %transition);
            return Ok("local".into());
        }
        tracing::warn!(target: "screenswitch", event = "switch_blocked", %transition, wol_attempted, reason = "peer_no_signed_reply");
        return Err(if local_port.is_none() {
            "switchOfflineMissingLocal"
        } else if wol_attempted {
            "switchWolFailed"
        } else {
            "switchOffline"
        }
        .into());
    };
    if ready.phase == Phase::Busy {
        return Err("switchBusy".into());
    }
    {
        let mut store = state.store.lock().await;
        if let Some(stored) = store.value.peer_binding.as_mut() {
            if stored.same_pairing(&binding) {
                stored.last_address = Some(address);
                stored.peer_power_state = Some(crate::wake_manager::PeerPowerState::Online);
                stored.peer_power_updated_ms = Some(
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis() as u64,
                );
                let _ = store.save();
            }
        }
    }
    let result =
        apply_ready_transition(app, state, &binding, address, &config, ready, share_input).await;
    if result.is_err() {
        state
            .lan
            .notify(&binding, address, transition, Phase::Cancel, side, None)
            .await;
    }
    result
}

async fn apply_ready_transition(
    app: &AppHandle,
    state: &AppState,
    binding: &PeerBinding,
    address: SocketAddr,
    config: &Config,
    ready: Notice,
    share_input: bool,
) -> Result<String, String> {
    let transition = ready.transition;
    let side = ready.side;
    let local_port = Port::from_config(config);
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
                    Firewall::NotEffective | Firewall::Unverified => "switchDeskflowFirewallCheck",
                }
                .into());
            }
        }
        if side == Side::Local {
            if let Some(issue) = ready.deskflow_firewall {
                tracing::warn!(target: "screenswitch", event = "switch_blocked_by_deskflow_firewall", %transition, ?issue, peer = true);
                return Err(match issue {
                    Firewall::AuthorizationRequired => "switchPeerDeskflowFirewallRequired",
                    Firewall::NotEffective | Firewall::Unverified => {
                        "switchPeerDeskflowFirewallCheck"
                    }
                }
                .into());
            }
        }
    }
    let value = match side {
        Side::Local => plan.local.value,
        Side::Peer => plan.peer_ddc_value,
    };

    // Waking a sleeping display takes seconds; say so on the visible screen.
    let target_asleep = match side {
        Side::Local => crate::system_wake::display_asleep(),
        Side::Peer => ready.display_asleep,
    };
    let waking_start = tokio::time::Instant::now();
    let waking_shown = target_asleep
        && match side {
            Side::Peer => {
                show_wake_overlay(app, state, transition, &binding.peer.name, false).await
            }
            Side::Local => {
                state
                    .lan
                    .notify(binding, address, transition, Phase::Waking, side, None)
                    .await
            }
        };
    if target_asleep {
        tracing::info!(target: "screenswitch", event = "switch_waking_display", %transition, target_side = ?side, shown = waking_shown);
    }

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
                .wake_peer(binding, address, transition, plan.peer.clone())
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
    if waking_shown {
        tokio::time::sleep_until(waking_start + Duration::from_millis(OVERLAY_WAKING_MIN_MS)).await;
    }

    let preview = if side == Side::Peer {
        show_switch_overlay(
            app,
            state,
            transition,
            OverlayPhase::Preview,
            binding,
            &plan,
        )
        .await
    } else {
        state
            .lan
            .notify(
                binding,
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
    commit_input(state, transition, config, value, plan.local.protocol).await?;
    record_switch(state, transition, side).await;
    let notified = state
        .lan
        .notify_with_input(
            binding,
            address,
            transition,
            Phase::Applied,
            side,
            Some(plan.local.clone()),
            share_input && ready.share_input,
        )
        .await;
    tracing::info!(target: "screenswitch", event = "switch_applied_notification", %transition, notified);
    if side == Side::Local {
        show_switch_overlay(
            app,
            state,
            transition,
            OverlayPhase::Applied,
            binding,
            &plan,
        )
        .await;
    }
    publish_pairing(app, state).await;
    if share_input && ready.share_input {
        let target = match side {
            Side::Local => state.lan.local().id,
            Side::Peer => binding.peer.id,
        };
        let route = crate::input_control::negotiate_with_retry(
            app,
            state,
            binding.clone(),
            address,
            transition,
            target,
            plan.local.clone(),
            plan.peer.clone(),
        )
        .await;
        match route {
            Ok(()) => {
                if side == Side::Peer {
                    state.targets.lock().await.desired_input = Some(DesiredInputSession {
                        transition,
                        binding: binding.clone(),
                        peer_address: address,
                        target_id: target,
                        local_port: plan.local,
                        peer_port: plan.peer,
                    });
                }
            }
            Err(error) => {
                stop_sharing_and_restore_shortcut(app, state).await;
                let stage = crate::input_control::failure_stage(&error);
                let reason = error.downcast_ref::<crate::sharing::RouteFailure>();
                tracing::warn!(target: "screenswitch", event = "input_route_unavailable_after_ddc", %transition, ?stage, ?reason);
                if reason == Some(&crate::sharing::RouteFailure::SessionSuperseded) {
                    return Ok(match side {
                        Side::Local => "local",
                        Side::Peer => "peer",
                    }
                    .into());
                }
                let (warning, alert) = match reason {
                    Some(crate::sharing::RouteFailure::MacAccessibility) => {
                        ("shareVideoOnlyMacPermission", InputAlert::MacPermission)
                    }
                    Some(crate::sharing::RouteFailure::SessionSuperseded) => unreachable!(),
                    None if stage == Some(crate::input_control::Stage::PeerAcceptance) => {
                        ("shareVideoOnlyHandshake", InputAlert::Handshake)
                    }
                    None => ("shareVideoOnly", InputAlert::Failed),
                };
                if side == Side::Peer {
                    let peer_addr = state.lan.peer_address(binding).unwrap_or(address);
                    let _ = state
                        .lan
                        .notify_input_alert(binding, peer_addr, alert)
                        .await;
                    if alert != InputAlert::MacPermission {
                        state.targets.lock().await.desired_input = Some(DesiredInputSession {
                            transition,
                            binding: binding.clone(),
                            peer_address: peer_addr,
                            target_id: target,
                            local_port: plan.local,
                            peer_port: plan.peer,
                        });
                    }
                } else {
                    show_input_alert_overlay(app, state, alert).await;
                }
                return Ok(warning.into());
            }
        }
    } else {
        stop_sharing_and_restore_shortcut(app, state).await;
        tracing::info!(target: "screenswitch", event = "input_route_skipped", %transition, local_enabled = share_input, peer_enabled = ready.share_input);
    }
    tracing::info!(target: "screenswitch", event = "switch_completed", %transition, target_side = ?side);
    Ok(match side {
        Side::Local => "local",
        Side::Peer => "peer",
    }
    .into())
}

async fn commit_input(
    state: &AppState,
    transition: Uuid,
    config: &Config,
    value: u16,
    protocol: InputProtocol,
) -> Result<(), String> {
    if crate::system_wake::system_asleep() || !state.wake_sync.commit(transition, Instant::now()) {
        return Err("switchBusy".into());
    }
    tracing::info!(target: "screenswitch", event = "ddc_write_requested", %transition, ?protocol, input_value = value);
    if let Err(error) = state
        .platform
        .input_with_protocol(&config.display_id, value, protocol)
        .await
    {
        tracing::warn!(target: "screenswitch", event = "ddc_write_failed", %transition);
        return Err(format!("{error:#}"));
    }
    tracing::info!(target: "screenswitch", event = "ddc_write_returned_ok", %transition);
    Ok(())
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
    {
        let mut store = state.store.lock().await;
        let previous = std::mem::replace(&mut store.value.locale, locale.clone());
        if let Err(error) = store.save() {
            store.value.locale = previous;
            return Err(format!("{error:#}"));
        }
    }
    crate::tray::refresh_locale(&app, &locale);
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
    fn a_delayed_release_cannot_retire_another_switch() {
        let old = Uuid::new_v4();
        let active = SwitchRecord {
            side: Side::Peer,
            transition: Uuid::new_v4(),
        };
        let mut targets = SwitchTargets {
            record: Some(active),
            ..Default::default()
        };
        assert!(!targets.release_route(old));
        assert!(!targets.route_released);
        assert!(targets.release_route(active.transition));
        assert!(targets.route_released);
        assert!(!targets.release_route(active.transition));
        assert_eq!(targets.record, Some(active));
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
    #[cfg(target_os = "macos")]
    reverse_mouse_scroll: bool,
    #[cfg(target_os = "macos")]
    macos_key_map_enabled: bool,
    #[cfg(target_os = "macos")]
    macos_key_map: crate::sharing::MacosKeyMap,
}

async fn current_sharing(state: &AppState) -> SharingSnapshot {
    let store = state.store.lock().await;
    let binding = store.value.peer_binding.as_ref();
    let peer = binding
        .and_then(|b| state.lan.peer_services(b))
        .map(|(_, settings)| settings);
    SharingSnapshot {
        local: store.value.sharing,
        logs_available: store.value.sharing.diagnostics
            && peer.is_some_and(|settings| settings.diagnostics),
        peer_name: binding.map(|b| b.peer.name.clone()),
        #[cfg(target_os = "macos")]
        reverse_mouse_scroll: store.value.reverse_mouse_scroll,
        #[cfg(target_os = "macos")]
        macos_key_map_enabled: store.value.macos_key_map_enabled,
        #[cfg(target_os = "macos")]
        macos_key_map: store.value.macos_key_map,
    }
}

#[tauri::command]
pub async fn sharing_settings(state: State<'_, AppState>) -> Result<SharingSnapshot, String> {
    Ok(current_sharing(&state).await)
}

#[tauri::command]
pub async fn set_sharing_setting(
    app: AppHandle,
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
        store
            .set_sharing(setting, enabled, state.lan.local().id)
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
        state.targets.lock().await.desired_input = None;
        stop_sharing_and_restore_shortcut(&app, &state).await;
    }
    tracing::info!(target: "screenswitch", event = "sharing_settings_changed", ?setting, enabled);
    Ok(current_sharing(&state).await)
}

#[cfg(target_os = "macos")]
async fn restart_active_sharing_after_setting_change(app: &AppHandle, state: &AppState) {
    if state.sharing.health().await == EngineHealth::Stopped {
        return;
    }
    stop_sharing_and_restore_shortcut(app, state).await;
    let Some(session) = state.targets.lock().await.desired_input.clone() else {
        return;
    };
    let peer_addr = state
        .lan
        .peer_address(&session.binding)
        .unwrap_or(session.peer_address);
    let control = async {
        let control = crate::input_control::Control::prepare(
            app,
            state,
            session.binding.clone(),
            peer_addr,
            session.transition,
            session.target_id,
            session.local_port.clone(),
            session.peer_port.clone(),
        )
        .await?;
        control.finish(&state.lan).await
    }
    .await;
    if let Err(error) = control {
        stop_sharing_and_restore_shortcut(app, state).await;
        if matches!(
            error.downcast_ref::<crate::sharing::RouteFailure>(),
            Some(
                crate::sharing::RouteFailure::MacAccessibility
                    | crate::sharing::RouteFailure::SessionSuperseded
            )
        ) {
            state.targets.lock().await.desired_input = None;
        }
    }
}

#[cfg(target_os = "macos")]
#[tauri::command]
pub async fn set_reverse_mouse_scroll(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<SharingSnapshot, String> {
    if window.label() != "main" {
        return Err("invalid window".into());
    }
    let _switch = state.ddc_access.lock().await;
    state.store.lock().await.set_reverse_mouse_scroll(enabled)?;
    restart_active_sharing_after_setting_change(&app, &state).await;
    tracing::info!(target: "screenswitch", event = "reverse_shared_scroll_changed", enabled);
    Ok(current_sharing(&state).await)
}

#[cfg(target_os = "macos")]
#[tauri::command]
pub async fn set_macos_key_map(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    enabled: bool,
    key_map: crate::sharing::MacosKeyMap,
) -> Result<SharingSnapshot, String> {
    if window.label() != "main" {
        return Err("invalid window".into());
    }
    let _switch = state.ddc_access.lock().await;
    state
        .store
        .lock()
        .await
        .set_macos_key_map(enabled, key_map)?;
    restart_active_sharing_after_setting_change(&app, &state).await;
    tracing::info!(target: "screenswitch", event = "macos_key_map_changed", enabled, ?key_map);
    Ok(current_sharing(&state).await)
}

#[tauri::command]
pub async fn wol_status(
    state: State<'_, AppState>,
) -> Result<crate::wake_manager::WolStatusSnapshot, String> {
    let settings = state.store.lock().await.value.wol.clone();
    let allow_wifi = settings.allow_wifi_wowlan;
    let local = tokio::task::spawn_blocking(move || {
        crate::wake_manager::refresh_local_capability(allow_wifi)
    })
    .await
    .map_err(|error| error.to_string())?;
    Ok(crate::wake_manager::WolStatusSnapshot { settings, local })
}

#[tauri::command]
pub async fn set_wol_settings(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    settings: crate::wake_manager::WolSettings,
) -> Result<crate::wake_manager::WolStatusSnapshot, String> {
    if window.label() != "main" {
        return Err("invalid window".into());
    }
    let saved = state.store.lock().await.set_wol_settings(settings)?;
    let allow_wifi = saved.allow_wifi_wowlan;
    let local = tokio::task::spawn_blocking(move || {
        crate::wake_manager::refresh_local_capability(allow_wifi)
    })
    .await
    .map_err(|error| error.to_string())?;
    tracing::info!(
        target: "screenswitch",
        event = "wol_settings_changed",
        allow_wifi_wowlan = saved.allow_wifi_wowlan,
        has_custom_broadcast = saved.custom_broadcast.is_some(),
        retry_count = saved.retry_count,
        retry_interval_ms = saved.retry_interval_ms
    );
    publish_pairing(&app, &state).await;
    Ok(crate::wake_manager::WolStatusSnapshot {
        settings: saved,
        local,
    })
}

#[tauri::command]
pub async fn set_peer_wol_enabled(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<PairingSnapshot, String> {
    if window.label() != "main" {
        return Err("invalid window".into());
    }
    state.store.lock().await.set_peer_wol_enabled(enabled)?;
    tracing::info!(target: "screenswitch", event = "peer_wol_toggled", enabled);
    publish_pairing(&app, &state).await;
    Ok(pairing_snapshot(&state).await)
}

pub(crate) async fn supervise_host_hotkey_reclaim(app: AppHandle) {
    let state = app.state::<AppState>();
    loop {
        state.sharing.wait_reclaim().await;
        let _access = state.ddc_access.lock().await;
        state.targets.lock().await.desired_input = None;
        stop_sharing_and_restore_shortcut(&app, &state).await;
        let result = apply_side_locked(&app, &state, Side::Local).await;
        crate::desktop::show_switch_feedback(&app, result);
    }
}

/// Keep the Host's input session connected. The session is released only by an
/// explicit event (a user switch, the peer's `Release`, local sleep, sharing
/// disabled), when the peer stops answering signed heartbeats, or when
/// reconnecting keeps failing for `RECONNECT_GIVE_UP`. While the peer still
/// answers heartbeats (for example while its app restarts after an update),
/// failed attempts only back off. Monitor input readback is never consulted.
pub(crate) async fn supervise_input_sharing(app: AppHandle) {
    const RECONNECT_GIVE_UP: Duration = Duration::from_secs(120);
    const MAX_BACKOFF: Duration = Duration::from_secs(5);
    let state = app.state::<AppState>();
    let mut reconnecting = false;
    let mut failures: u32 = 0;
    let mut failing_since: Option<Instant> = None;
    let mut next_attempt = Instant::now();
    loop {
        tokio::time::sleep(Duration::from_millis(900)).await;
        if crate::system_wake::system_asleep() {
            continue;
        }
        let Ok(_guard) = state.ddc_access.try_lock() else {
            continue;
        };
        let session = state.targets.lock().await.desired_input.clone();
        let Some(session) = session else {
            reconnecting = false;
            failures = 0;
            failing_since = None;
            if !state.sharing.holds_host_shortcut().await {
                crate::shortcut::set_host_yielded(&app, &state, false).await;
            }
            continue;
        };
        let allowed = {
            let store = state.store.lock().await;
            store.value.sharing.input
                && store
                    .value
                    .peer_binding
                    .as_ref()
                    .is_some_and(|b| b.same_pairing(&session.binding))
        };
        if !allowed {
            state.targets.lock().await.desired_input = None;
            stop_sharing_and_restore_shortcut(&app, &state).await;
            reconnecting = false;
            failures = 0;
            failing_since = None;
            continue;
        }
        let peer_addr = state
            .lan
            .peer_address(&session.binding)
            .unwrap_or(session.peer_address);
        match state.sharing.health().await {
            EngineHealth::Healthy => {
                failures = 0;
                failing_since = None;
                if reconnecting {
                    reconnecting = false;
                    tracing::info!(target: "screenswitch", event = "input_session_recovered");
                    let _ = state
                        .lan
                        .notify_input_alert(&session.binding, peer_addr, InputAlert::Recovered)
                        .await;
                }
            }
            EngineHealth::NeedsReroute { target } => {
                if state.sharing.route(Uuid::new_v4(), target).await.is_ok() {
                    tracing::info!(target: "screenswitch", event = "input_session_rerouted_after_reconnect");
                    failures = 0;
                    failing_since = None;
                    if reconnecting {
                        reconnecting = false;
                        let _ = state
                            .lan
                            .notify_input_alert(&session.binding, peer_addr, InputAlert::Recovered)
                            .await;
                    }
                }
            }
            EngineHealth::Exited {
                accessibility_denied: true,
            } => {
                state.targets.lock().await.desired_input = None;
                stop_sharing_and_restore_shortcut(&app, &state).await;
                reconnecting = false;
                failures = 0;
                failing_since = None;
                let _ = state
                    .lan
                    .notify_input_alert(&session.binding, peer_addr, InputAlert::MacPermission)
                    .await;
            }
            EngineHealth::Disconnected { elapsed } if elapsed < Duration::from_secs(8) => {}
            EngineHealth::Disconnected { .. }
            | EngineHealth::Exited {
                accessibility_denied: false,
            }
            | EngineHealth::Stopped => {
                let failing = *failing_since.get_or_insert_with(Instant::now);
                let peer_online = state.lan.is_peer_online(&session.binding);
                if !peer_online || failing.elapsed() >= RECONNECT_GIVE_UP {
                    stop_sharing_and_restore_shortcut(&app, &state).await;
                    state.targets.lock().await.desired_input = None;
                    reconnecting = false;
                    failures = 0;
                    failing_since = None;
                    publish_pairing(&app, &state).await;
                    let _ = state
                        .lan
                        .notify_input_alert(&session.binding, peer_addr, InputAlert::Disconnected)
                        .await;
                    tracing::warn!(
                        target: "screenswitch",
                        event = "input_session_released",
                        peer_online
                    );
                    continue;
                }
                if Instant::now() < next_attempt {
                    continue;
                }
                if !reconnecting {
                    reconnecting = true;
                    tracing::warn!(target: "screenswitch", event = "input_session_reconnecting");
                    let _ = state
                        .lan
                        .notify_input_alert(&session.binding, peer_addr, InputAlert::Reconnecting)
                        .await;
                }
                let transition = session.transition;
                let reconnect = async {
                    let control = crate::input_control::Control::prepare(
                        &app,
                        &state,
                        session.binding.clone(),
                        peer_addr,
                        transition,
                        session.target_id,
                        session.local_port.clone(),
                        session.peer_port.clone(),
                    )
                    .await?;
                    control.finish(&state.lan).await
                }
                .await;
                match reconnect {
                    Ok(()) => {
                        reconnecting = false;
                        failures = 0;
                        failing_since = None;
                        next_attempt = Instant::now();
                        tracing::info!(target: "screenswitch", event = "input_session_auto_reconnected", %transition);
                        let _ = state
                            .lan
                            .notify_input_alert(&session.binding, peer_addr, InputAlert::Recovered)
                            .await;
                    }
                    Err(error) => {
                        stop_sharing_and_restore_shortcut(&app, &state).await;
                        match error.downcast_ref::<crate::sharing::RouteFailure>() {
                            Some(&crate::sharing::RouteFailure::SessionSuperseded) => {
                                state.targets.lock().await.desired_input = None;
                                reconnecting = false;
                                failures = 0;
                                failing_since = None;
                                tracing::info!(target: "screenswitch", event = "input_session_superseded", %transition);
                                continue;
                            }
                            Some(&crate::sharing::RouteFailure::MacAccessibility) => {
                                state.targets.lock().await.desired_input = None;
                                reconnecting = false;
                                failures = 0;
                                failing_since = None;
                                let _ = state
                                    .lan
                                    .notify_input_alert(
                                        &session.binding,
                                        peer_addr,
                                        InputAlert::MacPermission,
                                    )
                                    .await;
                                continue;
                            }
                            None => {}
                        }
                        failures = failures.saturating_add(1);
                        let backoff = (Duration::from_millis(1500) * failures).min(MAX_BACKOFF);
                        next_attempt = Instant::now() + backoff;
                        tracing::warn!(
                            target: "screenswitch",
                            event = "input_session_reconnect_failed",
                            %transition,
                            failures,
                            ?backoff
                        );
                    }
                }
            }
        }
    }
}

pub(crate) async fn sync_peer_sharing(
    app: &AppHandle,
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
            Ok(true) => {}
            Ok(false) => return,
            Err(_) => {
                tracing::warn!(target: "screenswitch", event = "sharing_sync_save_failed");
                return;
            }
        }
        previous.input && !store.value.sharing.input
    };
    if stop {
        state.targets.lock().await.desired_input = None;
        stop_sharing_and_restore_shortcut(app, state).await;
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
    window
        .dialog()
        .file()
        .set_title(title)
        .set_parent(&window)
        .set_file_name(if include_peer {
            "ScreenSwitch-local-and-peer.log"
        } else {
            "ScreenSwitch-local.log"
        })
        .add_filter("ScreenSwitch", &["log"])
        .save_file(move |path| {
            let _ = tx.send(path);
        });
    let Some(path) = rx.await.map_err(|_| "logsExportFailed")? else {
        return Ok(false);
    };
    let path = path.into_path().map_err(|_| "logsExportFailed")?;
    check_log_export(&state, include_peer).await?;
    let peer = if include_peer {
        Some(
            crate::peer_services::diagnostics(&state)
                .await
                .map_err(|_| "logsPeerUnavailable")?,
        )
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
        crate::diagnostics::save_export(
            &path,
            &local,
            peer.as_ref().map(|(_, bytes)| bytes.as_slice()),
        )
    })
    .await
    .map_err(|_| "logsExportFailed")?
    .map_err(|_| "logsExportFailed")?;
    Ok(true)
}

#[tauri::command]
pub async fn clear_diagnostics(window: WebviewWindow) -> Result<(), String> {
    if window.label() != "main" {
        return Err("logsClearFailed".into());
    }
    tokio::task::spawn_blocking(crate::diagnostics::clear)
        .await
        .map_err(|_| "logsClearFailed")?
        .map_err(|_| "logsClearFailed".into())
}
