//! Synchronize ScreenSwitch's input route with OS sleep, wake, and display power events.
//!
//! Deskflow and a shared monitor can diverge whenever either computer sleeps or
//! the displayed computer turns off its video signal (causing the monitor to
//! auto-switch to the still-awake computer). Releasing remote input capture on
//! sleep/display-off and reconciling on wake guarantees local hardware never
//! remains trapped forwarding to an invisible screen.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::AppHandle;

const EVENT_DEDUPE: Duration = Duration::from_millis(1500);
const SELF_WAKE_GUARD: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, PartialEq, Eq)]
enum PowerKind {
    SystemSleep,
    SystemWake,
    DisplaySleep,
    DisplayWake,
}

static LAST_EVENT: OnceLock<Mutex<Option<(PowerKind, Instant)>>> = OnceLock::new();

fn dispatch(app: &AppHandle, kind: PowerKind, source: &'static str) {
    if matches!(kind, PowerKind::DisplayWake)
        && crate::display_wake::is_recent_self_wake(SELF_WAKE_GUARD)
    {
        return;
    }
    let now = Instant::now();
    let slot = LAST_EVENT.get_or_init(|| Mutex::new(None));
    let mut guard = slot.lock().unwrap_or_else(|error| error.into_inner());
    if guard.is_some_and(|(prev_kind, prev_at)| {
        prev_kind == kind && now.duration_since(prev_at) < EVENT_DEDUPE
    }) {
        return;
    }
    *guard = Some((kind, now));
    drop(guard);

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        match kind {
            PowerKind::SystemSleep => {
                crate::commands::handle_system_sleep(&app, source).await;
            }
            PowerKind::SystemWake => {
                crate::commands::reset_route_after_wake(&app, source, now).await;
            }
            PowerKind::DisplaySleep => {
                crate::commands::handle_display_sleep(&app, source).await;
            }
            PowerKind::DisplayWake => {
                crate::commands::handle_display_wake(&app, source, now).await;
            }
        }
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
        NSWorkspace, NSWorkspaceDidWakeNotification, NSWorkspaceScreensDidSleepNotification,
        NSWorkspaceScreensDidWakeNotification, NSWorkspaceWillSleepNotification,
    };
    use objc2_foundation::NSNotification;
    use std::ptr::NonNull;

    fn observe(
        app: &AppHandle,
        name: &objc2_foundation::NSNotificationName,
        kind: PowerKind,
        source: &'static str,
    ) {
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        let app = app.clone();
        let callback = RcBlock::new(move |_notification: NonNull<NSNotification>| {
            dispatch(&app, kind, source);
        });
        let observer = unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &callback)
        };
        std::mem::forget(observer);
    }

    pub(super) fn start(app: &AppHandle) {
        observe(
            app,
            unsafe { &*NSWorkspaceWillSleepNotification },
            PowerKind::SystemSleep,
            "macos_will_sleep",
        );
        observe(
            app,
            unsafe { &*NSWorkspaceDidWakeNotification },
            PowerKind::SystemWake,
            "macos_did_wake",
        );
        observe(
            app,
            unsafe { &*NSWorkspaceScreensDidSleepNotification },
            PowerKind::DisplaySleep,
            "macos_screens_did_sleep",
        );
        observe(
            app,
            unsafe { &*NSWorkspaceScreensDidWakeNotification },
            PowerKind::DisplayWake,
            "macos_screens_did_wake",
        );
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::sync::OnceLock;
    use windows_sys::core::GUID;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Power::{
        RegisterPowerSettingNotification, RegisterSuspendResumeNotification,
        UnregisterPowerSettingNotification, UnregisterSuspendResumeNotification,
        POWERBROADCAST_SETTING,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        RegisterClassW, TranslateMessage, UnregisterClassW, DEVICE_NOTIFY_WINDOW_HANDLE, MSG,
        PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMECRITICAL, PBT_APMRESUMESTANDBY, PBT_APMRESUMESUSPEND,
        PBT_APMSUSPEND, PBT_POWERSETTINGCHANGE, WM_POWERBROADCAST, WNDCLASSW, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_OVERLAPPED,
    };

    // GUID_CONSOLE_DISPLAY_STATE: {6FE69556-704A-47A0-8F24-C28D936FDA47}
    const GUID_CONSOLE_DISPLAY_STATE: GUID = GUID {
        data1: 0x6fe69556,
        data2: 0x704a,
        data3: 0x47a0,
        data4: [0x8f, 0x24, 0xc2, 0x8d, 0x93, 0x6f, 0xda, 0x47],
    };

    static WINDOW_APP: OnceLock<AppHandle> = OnceLock::new();

    fn same_guid(a: &GUID, b: &GUID) -> bool {
        a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
    }

    unsafe extern "system" fn window_proc(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == WM_POWERBROADCAST {
            if let Some(app) = WINDOW_APP.get() {
                match wparam as u32 {
                    PBT_APMSUSPEND => dispatch(app, PowerKind::SystemSleep, "windows_suspend"),
                    PBT_APMRESUMEAUTOMATIC
                    | PBT_APMRESUMESUSPEND
                    | PBT_APMRESUMECRITICAL
                    | PBT_APMRESUMESTANDBY => {
                        dispatch(app, PowerKind::SystemWake, "windows_resume");
                    }
                    PBT_POWERSETTINGCHANGE if lparam != 0 => {
                        let setting = unsafe { &*(lparam as *const POWERBROADCAST_SETTING) };
                        if same_guid(&setting.PowerSetting, &GUID_CONSOLE_DISPLAY_STATE)
                            && setting.DataLength >= 1
                        {
                            match setting.Data[0] {
                                0 => {
                                    dispatch(app, PowerKind::DisplaySleep, "windows_display_off");
                                }
                                1 => {
                                    dispatch(app, PowerKind::DisplayWake, "windows_display_on");
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            return 1;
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
        // Hidden top-level window so Windows delivers broadcast WM_POWERBROADCAST
        // and Modern Standby display-state notifications (HWND_MESSAGE misses them).
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class_name.as_ptr(),
                class_name.as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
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
        let suspend_handle =
            unsafe { RegisterSuspendResumeNotification(window, DEVICE_NOTIFY_WINDOW_HANDLE) };
        let display_handle = unsafe {
            RegisterPowerSettingNotification(
                window,
                &GUID_CONSOLE_DISPLAY_STATE,
                DEVICE_NOTIFY_WINDOW_HANDLE,
            )
        };
        let mut message: MSG = unsafe { std::mem::zeroed() };
        loop {
            let result = unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) };
            if result <= 0 {
                break;
            }
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        if display_handle != 0 {
            unsafe { UnregisterPowerSettingNotification(display_handle) };
        }
        if suspend_handle != 0 {
            unsafe { UnregisterSuspendResumeNotification(suspend_handle) };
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
