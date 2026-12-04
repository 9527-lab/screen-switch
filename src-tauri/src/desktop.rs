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

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            // A second launch (for example double-clicking in Finder) should
            // surface the settings window, unless it is an autostart relaunch.
            if !args.iter().any(|argument| argument == "--autostart") {
                show_window(app);
            }
        }))
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .app_name("ScreenSwitch")
                .arg("--autostart")
                .build(),
        )
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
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
            commands::request_pairing,
            commands::confirm_pairing,
            commands::cancel_pairing,
            commands::unbind_peer,
            commands::set_locale,
            commands::set_shortcut_paused
        ])
        .setup(|app| {
            #[cfg(feature = "diagnostic")]
            match crate::diagnostics::init(&app.path().app_log_dir()?, "off,screenswitch=info") {
                Ok(guard) => {
                    app.manage(guard);
                    tracing::info!(target: "screenswitch", event = "startup", build = env!("CARGO_PKG_VERSION"),
                        platform = std::env::consts::OS, run = %uuid::Uuid::new_v4());
                }
                Err(error) => eprintln!("[screenswitch] 无法启动本地诊断：{error:#}"),
            }

            let resource = if tauri::is_dev() {
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources")
            } else {
                app.path().resource_dir()?.join("resources")
            };

            let platform = Arc::new(Platform::new(resource.clone()));
            let data_dir = app.path().app_data_dir()?;
            let store = Store::load(data_dir.clone())?;
            let lan = Lan::new(DeviceIdentity::load_or_create(
                &data_dir.join("device.json"),
            )?)?;
            // Keep answering retries even if we restarted after sending an ACK.
            let listen_for_peers = store.value.peer_binding.is_some()
                || !store.value.revoked_bindings.is_empty();
            let share_input = store.value.share_input;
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
                shortcut: Arc::new(Mutex::new(initial_shortcut.clone())),
                shortcut_registered: Arc::new(AtomicBool::new(false)),
            };
            app.manage(state);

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

            if listen_for_peers {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let state = handle.state::<AppState>();
                    if let Err(error) = state.lan.start(&handle).await {
                        tracing::warn!(target: "screenswitch", event = "lan_start_failed");
                        eprintln!("[screenswitch] {error:#}");
                    }
                    if share_input && state.lan.start_input(&handle).await.is_err() {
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

            let menu = build_tray_menu(app.handle(), &locale, share_input)?;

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

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("无法启动 DDC Switcher");

    app.run(|_app, event| match event {
        #[cfg(target_os = "macos")]
        tauri::RunEvent::Reopen { .. } => show_window(_app),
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
    #[cfg(target_os = "windows")]
    {
        // Acrylic on a large, moving window is expensive on some Windows builds.
        // Keep it only on the small switch overlay.
        if window.label() != "overlay" {
            return;
        }
        use window_vibrancy::apply_acrylic;
        let tint = if theme == "light" {
            (235, 235, 240, 180)
        } else {
            (24, 24, 24, 160)
        };
        let _ = apply_acrylic(window, Some(tint));
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (window, theme);
    }
}

fn apply_vibrancy(window: &tauri::WebviewWindow) {
    apply_theme(window, "dark");
}

pub(crate) fn show_switch_error(app: &AppHandle, error: String) {
    show_window(app);
    let _ = app.emit_to("main", "switch-error", error);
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
            if let Err(error) = commands::apply_side(app, state.inner(), Side::Local).await {
                show_switch_error(app, error);
            }
        }
        "switch-peer" => {
            let state = app.state::<AppState>();
            if let Err(error) = commands::apply_side(app, state.inner(), Side::Peer).await {
                show_switch_error(app, error);
            }
        }
        #[cfg(all(
            feature = "diagnostic",
            any(target_os = "macos", target_os = "windows")
        ))]
        "diagnostics" => {
            if let Ok(path) = app.path().app_log_dir() {
                #[cfg(target_os = "windows")]
                let opener = "explorer.exe";
                #[cfg(target_os = "macos")]
                let opener = "/usr/bin/open";
                if let Err(error) = std::process::Command::new(opener).arg(&path).spawn() {
                    show_switch_error(app, format!("{}：{error}", path.display()));
                }
            }
        }
        "share-input" => {
            let state = app.state::<AppState>();
            let _access = state.ddc_access.lock().await;
            let (enabled, locale) = {
                let mut store = state.store.lock().await;
                let enabled = !store.value.share_input;
                if enabled && store.value.peer_binding.is_none() {
                    show_switch_error(app, "switchUnbound".into());
                    return;
                }
                if enabled && state.lan.start_input(app).await.is_err() {
                    show_switch_error(app, "shareNotReady".into());
                    return;
                }
                store.value.share_input = enabled;
                if let Err(error) = store.save() {
                    store.value.share_input = !enabled;
                    show_switch_error(app, error.to_string());
                    return;
                }
                (enabled, store.value.locale.clone())
            };
            if !enabled {
                state.sharing.stop().await;
            }
            tracing::info!(target: "screenswitch", event = "input_sharing_setting", enabled);
            refresh_tray_menu(app, &locale, enabled);
        }
        "quit" => {
            app.state::<AppState>().sharing.stop().await;
            app.exit(0);
        }
        _ => {}
    }
}

fn build_tray_menu(
    app: &AppHandle,
    locale: &str,
    share_input: bool,
) -> tauri::Result<Menu<tauri::Wry>> {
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
            &tauri::menu::CheckMenuItem::with_id(
                app,
                "share-input",
                if zh {
                    "键鼠共享预览（使用 Mac 上的键鼠）"
                } else {
                    "Input sharing preview (use the Mac keyboard and mouse)"
                },
                true,
                share_input,
                None::<&str>,
            )?,
            &PredefinedMenuItem::separator(app)?,
            #[cfg(all(
                feature = "diagnostic",
                any(target_os = "macos", target_os = "windows")
            ))]
            &MenuItem::with_id(
                app,
                "diagnostics",
                if zh {
                    "打开诊断日志"
                } else {
                    "Open Diagnostic Logs"
                },
                true,
                None::<&str>,
            )?,
            &quit_item,
        ],
    )
}

pub(crate) fn refresh_tray_menu(app: &AppHandle, locale: &str, share_input: bool) {
    if let Ok(menu) = build_tray_menu(app, locale, share_input) {
        if let Some(tray) = app.tray_by_id("main-tray") {
            let _ = tray.set_menu(Some(menu));
        }
    }
}
