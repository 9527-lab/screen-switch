use crate::{
    commands::{self, AppState},
    device::DeviceIdentity,
    lan::Lan,
    platform::Platform,
    store::Store,
};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

type Mutex<T> = tokio::sync::Mutex<T>;
const AUTOSTART_ARG: &str = "--autostart";

#[cfg(windows)]
pub fn maybe_run_windows_cli() -> Option<i32> {
    crate::windows_service::maybe_run_cli()
}

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            // A second launch (for example double-clicking in Finder) should
            // surface the main switch view, unless it is an autostart relaunch.
            if !args.iter().skip(1).any(|argument| argument == AUTOSTART_ARG) {
                open_main(app);
            }
        }))
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .app_name("ScreenSwitch")
                .arg(AUTOSTART_ARG)
                .build(),
        )
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            commands::state,
            crate::peer_services::paste_overlay::clipboard_paste_status,
            commands::scan_displays,
            commands::detect,
            commands::save,
            commands::switch,
            commands::toggle,
            commands::set_autostart,
            commands::set_theme,
            commands::pairing_state,
            commands::lan_panel,
            commands::sharing_settings,
            commands::set_sharing_setting,
            #[cfg(target_os = "macos")]
            commands::set_reverse_mouse_scroll,
            #[cfg(target_os = "macos")]
            commands::set_macos_key_map,
            #[cfg(any(windows, target_os = "macos"))]
            commands::wol_status,
            #[cfg(any(windows, target_os = "macos"))]
            commands::set_wol_enabled,
            crate::permissions::permission_status,
            crate::permissions::open_permission_settings,
            crate::permissions::guide_mac_permission,
            crate::permissions::authorize_windows_firewall,
            crate::permissions::permission_resume,
            commands::export_diagnostics,
            commands::clear_diagnostics,
            commands::request_pairing,
            commands::confirm_pairing,
            commands::cancel_pairing,
            commands::unbind_peer,
            commands::set_locale,
            crate::shortcut::set_shortcut_paused,
            #[cfg(target_os = "macos")]
            crate::tray::macos::tray_snapshot,
            #[cfg(target_os = "macos")]
            crate::tray::macos::tray_set_shortcut,
            #[cfg(target_os = "macos")]
            crate::tray::macos::tray_switch,
            #[cfg(target_os = "macos")]
            crate::tray::macos::tray_resize,
            #[cfg(target_os = "macos")]
            crate::tray::macos::tray_action,
        ])
        .setup(|app| {
            let resource = if tauri::is_dev() {
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources")
            } else {
                app.path().resource_dir()?.join("resources")
            };

            let platform = Arc::new(Platform::new(resource.clone()));
            let data_dir = app.path().app_data_dir()?;
            let store = Store::load(data_dir.clone())?;
            let autostart = std::env::args_os().skip(1).any(|arg| arg == AUTOSTART_ARG);
            #[cfg(windows)]
            let input_enabled = store.value.sharing.input;
            let log_dir = app.path().app_log_dir()?;
            if crate::diagnostics::init(&log_dir, store.value.sharing.diagnostics).is_err() {
                eprintln!("[screenswitch] Could not initialize diagnostics");
            }
            tracing::info!(target: "screenswitch", event = "startup", build = env!("CARGO_PKG_VERSION"), platform = std::env::consts::OS, arch = std::env::consts::ARCH, autostart, paired = store.value.peer_binding.is_some(), input = store.value.sharing.input, clipboard = store.value.sharing.clipboard);
            let lan = Lan::new(DeviceIdentity::load_or_create(&data_dir.join("device.json"))?)?;
            // Keep answering retries even if we restarted after sending an ACK.
            let listen_for_peers = store.value.peer_binding.is_some()
                || !store.value.revoked_bindings.is_empty();
            let locale = store.value.locale.clone();
            let last_switch = store.value.last_switch;
            let store = Arc::new(Mutex::new(store));

            let state = AppState {
                platform,
                store,
                lan,
                targets: Mutex::new(commands::SwitchTargets { record: last_switch, ..Default::default() }),
                ddc_access: Mutex::new(()),
                sharing: crate::sharing::Sharing::new(data_dir.join("input-engine"), resource.join("deskflow")),
                overlay_transition: Mutex::new(None),
                wake_sync: Default::default(),
                clipboard: Default::default(),
                shortcut: Mutex::default(),
            };
            app.manage(state);
            #[cfg(windows)]
            if input_enabled {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let state = handle.state::<AppState>();
                    let _ = state.sharing.ensure_windows_service_ready().await;
                });
            }
            commands::start_wake_sync(app.handle());
            crate::system_wake::start(app.handle());
            #[cfg(target_os = "macos")]
            if !autostart {
                if let Some(permission) = crate::permissions::take_permission_resume(&data_dir) {
                    tracing::info!(target: "screenswitch", event = "permission_guide_resumed", ?permission);
                    app.manage(crate::permissions::PermissionResume(permission));
                }
            }

            // Native background material (frosted glass) behind the webview.
            if let Some(window) = app.get_webview_window("main") {
                apply_vibrancy(&window);
            }

            // A tiny, frameless, always-on-top overlay used to show a
            // Command+Tab style preview before the display changes input.
            let overlay =
                WebviewWindowBuilder::new(app, "overlay", WebviewUrl::App("index.html".into()))
                    .title("ScreenSwitch")
                    .inner_size(520.0, 210.0)
                    .min_inner_size(320.0, 128.0)
                    .visible(false)
                    .decorations(false)
                    // Keep the outer window completely transparent on both macOS
                    // and Windows so only the rounded HUD card is painted.
                    .transparent(true)
                    .always_on_top(true)
                    .skip_taskbar(true)
                    .resizable(false)
                    .focusable(false)
                    .focused(false)
                    .shadow(false)
                    .center()
                    .initialization_script("window.__DDC_OVERLAY__ = true;")
                    .build()?;
            let _ = overlay.set_ignore_cursor_events(true);
            crate::peer_services::paste_overlay::setup(app)?;

            tauri::async_runtime::spawn(crate::peer_services::run(app.handle().clone()));
            tauri::async_runtime::spawn(crate::peer_services::clipboard(app.handle().clone()));
            tauri::async_runtime::spawn(crate::commands::supervise_input_sharing(
                app.handle().clone(),
            ));
            tauri::async_runtime::spawn(crate::commands::supervise_host_hotkey_reclaim(
                app.handle().clone(),
            ));
            if listen_for_peers {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let state = handle.state::<AppState>();
                    if let Err(error) = state.lan.start(&handle).await {
                        tracing::warn!(target: "screenswitch", event = "lan_start_failed");
                        eprintln!("[screenswitch] {error:#}");
                    }
                    if state.lan.start_input(&handle).await.is_err() {
                        tracing::warn!(target: "screenswitch", event = "input_listener_failed");
                    }
                });
            }

            #[cfg(target_os = "macos")]
            {
                // Silent launch: stay out of the Dock and Cmd+Tab until the
                // user explicitly opens the settings window.
                app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            }

            crate::tray::setup(app, &locale)?;

            if let Some(window) = app.get_webview_window("main") {
                let handle = app.handle().clone();
                window.on_window_event(move |event| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        hide_to_tray(&handle);
                    }
                });
            }

            // Explicit launches open settings, including macOS permission
            // relaunches. Only a login launch stays in the tray.
            if !autostart {
                let handle = app.handle().clone();
                app.run_on_main_thread(move || show_window(&handle))?;
            }

            // Register the configured switch shortcut in the background. The
            // global-shortcut plugin dispatches its OS registration to the main
            // thread, so it must run after the event loop has started; a
            // synchronous `block_on` here can deadlock the setup thread on macOS.
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                if let Err(error) = crate::shortcut::refresh(&handle, &handle.state::<AppState>())
                .await
                {
                    eprintln!("[screenswitch] 初始快捷键注册失败：{error}");
                }
            });

            tracing::info!(target: "screenswitch", event = "startup_ready");
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("无法启动 ScreenSwitch");

    app.run(|_app, event| match event {
        #[cfg(target_os = "macos")]
        tauri::RunEvent::Reopen { .. } => open_main(_app),
        tauri::RunEvent::Exit => crate::peer_services::shutdown(),
        _ => {}
    });
}

