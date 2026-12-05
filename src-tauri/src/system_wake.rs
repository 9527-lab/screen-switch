//! Reset ScreenSwitch's in-memory input route after the computer wakes.
//!
//! Deskflow and the display can resume with different ideas about which host
//! owns input. Keeping the old route is unsafe: the first switch after wake
//! can target the computer that was active before sleep instead of the screen
//! the user is looking at.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::AppHandle;

const WAKE_RESET_DEDUPE: Duration = Duration::from_secs(2);
static LAST_RESET: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();

fn schedule(app: &AppHandle, source: &'static str) {
    let now = Instant::now();
    let last = LAST_RESET.get_or_init(|| Mutex::new(None));
    let mut last = last.lock().unwrap_or_else(|error| error.into_inner());
    if last.is_some_and(|previous| now.duration_since(previous) < WAKE_RESET_DEDUPE) {
        return;
    }
    *last = Some(now);
    drop(last);

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        crate::commands::reset_route_after_wake(&app, source).await;
    });
}

pub fn start(app: &AppHandle) {
    platform::start(app);
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use block2::RcBlock;
    use objc2_app_kit::{
        NSWorkspace, NSWorkspaceDidWakeNotification, NSWorkspaceScreensDidWakeNotification,
    };
    use objc2_foundation::NSNotification;
    use std::ptr::NonNull;

    pub(super) fn start(app: &AppHandle) {
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        for (name, source) in unsafe {
            [
                (&*NSWorkspaceDidWakeNotification, "macos_did_wake"),
                (
                    &*NSWorkspaceScreensDidWakeNotification,
                    "macos_screens_did_wake",
                ),
            ]
        } {
            let app = app.clone();
            let callback = RcBlock::new(move |_notification: NonNull<NSNotification>| {
                schedule(&app, source);
            });
            // NSNotificationCenter keeps the copied block until the returned
            // token is removed. Keep both tokens alive for the app lifetime.
            let observer = unsafe {
                center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &callback)
            };
            std::mem::forget(observer);
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Power::{
        RegisterSuspendResumeNotification, UnregisterSuspendResumeNotification,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        RegisterClassW, UnregisterClassW, DEVICE_NOTIFY_WINDOW_HANDLE, HWND_MESSAGE, MSG,
        PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMECRITICAL, PBT_APMRESUMESTANDBY, PBT_APMRESUMESUSPEND,
        WM_POWERBROADCAST, WNDCLASSW,
    };

    static WINDOW_APP: OnceLock<AppHandle> = OnceLock::new();

    unsafe extern "system" fn window_proc(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == WM_POWERBROADCAST
            && matches!(
                wparam as u32,
                PBT_APMRESUMEAUTOMATIC
                    | PBT_APMRESUMESUSPEND
                    | PBT_APMRESUMECRITICAL
                    | PBT_APMRESUMESTANDBY
            )
        {
            if let Some(app) = WINDOW_APP.get() {
                schedule(app, "windows_resume");
            }
        }
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    unsafe fn message_loop() {
        let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
        if instance.is_null() {
            tracing::warn!(target: "screenswitch", event = "system_wake_monitor_failed", platform = "windows");
            return;
        }
        let class_name: Vec<u16> = "ScreenSwitchWakeMonitor\0".encode_utf16().collect();
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: class_name.as_ptr(),
            ..Default::default()
        };
        if unsafe { RegisterClassW(&class) } == 0 {
            tracing::warn!(target: "screenswitch", event = "system_wake_monitor_failed", platform = "windows");
            return;
        }
        let window = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                class_name.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                std::ptr::null_mut(),
                instance,
                std::ptr::null_mut(),
            )
        };
        if window.is_null() {
            unsafe { UnregisterClassW(class_name.as_ptr(), instance) };
            tracing::warn!(target: "screenswitch", event = "system_wake_monitor_failed", platform = "windows");
            return;
        }
        let power =
            unsafe { RegisterSuspendResumeNotification(window, DEVICE_NOTIFY_WINDOW_HANDLE) };
        let mut message: MSG = unsafe { std::mem::zeroed() };
        loop {
            let result = unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) };
            if result <= 0 {
                break;
            }
            unsafe {
                DispatchMessageW(&message);
            }
        }
        if power != 0 {
            unsafe { UnregisterSuspendResumeNotification(power) };
        }
        unsafe {
            DestroyWindow(window);
            UnregisterClassW(class_name.as_ptr(), instance);
        }
    }

    pub(super) fn start(app: &AppHandle) {
        let _ = WINDOW_APP.set(app.clone());
        if let Err(error) = std::thread::Builder::new()
            .name("screenswitch-wake".into())
            .spawn(|| unsafe { message_loop() })
        {
            tracing::warn!(target: "screenswitch", event = "system_wake_monitor_failed", platform = "windows", %error);
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod platform {
    use super::*;

    pub(super) fn start(_app: &AppHandle) {}
}
