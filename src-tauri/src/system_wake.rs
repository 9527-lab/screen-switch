//! Synchronize ScreenSwitch's input route with OS sleep, wake, and display power events.
//!
//! Deskflow and a shared monitor can diverge whenever either computer sleeps or
//! the displayed computer turns off its video signal (causing the monitor to
//! auto-switch to the still-awake computer). Releasing remote input capture on
//! sleep/display-off and reconciling on wake guarantees local hardware never
//! remains trapped forwarding to an invisible screen.

use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

const EVENT_DEDUPE: Duration = Duration::from_millis(1500);
const SELF_WAKE_GUARD: Duration = Duration::from_secs(6);

#[derive(Clone, Copy, PartialEq, Eq)]
enum PowerKind {
    SystemSleep,
    SystemWake,
    DisplaySleep,
    DisplayWake,
    #[cfg(windows)]
    SystemShutdown,
}

struct PowerStatus {
    last_event: Option<(PowerKind, Instant)>,
    system_slept: Option<Instant>,
    display_slept: Option<Instant>,
    last_resume: Option<Instant>,
}

static POWER: Mutex<PowerStatus> = Mutex::new(PowerStatus {
    last_event: None,
    system_slept: None,
    display_slept: None,
    last_resume: None,
});

/// Whether this computer's display output is currently asleep, as last
/// reported by the OS power notifications.
pub(crate) fn display_asleep() -> bool {
    POWER.lock().unwrap().display_slept.is_some()
}

pub(crate) fn mark_awake() {
    POWER.lock().unwrap().mark_awake(Instant::now());
}

pub(crate) fn system_asleep() -> bool {
    POWER.lock().unwrap().system_slept.is_some()
}

#[derive(Debug, PartialEq, Eq)]
enum WakeEffect {
    None,
    SystemSleep,
    SystemWake {
        floor: Instant,
    },
    DisplaySleep,
    DisplayWake {
        slept_at: Instant,
    },
    #[cfg(windows)]
    SystemShutdown,
}

impl PowerStatus {
    fn mark_awake(&mut self, now: Instant) {
        if self.system_slept.take().is_some() {
            self.last_resume = Some(now);
        }
        self.display_slept = None;
    }

    fn apply(
        &mut self,
        kind: PowerKind,
        now: Instant,
        self_wake: bool,
        active_peer_switch: bool,
    ) -> WakeEffect {
        if self.last_event.is_some_and(|(prev_kind, prev_at)| {
            prev_kind == kind && now.duration_since(prev_at) < EVENT_DEDUPE
        }) {
            return WakeEffect::None;
        }
        self.last_event = Some((kind, now));
        match kind {
            PowerKind::SystemSleep => {
                self.system_slept = Some(now);
                self.display_slept = Some(now);
                WakeEffect::SystemSleep
            }
            PowerKind::SystemWake => {
                let slept = self.system_slept.take();
                // Promoting a DarkWake for an incoming switch delivers DidWake
                // asynchronously after the switch has already been reserved or applied;
                // clear the sleep flag without resetting the switch's route.
                if self_wake || active_peer_switch {
                    self.last_resume = Some(now);
                    return WakeEffect::None;
                }
                if slept.is_none()
                    && self
                        .last_resume
                        .is_some_and(|at| now.duration_since(at) < EVENT_DEDUPE)
                {
                    return WakeEffect::None;
                }
                let floor = slept
                    .or_else(|| now.checked_sub(EVENT_DEDUPE))
                    .unwrap_or(now);
                self.last_resume = Some(now);
                WakeEffect::SystemWake { floor }
            }
            PowerKind::DisplaySleep => {
                self.display_slept = Some(now);
                WakeEffect::DisplaySleep
            }
            PowerKind::DisplayWake => {
                let Some(slept_at) = self.display_slept.take() else {
                    return WakeEffect::None;
                };
                if self.system_slept.is_some()
                    || self.last_resume.is_some_and(|at| at >= slept_at)
                    || self_wake
                    || active_peer_switch
                {
                    return WakeEffect::None;
                }
                WakeEffect::DisplayWake { slept_at }
            }
            #[cfg(windows)]
            PowerKind::SystemShutdown => {
                self.system_slept = Some(now);
                WakeEffect::SystemShutdown
            }
        }
    }
}