/// Applies the requested appearance to the native window material. This keeps
/// the Liquid Glass effect in sync with the renderer's Light / Dark / System
/// theme selection.
pub fn apply_theme(window: &tauri::WebviewWindow, theme: &str) {
    #[cfg(target_os = "macos")]
    {
        use window_vibrancy::{apply_vibrancy, NSVisualEffectMaterial, NSVisualEffectState};
        let material = if theme == "light" {
            NSVisualEffectMaterial::UnderWindowBackground
        } else {
            NSVisualEffectMaterial::HudWindow
        };
        let _ = apply_vibrancy(
            window,
            material,
            Some(NSVisualEffectState::Active),
            Some(14.0),
        );
    }
    // Windows Acrylic fills the entire HWND, including the transparent area
    // outside the overlay card. Leave the native material disabled there.
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, theme);
    }
}

fn apply_vibrancy(window: &tauri::WebviewWindow) {
    apply_theme(window, "dark");
}

pub(crate) fn show_switch_feedback(app: &AppHandle, result: Result<String, String>) {
    match result {
        Err(error) => {
            show_window(app);
            let _ = app.emit_to("main", "switch-error", error);
        }
        Ok(warning)
            if matches!(
                warning.as_str(),
                "shareVideoOnly"
                    | "shareVideoOnlyMacPermission"
                    | "shareVideoOnlyHandshake"
                    | "inputShareDisconnected"
            ) =>
        {
            // Don't steal focus just after switching to the other computer.
            let _ = app.emit_to("main", "switch-warning", warning);
        }
        Ok(_) => {}
    }
}

