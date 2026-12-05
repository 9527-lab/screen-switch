use crate::{
    commands::{self, AppState, Side},
    device::DeviceIdentity,
    lan::Lan,
    platform::Platform,
    store::Store,
};
use std::sync::{atomic::AtomicBool, Arc};
use tauri::{
    menu::{IconMenuItemBuilder, Menu, MenuItem, NativeIcon, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder,
};

type Mutex<T> = tokio::sync::Mutex<T>;
const AUTOSTART_ARG: &str = "--autostart";

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            // A second launch (for example double-clicking in Finder) should
            // surface the settings window, unless it is an autostart relaunch.
            if !args.iter().skip(1).any(|argument| argument == AUTOSTART_ARG) {
                open_settings(app);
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
            commands::set_shortcut_paused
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
            let log_dir = app.path().app_log_dir()?;
            if crate::diagnostics::init(&log_dir, store.value.sharing.diagnostics).is_err() {
                eprintln!("[screenswitch] Could not initialize diagnostics");
            }
            tracing::info!(target: "screenswitch", event = "startup", build = env!("CARGO_PKG_VERSION"), platform = std::env::consts::OS, arch = std::env::consts::ARCH, autostart, paired = store.value.peer_binding.is_some(), input = store.value.sharing.input, clipboard = store.value.sharing.clipboard);
            let lan = Lan::new(DeviceIdentity::load_or_create(&data_dir.join("device.json"))?)?;
            // Keep answering retries even if we restarted after sending an ACK.
            let listen_for_peers = store.value.peer_binding.is_some()
                || !store.value.revoked_bindings.is_empty();
            let initial_shortcut = store.value.config.shortcut.clone();
            let locale = store.value.locale.clone();
            let store = Arc::new(Mutex::new(store));

            let state = AppState {
                platform,
                store,
                lan,
                targets: Mutex::default(),
                ddc_access: Mutex::new(()),
                sharing: crate::sharing::Sharing::new(data_dir.join("input-engine"), resource.join("deskflow")),
                overlay_transition: Mutex::new(None),
                clipboard: Default::default(),
                shortcut: Arc::new(Mutex::new(initial_shortcut.clone())),
                shortcut_registered: Arc::new(AtomicBool::new(false)),
            };
            app.manage(state);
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
                    .inner_size(460.0, 180.0)
                    .min_inner_size(320.0, 128.0)
                    .visible(false)
                    .decorations(false)
                    // On Windows, WebView2 supplies the transparent backing;
                    // the renderer paints only the rounded card.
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
            apply_vibrancy(&overlay);

            tauri::async_runtime::spawn(crate::peer_services::run(app.handle().clone()));
            tauri::async_runtime::spawn(crate::peer_services::clipboard(app.handle().clone()));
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

            let menu = build_tray_menu(app.handle(), &locale)?;

            #[cfg(target_os = "macos")]
            let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray-macos.png"))?;
            #[cfg(not(target_os = "macos"))]
            let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray-color.png"))?;

            TrayIconBuilder::with_id("main-tray")
                .icon_templated(icon)
                .tooltip("ScreenSwitch")
                .menu(&menu)
                .show_menu_on_left_click(cfg!(target_os = "linux"))
                .on_tray_icon_event(|tray, event| {
                    if matches!(
                        event,
                        TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        }
                    ) {
                        show_window(tray.app_handle());
                    }
                })
                .build(app)?;

            app.on_menu_event(|app, event| {
                let id = event.id().as_ref().to_owned();
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    handle_menu_action(&handle, &id).await;
                });
            });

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
            let shortcut = initial_shortcut;
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                if let Err(error) = commands::register_shortcut(
                    &handle,
                    handle.state::<AppState>().inner(),
                    &shortcut,
                )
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
        tauri::RunEvent::Reopen { .. } => open_settings(_app),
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
        Ok(warning) if matches!(warning.as_str(), "shareVideoOnly" | "shareVideoOnlyMacPermission" | "shareVideoOnlyHandshake") => {
            // Don't steal focus just after switching to the other computer.
            let _ = app.emit_to("main", "switch-warning", warning);
        }
        Ok(_) => {}
    }
}

fn show_window(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn open_settings(app: &AppHandle) {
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

async fn handle_menu_action(app: &AppHandle, id: &str) {
    match id {
        "show" => show_window(app),
        "switch-local" => {
            let state = app.state::<AppState>();
            show_switch_feedback(app, commands::apply_side(app, state.inner(), Side::Local).await);
        }
        "switch-peer" => {
            let state = app.state::<AppState>();
            show_switch_feedback(app, commands::apply_side(app, state.inner(), Side::Peer).await);
        }
        "quit" => {
            app.state::<AppState>().sharing.stop().await;
            app.exit(0);
        }
        _ => {}
    }
}

fn build_tray_menu(app: &AppHandle, locale: &str) -> tauri::Result<Menu<tauri::Wry>> {
    let zh = locale != "en-US";

    let show_item = MenuItem::with_id(
        app,
        "show",
        if zh { "打开设置" } else { "Open Settings" },
        true,
        None::<&str>,
    )?;
    let local_item = IconMenuItemBuilder::with_id(
        "switch-local",
        if zh {
            "切换到本机"
        } else {
            "Switch to This Computer"
        },
    )
    .native_icon(NativeIcon::Computer)
    .build(app)?;
    let peer_item = IconMenuItemBuilder::with_id(
        "switch-peer",
        if zh {
            "切换到绑定设备"
        } else {
            "Switch to Paired Device"
        },
    )
    .native_icon(NativeIcon::Computer)
    .build(app)?;
    let quit_item = MenuItem::with_id(
        app,
        "quit",
        if zh { "退出" } else { "Quit" },
        true,
        None::<&str>,
    )?;

    Menu::with_items(
        app,
        &[
            &show_item,
            &PredefinedMenuItem::separator(app)?,
            &local_item,
            &peer_item,
            &quit_item,
        ],
    )
}

pub(crate) fn refresh_tray_menu(app: &AppHandle, locale: &str) {
    if let Ok(menu) = build_tray_menu(app, locale) {
        if let Some(tray) = app.tray_by_id("main-tray") {
            let _ = tray.set_menu(Some(menu));
        }
    }
}
