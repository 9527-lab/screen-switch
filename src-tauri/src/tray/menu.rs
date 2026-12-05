use crate::{
    commands::{self, AppState, Side},
    desktop,
};
use tauri::{
    menu::{IconMenuItemBuilder, Menu, MenuItem, NativeIcon, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    App, AppHandle, Manager,
};

pub(crate) fn setup(app: &App, locale: &str) -> tauri::Result<()> {
    let menu = build_tray_menu(app.handle(), locale)?;
    TrayIconBuilder::with_id(super::ID)
        .icon_templated(tauri::image::Image::from_bytes(include_bytes!(
            "../../icons/tray-color.png"
        ))?)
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
                desktop::show_window(tray.app_handle());
            }
        })
        .on_menu_event(|app, event| {
            let id = event.id().as_ref().to_owned();
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                handle_menu_action(&app, &id).await;
            });
        })
        .build(app)?;
    Ok(())
}

async fn handle_menu_action(app: &AppHandle, id: &str) {
    match id {
        "show" => desktop::show_window(app),
        "switch-local" => {
            let state = app.state::<AppState>();
            desktop::show_switch_feedback(
                app,
                commands::apply_side(app, state.inner(), Side::Local).await,
            );
        }
        "switch-peer" => {
            let state = app.state::<AppState>();
            desktop::show_switch_feedback(
                app,
                commands::apply_side(app, state.inner(), Side::Peer).await,
            );
        }
        "quit" => desktop::quit(app).await,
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

pub(crate) fn refresh_locale(app: &AppHandle, locale: &str) {
    if let Ok(menu) = build_tray_menu(app, locale) {
        if let Some(tray) = app.tray_by_id(super::ID) {
            let _ = tray.set_menu(Some(menu));
        }
    }
}