fn ensure_window_on_screen(window: &tauri::WebviewWindow) {
    let (Ok(pos), Ok(size), Ok(monitors)) = (
        window.outer_position(),
        window.outer_size(),
        window.available_monitors(),
    ) else {
        let _ = window.center();
        return;
    };
    if size.width == 0 || size.height == 0 || pos.x <= -16_000 || pos.y <= -16_000 {
        let _ = window.center();
        return;
    }
    if monitors.is_empty() {
        return;
    }
    let right = pos.x.saturating_add(size.width as i32);
    let bottom = pos.y.saturating_add(size.height as i32);
    let visible = monitors.iter().any(|monitor| {
        let area = monitor.work_area();
        let area_right = area.position.x.saturating_add(area.size.width as i32);
        let area_bottom = area.position.y.saturating_add(area.size.height as i32);
        let overlap_w = right.min(area_right) - pos.x.max(area.position.x);
        let overlap_h = bottom.min(area_bottom) - pos.y.max(area.position.y);
        overlap_w >= 120 && overlap_h >= 80
    });
    if !visible {
        let _ = window.center();
    }
}

pub(crate) fn show_window(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        ensure_window_on_screen(&window);
        let _ = window.show();
        let _ = window.set_focus();
        #[cfg(windows)]
        if !window.is_focused().unwrap_or(false) {
            let _ = window.set_always_on_top(true);
            let _ = window.set_always_on_top(false);
            let _ = window.set_focus();
        }
        let _ = app.emit_to("main", "panel-opened", ());
    }
}

pub(crate) fn open_main(app: &AppHandle) {
    let _ = app.emit_to("main", "open-main", ());
    show_window(app);
}

#[cfg(target_os = "macos")]
pub(crate) fn open_settings(app: &AppHandle) {
    let _ = app.emit_to("main", "open-settings", ());
    show_window(app);
}

fn hide_to_tray(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
}

pub(crate) async fn quit(app: &AppHandle) {
    app.state::<AppState>().sharing.stop().await;
    crate::peer_services::shutdown();
    app.exit(0);
}
