use crate::{
    commands::{self, AppState, Side},
    desktop,
    lan::{PeerInput, Port},
};
use serde::{Deserialize, Serialize};
use std::{
    f32::consts::PI,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use tauri::{
    tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent},
    App, AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, State, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder, WindowEvent,
};

const TRAY_ICON_PNG: &[u8] = include_bytes!("../../icons/tray-macos.png");
const FRAME_SIZE: u32 = 44;
static CLIPBOARD_ANIM_SEQ: AtomicU64 = AtomicU64::new(0);

const PANEL: &str = "tray-panel";
// Include the transparent shadow gutters from mac-tray.css.
const WIDTH: f64 = 274.0 + 2.0 * 10.0;
const VERTICAL_GUTTER: u32 = 5 + 12;
const INITIAL_HEIGHT: u32 = 139 + VERTICAL_GUTTER;

pub(crate) fn setup(app: &App, _locale: &str) -> tauri::Result<()> {
    let panel =
        WebviewWindowBuilder::new(app, PANEL, WebviewUrl::App("index.html?view=tray".into()))
            .title("ScreenSwitch")
            .inner_size(WIDTH, f64::from(INITIAL_HEIGHT))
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
        .icon_templated(tauri::image::Image::from_bytes(TRAY_ICON_PNG)?)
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
        let left = work.origin.x;
        let right = (work.origin.x + work.size.width - WIDTH).max(left);
        let center = frame.origin.x + frame.size.width / 2.0;
        // AppKit frames are already in points on every screen. Tao's logical
        // position uses the same x axis but flips y around the primary height.
        let y = frame.origin.y.min(work.origin.y + work.size.height);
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

#[derive(Clone, Copy)]
enum ShareFrameKind {
    Ring {
        sweep: f32,
    },
    Badge {
        scale: f32,
        check_progress: f32,
        alpha: f32,
    },
}

fn clamp01(value: f32) -> f32 {
    value.clamp(0.0, 1.0)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = clamp01((x - edge0) / (edge1 - edge0));
    t * t * (3.0 - 2.0 * t)
}

fn dist_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let len_sq = vx * vx + vy * vy;
    if len_sq <= f32::EPSILON {
        return ((px - ax).powi(2) + (py - ay).powi(2)).sqrt();
    }
    let t = clamp01(((px - ax) * vx + (py - ay) * vy) / len_sq);
    let qx = ax + vx * t;
    let qy = ay + vy * t;
    ((px - qx).powi(2) + (py - qy).powi(2)).sqrt()
}

