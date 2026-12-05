use crate::{
    commands::{self, AppState, Side},
    desktop,
    lan::{PeerInput, Port},
};
use serde::{Deserialize, Serialize};
use tauri::{
    tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent},
    App, AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, State, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use uuid::Uuid;

const PANEL: &str = "tray-panel";
const WIDTH: f64 = 274.0;
const INITIAL_HEIGHT: f64 = 139.0;
const INSET: f64 = 5.0;

pub(crate) fn setup(app: &App, _locale: &str) -> tauri::Result<()> {
    let panel =
        WebviewWindowBuilder::new(app, PANEL, WebviewUrl::App("index.html?view=tray".into()))
            .title("ScreenSwitch")
            .inner_size(WIDTH, INITIAL_HEIGHT)
            .visible(false)
            .focused(false)
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .always_on_top(true)
            .visible_on_all_workspaces(true)
            .skip_taskbar(true)
            .resizable(false)
            .accept_first_mouse(true)
            .build()?;
    let window = panel.clone();
    panel.on_window_event(move |event| match event {
        WindowEvent::Focused(false) if !window.is_focused().unwrap_or(false) => {
            let _ = window.hide();
        }
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            let _ = window.hide();
        }
        _ => {}
    });

    TrayIconBuilder::with_id(super::ID)
        .icon_templated(tauri::image::Image::from_bytes(include_bytes!(
            "../../icons/tray-macos.png"
        ))?)
        .tooltip("ScreenSwitch")
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left | MouseButton::Right,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                if let Some(panel) = tray.app_handle().get_webview_window(PANEL) {
                    if let Err(error) = toggle_panel(tray, &panel) {
                        tracing::warn!(target: "screenswitch", event = "tray_panel_failed", %error);
                    }
                }
            }
        })
        .build(app)?;
    Ok(())
}

fn toggle_panel(tray: &TrayIcon, panel: &WebviewWindow) -> tauri::Result<()> {
    let anchor = tray.with_inner_tray_icon(|icon| {
        let button = icon
            .ns_status_item()?
            .button(objc2::MainThreadMarker::new()?)?;
        // The tray backend highlights on either mouse-down, but clears it
        // automatically only on left mouse-up when no NSMenu is installed.
        button.highlight(false);
        let window = button.window()?;
        let frame = window.frame();
        let work = window.screen()?.visibleFrame();
        let left = work.origin.x + INSET;
        let right = (work.origin.x + work.size.width - WIDTH - INSET).max(left);
        let center = frame.origin.x + frame.size.width / 2.0;
        // AppKit frames are already in points on every screen. Tao's logical
        // position uses the same x axis but flips y around the primary height.
        let y = frame.origin.y.min(work.origin.y + work.size.height) - INSET;
        Some(LogicalPosition::new(
            (center - WIDTH / 2.0).clamp(left, right),
            core_graphics::display::CGDisplay::main().pixels_high() as f64 - y,
        ))
    })?;
    if panel.is_visible()? {
        return panel.hide();
    }
    if let Some(anchor) = anchor {
        panel.set_position(anchor)?;
    }
    panel.show()?;
    panel.set_focus()?;
    panel.emit_to(PANEL, "tray-opened", ())
}

pub(crate) fn invalidate(app: &AppHandle) {
    let _ = app.emit_to(PANEL, "tray-changed", ());
}

pub(crate) fn invalidate_peer_input(app: &AppHandle) {
    let _ = app.emit_to(PANEL, "tray-peer-input-changed", ());
}

