use crate::commands::{self, AppState};
use serde::Serialize;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

const RECLAIM_RETRY_DELAY: Duration = Duration::from_millis(60);
const RECLAIM_MAX_ATTEMPTS: usize = 4;

/// The persisted preference lives in Store; recording and Host Deskflow handoff
/// are temporary OS-level suspensions. Serialize OS changes so startup, saving,
/// recording, and Host sessions never conflict on Win32 RegisterHotKey.
#[derive(Default)]
pub(crate) struct Listener {
    paused: bool,
    host_yielded: bool,
    registered: Option<Shortcut>,
}

fn desired(
    enabled: bool,
    paused: bool,
    host_yielded: bool,
    shortcut: &str,
) -> Result<Option<Shortcut>, String> {
    if enabled && !paused && !host_yielded {
        shortcut
            .parse()
            .map(Some)
            .map_err(format_registration_error)
    } else {
        Ok(None)
    }
}

fn format_registration_error(error: impl std::fmt::Display) -> String {
    format!("快捷键注册失败 / Could not update the global shortcut: {error}")
}

fn log_registration_error(error: String) -> String {
    tracing::warn!(target: "screenswitch", event = "shortcut_registration_failed");
    error
}

async fn retry_on_reclaim<T, E, F>(reclaiming: bool, mut op: F) -> Result<T, E>
where
    F: FnMut() -> Result<T, E>,
{
    let attempts = if reclaiming { RECLAIM_MAX_ATTEMPTS } else { 1 };
    let mut attempt = 0;
    loop {
        attempt += 1;
        match op() {
            Ok(value) => return Ok(value),
            Err(_) if attempt < attempts => {
                tokio::time::sleep(RECLAIM_RETRY_DELAY).await;
            }
            Err(error) => return Err(error),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Status {
    pub shortcut_enabled: bool,
    pub shortcut_registered: bool,
}

impl Listener {
    pub(crate) fn status(&self, enabled: bool) -> Status {
        Status {
            shortcut_enabled: enabled,
            shortcut_registered: self.registered.is_some()
                || (enabled && !self.paused && self.host_yielded),
        }
    }

    fn apply(&mut self, app: &AppHandle, target: Option<Shortcut>) -> Result<(), String> {
        if self.registered == target {
            return Ok(());
        }
        let plugin = app.global_shortcut();
        if let Some(previous) = self.registered {
            plugin
                .unregister(previous)
                .map_err(format_registration_error)?;
            self.registered = None;
        }
        if let Some(shortcut) = target {
            plugin
                .on_shortcut(shortcut, |app, shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        let app = app.clone();
                        let shortcut = *shortcut;
                        tauri::async_runtime::spawn(async move {
                            let state = app.state::<AppState>();
                            if state.shortcut.lock().await.registered == Some(shortcut) {
                                let result = commands::toggle_side(&app, &state).await;
                                crate::desktop::show_switch_feedback(&app, result);
                            }
                        });
                    }
                })
                .map_err(format_registration_error)?;
            self.registered = Some(shortcut);
        }
        Ok(())
    }
}

fn publish(app: &AppHandle, status: &Status) {
    let _ = app.emit_to("main", "shortcut-changed", status);
    #[cfg(target_os = "macos")]
    crate::tray::invalidate(app);
}

pub(crate) async fn refresh(app: &AppHandle, state: &AppState) -> Result<(), String> {
    update(app, state, None, None).await.map(|_| ())
}

pub(crate) async fn set_host_yielded(app: &AppHandle, state: &AppState, yielded: bool) {
    if state.shortcut.lock().await.host_yielded == yielded {
        return;
    }
    let _ = update(app, state, None, Some(yielded)).await;
}

async fn update(
    app: &AppHandle,
    state: &AppState,
    paused: Option<bool>,
    host_yielded: Option<bool>,
) -> Result<bool, String> {
    let mut listener = state.shortcut.lock().await;
    let (enabled, shortcut) = {
        let store = state.store.lock().await;
        (
            store.value.shortcut_enabled,
            store.value.config.shortcut.clone(),
        )
    };
    let was_host_yielded = listener.host_yielded;
    if let Some(paused) = paused {
        listener.paused = paused;
    }
    if let Some(yielded) = host_yielded {
        listener.host_yielded = yielded;
    }
    let reclaiming = was_host_yielded && !listener.host_yielded;
    let result = match desired(enabled, listener.paused, listener.host_yielded, &shortcut) {
        Ok(target) => retry_on_reclaim(reclaiming, || listener.apply(app, target)).await,
        Err(error) => Err(error),
    }
    .map_err(log_registration_error);
    let status = listener.status(enabled);
    publish(app, &status);
    result.map(|_| status.shortcut_registered)
}

#[tauri::command]
pub(crate) async fn set_shortcut_paused(
    app: AppHandle,
    state: State<'_, AppState>,
    paused: bool,
) -> Result<bool, String> {
    update(&app, &state, Some(paused), None).await
}

#[cfg(target_os = "macos")]
pub(crate) async fn set_enabled(
    app: &AppHandle,
    state: &AppState,
    enabled: bool,
) -> Result<(), String> {
    let mut listener = state.shortcut.lock().await;
    let result = {
        let mut store = state.store.lock().await;
        let previous = store.value.shortcut_enabled;
        let target = desired(
            enabled,
            listener.paused,
            listener.host_yielded,
            &store.value.config.shortcut,
        )
        .map_err(log_registration_error)?;
        let previous_registration = listener.registered;
        listener
            .apply(app, target)
            .map_err(log_registration_error)?;
        store.value.shortcut_enabled = enabled;
        if let Err(error) = store.save() {
            store.value.shortcut_enabled = previous;
            let _ = listener.apply(app, previous_registration);
            Err(format!("{error:#}"))
        } else {
            Ok(())
        }
    };
    let status = listener.status(state.store.lock().await.value.shortcut_enabled);
    publish(app, &status);
    result
}

#[cfg(test)]
mod tests {
    use super::{desired, retry_on_reclaim, Listener};

    #[test]
    fn resuming_recording_does_not_enable_an_explicitly_disabled_shortcut() {
        let shortcut = "Ctrl+Shift+ArrowRight";
        assert!(desired(false, true, false, shortcut).unwrap().is_none());
        assert!(desired(false, false, false, shortcut).unwrap().is_none());
        assert!(desired(true, true, false, shortcut).unwrap().is_none());
        assert!(desired(true, false, true, shortcut).unwrap().is_none());
        assert!(desired(true, false, false, shortcut).unwrap().is_some());
    }

    #[test]
    fn host_yield_preserves_registered_status_in_ui_snapshot() {
        let listener = Listener {
            paused: false,
            host_yielded: true,
            registered: None,
        };
        assert!(listener.status(true).shortcut_registered);
        assert!(!listener.status(false).shortcut_registered);
    }

    #[tokio::test]
    async fn reclaim_retries_transient_os_hotkey_release_delay() {
        let mut attempts = 0usize;
        let result = retry_on_reclaim(true, || {
            attempts += 1;
            if attempts < 3 {
                Err("HotKey already registered")
            } else {
                Ok(())
            }
        })
        .await;
        assert_eq!(result, Ok(()));
        assert_eq!(attempts, 3);

        let mut normal_attempts = 0usize;
        let normal = retry_on_reclaim(false, || {
            normal_attempts += 1;
            Err::<(), _>("HotKey already registered")
        })
        .await;
        assert!(normal.is_err());
        assert_eq!(normal_attempts, 1);
    }
}
