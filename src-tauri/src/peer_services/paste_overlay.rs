//! A non-activating HUD owned by the receiving device. It does not share the
//! display-switch window or its dismissal timer.
use serde::Serialize;
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};
use uuid::Uuid;

const LABEL: &str = "paste-overlay";
const EVENT: &str = "clipboard-paste-status";
const UPDATE_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Serialize)]
#[serde(tag = "phase", rename_all = "camelCase")]
pub(crate) enum Status {
    Preparing,
    Receiving { percent: u8 },
    Finalizing,
    Completed,
    Ready,
    Failed,
}

#[derive(Default)]
struct Active(Mutex<Option<(Uuid, Status)>>);

pub(crate) fn setup(app: &tauri::App) -> tauri::Result<()> {
    app.manage(Active::default());
    let window = WebviewWindowBuilder::new(
        app,
        LABEL,
        WebviewUrl::App("index.html?view=paste-overlay".into()),
    )
    .title("ScreenSwitch")
    .inner_size(460.0, 144.0)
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
    .build()?;
    window.set_ignore_cursor_events(true)
}

#[tauri::command]
pub(crate) fn clipboard_paste_status(window: WebviewWindow) -> Option<Status> {
    // Read-only snapshot in case a paste starts while this webview mounts.
    if window.label() != LABEL {
        return None;
    }
    window
        .state::<Active>()
        .0
        .lock()
        .unwrap()
        .map(|(_, status)| status)
}

fn position(window: &WebviewWindow) {
    let monitor = window
        .cursor_position()
        .ok()
        .and_then(|p| window.monitor_from_point(p.x, p.y).ok().flatten())
        .or_else(|| window.primary_monitor().ok().flatten());
    if let (Some(monitor), Ok(size)) = (monitor, window.outer_size()) {
        let area = monitor.work_area();
        let gap = (16.0 * monitor.scale_factor()).round() as i32;
        let x = area.position.x + (area.size.width.saturating_sub(size.width) / 2) as i32;
        let y =
            area.position.y + (area.size.height.saturating_sub(size.height) as i32 - gap).max(0);
        let _ = window.set_position(PhysicalPosition::new(x, y));
    }
}

pub(super) struct Transfer<'a> {
    app: &'a AppHandle,
    id: Uuid,
    total: u64,
    last: Option<(Instant, u8)>,
    finalizing: bool,
}

impl<'a> Transfer<'a> {
    pub(super) fn begin(app: &'a AppHandle, total: u64) -> Self {
        let transfer = Self {
            app,
            id: Uuid::new_v4(),
            total,
            last: None,
            finalizing: false,
        };
        transfer.update(Status::Preparing);
        transfer
    }

    pub(super) fn written(&mut self, bytes: u64) {
        if bytes >= self.total {
            self.finalize();
            return;
        }
        let percent = (bytes * 100 / self.total) as u8;
        let now = Instant::now();
        if self.last.is_none_or(|(time, previous)| {
            percent != previous && now.duration_since(time) >= UPDATE_INTERVAL
        }) {
            self.last = Some((now, percent));
            self.update(Status::Receiving { percent });
        }
    }

    pub(super) fn finalize(&mut self) {
        if !self.finalizing {
            self.finalizing = true;
            self.update(Status::Finalizing);
        }
    }

    pub(super) fn finish(self, result: &anyhow::Result<bool>) {
        let (status, seconds) = match result {
            Ok(true) => (Status::Completed, 2),
            Ok(false) => (Status::Ready, 5),
            Err(_) => (Status::Failed, 5),
        };
        self.update(status);
        let (app, id) = (self.app.clone(), self.id);
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(seconds)).await;
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                let state = handle.state::<Active>();
                let mut active = state.0.lock().unwrap();
                if active.is_some_and(|(current, _)| current == id) {
                    *active = None;
                    drop(active);
                    if let Some(window) = handle.get_webview_window(LABEL) {
                        let _ = window.hide();
                        let _ = handle.emit_to(LABEL, EVENT, None::<Status>);
                    }
                }
            });
        });
    }

    fn update(&self, status: Status) {
        let (app, id) = (self.app.clone(), self.id);
        // Serialize state changes, visibility and timeout handling on the UI thread.
        let _ = self.app.run_on_main_thread(move || {
            let Some(window) = app.get_webview_window(LABEL) else {
                return;
            };
            let state = app.state::<Active>();
            let mut active = state.0.lock().unwrap();
            let starting = matches!(status, Status::Preparing);
            if !starting && !active.is_some_and(|(current, _)| current == id) {
                return;
            }
            *active = Some((id, status));
            drop(active);
            let _ = app.emit_to(LABEL, EVENT, status);
            if starting {
                position(&window);
                let _ = window.show();
            }
        });
    }
}