fn dispatch(app: &AppHandle, kind: PowerKind, source: &'static str) {
    let state = app.state::<crate::commands::AppState>();
    let now = Instant::now();
    let self_wake = crate::display_wake::is_recent_self_wake(SELF_WAKE_GUARD);
    let active_peer_switch = state.wake_sync.has_active_peer(now);
    let effect = POWER
        .lock()
        .unwrap()
        .apply(kind, now, self_wake, active_peer_switch);
    match effect {
        WakeEffect::None => return,
        WakeEffect::SystemSleep => state.wake_sync.invalidate(now),
        WakeEffect::SystemWake { floor } => state.wake_sync.resume(now, floor),
        WakeEffect::DisplaySleep | WakeEffect::DisplayWake { .. } => {}
        #[cfg(windows)]
        WakeEffect::SystemShutdown => state.wake_sync.invalidate(now),
    }

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        match effect {
            WakeEffect::None => {}
            WakeEffect::SystemSleep => {
                crate::commands::handle_system_sleep(&app, source, now).await;
            }
            WakeEffect::SystemWake { .. } => {
                crate::commands::reset_route_after_wake(&app, source, now).await;
                let state = app.state::<crate::commands::AppState>();
                state.lan.sync_link_now(&state).await;
            }
            WakeEffect::DisplaySleep => {
                crate::commands::handle_display_sleep(&app, source, now).await;
            }
            WakeEffect::DisplayWake { slept_at } => {
                crate::commands::handle_display_wake(&app, source, now, slept_at).await;
            }
            #[cfg(windows)]
            WakeEffect::SystemShutdown => {
                crate::commands::handle_system_shutdown(&app, source).await;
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
        RegisterClassW, TranslateMessage, UnregisterClassW, DEVICE_NOTIFY_WINDOW_HANDLE,
        ENDSESSION_LOGOFF, MSG, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMECRITICAL,
        PBT_APMRESUMESTANDBY, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND, PBT_POWERSETTINGCHANGE,
        WM_ENDSESSION, WM_POWERBROADCAST, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_OVERLAPPED,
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
        if message == WM_ENDSESSION {
            if wparam != 0 && ((lparam as u32) & ENDSESSION_LOGOFF) == 0 {
                if let Some(app) = WINDOW_APP.get() {
                    dispatch(app, PowerKind::SystemShutdown, "windows_endsession");
                }
            }
            return 0;
        }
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
                            && setting.DataLength >= 4
                        {
                            match setting.Data[0] {
                                0 => {
                                    dispatch(app, PowerKind::DisplaySleep, "windows_display_off");
                                }
                                1 | 2 => {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_status() -> PowerStatus {
        PowerStatus {
            last_event: None,
            system_slept: None,
            display_slept: None,
            last_resume: None,
        }
    }

    #[test]
    fn dark_wake_promotion_clears_sleep_without_resetting_active_switch() {
        let mut status = empty_status();
        let t0 = Instant::now();
        assert_eq!(
            status.apply(PowerKind::SystemSleep, t0, false, false),
            WakeEffect::SystemSleep
        );
        assert!(status.system_slept.is_some());
        assert!(status.display_slept.is_some());

        let promoted = t0 + Duration::from_secs(2);
        status.mark_awake(promoted);
        assert!(status.system_slept.is_none());
        assert!(status.display_slept.is_none());

        // Late OS wake notifications caused by display_wake promotion must not
        // reset the freshly established switch route or arm local wake-sync.
        let did_wake = promoted + Duration::from_secs(2);
        assert_eq!(
            status.apply(PowerKind::SystemWake, did_wake, true, false),
            WakeEffect::None
        );
        assert_eq!(
            status.apply(
                PowerKind::SystemWake,
                did_wake + Duration::from_secs(2),
                false,
                true
            ),
            WakeEffect::None
        );
    }

    #[test]
    fn normal_user_wake_arms_sync_and_clears_sleep_state() {
        let mut status = empty_status();
        let t0 = Instant::now();
        assert_eq!(
            status.apply(PowerKind::SystemSleep, t0, false, false),
            WakeEffect::SystemSleep
        );
        let wake = t0 + Duration::from_secs(10);
        assert_eq!(
            status.apply(PowerKind::SystemWake, wake, false, false),
            WakeEffect::SystemWake { floor: t0 }
        );
        assert!(status.system_slept.is_none());
    }
}
