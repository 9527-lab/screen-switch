const ID: &str = "main-tray";

#[cfg(target_os = "macos")]
pub(crate) mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::{
    invalidate, invalidate_peer_input, notify_clipboard_shared, refresh_locale, setup,
};

#[cfg(not(target_os = "macos"))]
mod menu;
#[cfg(not(target_os = "macos"))]
pub(crate) use menu::{refresh_locale, setup};
#[cfg(not(target_os = "macos"))]
pub(crate) fn notify_clipboard_shared(_app: &tauri::AppHandle) {}