fn blend_pixel(dst: &mut [u8], r: u8, g: u8, b: u8, alpha: f32) {
    let src_a = clamp01(alpha);
    if src_a <= 0.0 {
        return;
    }
    let dst_a = dst[3] as f32 / 255.0;
    let out_a = src_a + dst_a * (1.0 - src_a);
    if out_a <= 0.0 {
        dst.copy_from_slice(&[0, 0, 0, 0]);
        return;
    }
    let mix = |sc: u8, dc: u8| -> u8 {
        let num = (sc as f32 / 255.0) * src_a + (dc as f32 / 255.0) * dst_a * (1.0 - src_a);
        ((num / out_a) * 255.0).round().clamp(0.0, 255.0) as u8
    };
    dst[0] = mix(r, dst[0]);
    dst[1] = mix(g, dst[1]);
    dst[2] = mix(b, dst[2]);
    dst[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

fn render_share_frame(kind: ShareFrameKind) -> Vec<u8> {
    let size = FRAME_SIZE as usize;
    let mut rgba = vec![0u8; size * size * 4];
    let center = (size as f32) * 0.5;
    let green = (52u8, 199u8, 89u8);

    match kind {
        ShareFrameKind::Ring { sweep } => {
            let sweep = clamp01(sweep) * 2.0 * PI;
            let ring_radius = 14.5_f32;
            let half_stroke = 1.9_f32;
            for y in 0..size {
                for x in 0..size {
                    let px = x as f32 + 0.5;
                    let py = y as f32 + 0.5;
                    let dx = px - center;
                    let dy = py - center;
                    let r = (dx * dx + dy * dy).sqrt();
                    let ring_dist = (r - ring_radius).abs();
                    let ring_cov =
                        1.0 - smoothstep(half_stroke - 0.7, half_stroke + 0.7, ring_dist);
                    if ring_cov <= 0.0 {
                        continue;
                    }
                    let slot = &mut rgba[(y * size + x) * 4..(y * size + x + 1) * 4];
                    // Neutral track improves contrast on both light and dark menu bars.
                    blend_pixel(slot, 142, 142, 147, ring_cov * 0.35);

                    let mut angle = dy.atan2(dx) + PI * 0.5;
                    if angle < 0.0 {
                        angle += 2.0 * PI;
                    }
                    if angle <= sweep {
                        blend_pixel(slot, green.0, green.1, green.2, ring_cov);
                    }
                    // Rounded leading tip on the sweeping arc.
                    let tip_x = center + ring_radius * (sweep - PI * 0.5).cos();
                    let tip_y = center + ring_radius * (sweep - PI * 0.5).sin();
                    let tip_dist = ((px - tip_x).powi(2) + (py - tip_y).powi(2)).sqrt();
                    let tip_cov = 1.0 - smoothstep(half_stroke - 0.7, half_stroke + 0.7, tip_dist);
                    if tip_cov > 0.0 {
                        blend_pixel(slot, green.0, green.1, green.2, tip_cov);
                    }
                }
            }
        }
        ShareFrameKind::Badge {
            scale,
            check_progress,
            alpha,
        } => {
            let radius = 15.5_f32 * scale;
            let check = clamp01(check_progress);
            let alpha = clamp01(alpha);
            let p0 = (center - 8.2 * scale, center + 0.6 * scale);
            let p1 = (center - 2.3 * scale, center + 6.4 * scale);
            let p2 = (center + 8.6 * scale, center - 5.8 * scale);
            let leg1_len = ((p1.0 - p0.0).powi(2) + (p1.1 - p0.1).powi(2)).sqrt();
            let leg2_len = ((p2.0 - p1.0).powi(2) + (p2.1 - p1.1).powi(2)).sqrt();
            let total_len = leg1_len + leg2_len;
            let drawn = total_len * check;
            let stroke_r = 2.05_f32 * scale;

            for y in 0..size {
                for x in 0..size {
                    let px = x as f32 + 0.5;
                    let py = y as f32 + 0.5;
                    let r = ((px - center).powi(2) + (py - center).powi(2)).sqrt();
                    let circle_cov = 1.0 - smoothstep(radius - 0.8, radius + 0.8, r);
                    if circle_cov <= 0.0 {
                        continue;
                    }
                    let slot = &mut rgba[(y * size + x) * 4..(y * size + x + 1) * 4];
                    blend_pixel(slot, green.0, green.1, green.2, circle_cov * alpha);

                    if drawn > 0.0 {
                        let d1 = if drawn >= leg1_len {
                            dist_segment(px, py, p0.0, p0.1, p1.0, p1.1)
                        } else {
                            let f = drawn / leg1_len;
                            let mx = p0.0 + (p1.0 - p0.0) * f;
                            let my = p0.1 + (p1.1 - p0.1) * f;
                            dist_segment(px, py, p0.0, p0.1, mx, my)
                        };
                        let d2 = if drawn > leg1_len {
                            let f = clamp01((drawn - leg1_len) / leg2_len);
                            let mx = p1.0 + (p2.0 - p1.0) * f;
                            let my = p1.1 + (p2.1 - p1.1) * f;
                            dist_segment(px, py, p1.0, p1.1, mx, my)
                        } else {
                            f32::MAX
                        };
                        let check_cov =
                            1.0 - smoothstep(stroke_r - 0.7, stroke_r + 0.7, d1.min(d2));
                        if check_cov > 0.0 {
                            blend_pixel(slot, 255, 255, 255, check_cov * circle_cov * alpha);
                        }
                    }
                }
            }
        }
    }
    rgba
}

pub(crate) fn notify_clipboard_shared(app: &AppHandle) {
    let seq = CLIPBOARD_ANIM_SEQ.fetch_add(1, Ordering::AcqRel) + 1;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut frames: Vec<ShareFrameKind> = Vec::with_capacity(28);
        for i in 1..=9 {
            let t = i as f32 / 9.0;
            // Ease-out quadratic sweep.
            let sweep = 1.0 - (1.0 - t) * (1.0 - t);
            frames.push(ShareFrameKind::Ring { sweep });
        }
        for i in 1..=7 {
            let t = i as f32 / 7.0;
            let scale = 0.88 + 0.16 * (1.0 - (1.0 - t).powi(2)) - 0.04 * t * t;
            frames.push(ShareFrameKind::Badge {
                scale,
                check_progress: t,
                alpha: 1.0,
            });
        }
        for _ in 0..10 {
            frames.push(ShareFrameKind::Badge {
                scale: 1.0,
                check_progress: 1.0,
                alpha: 1.0,
            });
        }
        for i in 1..=4 {
            let t = i as f32 / 4.0;
            frames.push(ShareFrameKind::Badge {
                scale: 1.0 - 0.22 * t,
                check_progress: 1.0,
                alpha: 1.0 - t,
            });
        }

        for frame in frames {
            if CLIPBOARD_ANIM_SEQ.load(Ordering::Acquire) != seq {
                return;
            }
            if let Some(tray) = app.tray_by_id(super::ID) {
                let image = tauri::image::Image::new_owned(
                    render_share_frame(frame),
                    FRAME_SIZE,
                    FRAME_SIZE,
                );
                let _ = tray.set_icon(Some(image));
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }

        if CLIPBOARD_ANIM_SEQ.load(Ordering::Acquire) == seq {
            if let Some(tray) = app.tray_by_id(super::ID) {
                if let Ok(default_icon) = tauri::image::Image::from_bytes(TRAY_ICON_PNG) {
                    let _ = tray.set_icon_templated(Some(default_icon));
                }
            }
        }
    });
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Snapshot {
    display_name: String,
    local_name: String,
    locale: String,
    #[serde(flatten)]
    shortcut: crate::shortcut::Status,
    local: Option<Port>,
    peer: Option<Peer>,
    last_target: Option<Side>,
}

#[derive(Serialize)]
struct Peer {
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
        // Fall back to the saved display profile's name; the tray never
        // queries the monitor.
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
                name: binding.peer.name.clone(),
                input: state
                    .lan
                    .peer_input(binding)
                    .or_else(|| store.cached_peer_input(binding).cloned()),
            }),
        )
    };
    let last_target = state.targets.lock().await.side();
    Ok(Snapshot {
        display_name,
        local_name: state.lan.local().name.clone(),
        locale,
        shortcut,
        local,
        peer,
        last_target,
    })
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
        .set_size(LogicalSize::new(
            WIDTH,
            f64::from(height.clamp(100 + VERTICAL_GUTTER, 320 + VERTICAL_GUTTER)),
        ))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn share_animation_renders_ring_and_green_checkmark_badge() {
        let ring = render_share_frame(ShareFrameKind::Ring { sweep: 0.75 });
        assert_eq!(ring.len(), (FRAME_SIZE * FRAME_SIZE * 4) as usize);
        let has_green_ring = ring
            .chunks_exact(4)
            .any(|px| px[3] > 180 && px[1] > px[0] && px[1] > px[2]);
        assert!(has_green_ring);

        let badge = render_share_frame(ShareFrameKind::Badge {
            scale: 1.0,
            check_progress: 1.0,
            alpha: 1.0,
        });
        assert_eq!(badge.len(), (FRAME_SIZE * FRAME_SIZE * 4) as usize);
        let has_white_check = badge
            .chunks_exact(4)
            .any(|px| px[0] > 230 && px[1] > 230 && px[2] > 230 && px[3] > 230);
        let has_green_bg = badge
            .chunks_exact(4)
            .any(|px| px[3] > 230 && px[1] > 170 && px[0] < 90);
        assert!(has_white_check);
        assert!(has_green_bg);
    }
}
