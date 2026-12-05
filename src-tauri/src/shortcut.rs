use crate::commands::{self, AppState};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

/// The persisted preference lives in Store; recording is only a temporary
/// suspension. Serialize OS changes so startup, saving and recording cannot
/// install duplicate handlers or undo a change made from the tray.
#[derive(Default)]
pub(crate) struct Listener {
    paused: bool,
    registered: Option<Shortcut>,
}

fn desired(enabled: bool, paused: bool, shortcut: &str) -> Result<Option<Shortcut>, String> {
    if enabled && !paused {
        shortcut.parse().map(Some).map_err(registration_error)
    } else {
        Ok(None)
    }
}

fn registration_error(error: impl std::fmt::Display) -> String {
    tracing::warn!(target: "screenswitch", event = "shortcut_registration_failed");
    format!("快捷键注册失败 / Could not update the global shortcut: {error}")
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Status {
    pub shortcut_enabled: bool,
    pub shortcut_registered: bool,
}

impl Listener {
    pub(crate) fn status(&self, enabled: bool) -> Status {
        Status {
            shortcut_enabled: enabled,
            shortcut_registered: self.registered.is_some(),
        }
    }

    fn apply(&mut self, app: &AppHandle, target: Option<Shortcut>) -> Result<(), String> {
        if self.registered == target {
            return Ok(());
        }
        let plugin = app.global_shortcut();
        if let Some(previous) = self.registered {
            plugin.unregister(previous).map_err(registration_error)?;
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
                .map_err(registration_error)?;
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
    update(app, state, None).await.map(|_| ())
}

async fn update(app: &AppHandle, state: &AppState, paused: Option<bool>) -> Result<bool, String> {
    let mut listener = state.shortcut.lock().await;
    let (enabled, shortcut) = {
        let store = state.store.lock().await;
        (
            store.value.shortcut_enabled,
            store.value.config.shortcut.clone(),
        )
    };
    if let Some(paused) = paused {
        listener.paused = paused;
    }
    let result =
        desired(enabled, listener.paused, &shortcut).and_then(|target| listener.apply(app, target));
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
    update(&app, &state, Some(paused)).await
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
        let target = desired(enabled, listener.paused, &store.value.config.shortcut)?;
        let previous_registration = listener.registered;
        listener.apply(app, target)?;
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
    use super::desired;

    #[test]
    fn resuming_recording_does_not_enable_an_explicitly_disabled_shortcut() {
        let shortcut = "Ctrl+Shift+ArrowRight";
        assert!(desired(false, true, shortcut).unwrap().is_none());
        assert!(desired(false, false, shortcut).unwrap().is_none());
        assert!(desired(true, true, shortcut).unwrap().is_none());
        assert!(desired(true, false, shortcut).unwrap().is_some());
    }
}