pub(crate) fn refresh_locale(app: &AppHandle, _locale: &str) {
    invalidate(app);
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Snapshot {
    display_name: String,
    locale: String,
    #[serde(flatten)]
    shortcut: crate::shortcut::Status,
    local: Option<Port>,
    peer: Option<Peer>,
    last_target: Option<Side>,
}

#[derive(Serialize)]
struct Peer {
    id: Uuid,
    pairing: Option<Uuid>,
    name: String,
    input: Option<PeerInput>,
}

fn require_panel(window: &WebviewWindow) -> Result<(), String> {
    if window.label() == PANEL {
        Ok(())
    } else {
        Err("Tray panel only".into())
    }
}

#[tauri::command]
pub(crate) async fn tray_snapshot(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<Snapshot, String> {
    require_panel(&window)?;
    let (display_name, locale, shortcut, local, peer) = {
        let listener = state.shortcut.lock().await;
        let store = state.store.lock().await;
        let stored = &store.value;
        // Earlier versions stored the Mac display UUID as the profile identity.
        // Reuse its name without a monitor query or a settings migration.
        let display_name = if stored.display_name.is_empty() {
            store
                .profile_for(&stored.config.display_id)
                .map(|profile| profile.name.clone())
                .unwrap_or_default()
        } else {
            stored.display_name.clone()
        };
        (
            display_name,
            stored.locale.clone(),
            listener.status(stored.shortcut_enabled),
            Port::from_config(&stored.config),
            stored.peer_binding.as_ref().map(|binding| Peer {
                id: binding.peer.id,
                pairing: binding.pairing_id,
                name: binding.peer.name.clone(),
                input: state.lan.peer_input(binding),
            }),
        )
    };
    let last_target = state.targets.lock().await.paired;
    Ok(Snapshot {
        display_name,
        locale,
        shortcut,
        local,
        peer,
        last_target,
    })
}

#[tauri::command]
pub(crate) async fn tray_legacy_peer_input(
    window: WebviewWindow,
    state: State<'_, AppState>,
    id: Uuid,
    pairing: Option<Uuid>,
) -> Result<Option<PeerInput>, String> {
    require_panel(&window)?;
    let Some(binding) = state
        .store
        .lock()
        .await
        .value
        .peer_binding
        .clone()
        .filter(|binding| binding.peer.id == id && binding.pairing_id == pairing)
    else {
        return Ok(None);
    };
    if let Some(input) = state.lan.peer_input(&binding) {
        return Ok(Some(input));
    }
    // Mixed versions can still read a signed Ready reply. Keep an explicit
    // "no port configured" distinct from a timeout and never use this cache
    // to authorize a switch.
    let reply = state
        .lan
        .ready_peer(&binding, Uuid::new_v4(), Side::Peer, false)
        .await;
    let store = state.store.lock().await;
    if !store
        .value
        .peer_binding
        .as_ref()
        .is_some_and(|current| current.same_pairing(&binding))
    {
        return Ok(None);
    }
    Ok(state
        .lan
        .peer_input(&binding)
        .or_else(|| reply.map(|(_, reply)| PeerInput { port: reply.port })))
}

#[tauri::command]
pub(crate) async fn tray_set_shortcut(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<(), String> {
    require_panel(&window)?;
    crate::shortcut::set_enabled(&app, &state, enabled).await
}

#[tauri::command]
pub(crate) async fn tray_switch(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    target: Side,
) -> Result<String, String> {
    require_panel(&window)?;
    commands::apply_side(&app, &state, target).await
}

#[tauri::command]
pub(crate) fn tray_resize(window: WebviewWindow, height: u32) -> Result<(), String> {
    require_panel(&window)?;
    window
        .set_size(LogicalSize::new(WIDTH, f64::from(height.clamp(100, 320))))
        .map_err(|error| error.to_string())
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Action {
    Hide,
    Settings,
    Quit,
}

#[tauri::command]
pub(crate) async fn tray_action(
    window: WebviewWindow,
    app: AppHandle,
    action: Action,
) -> Result<(), String> {
    require_panel(&window)?;
    window.hide().map_err(|error| error.to_string())?;
    match action {
        Action::Hide => {}
        Action::Settings => desktop::open_settings(&app),
        Action::Quit => desktop::quit(&app).await,
    }
    Ok(())
}
