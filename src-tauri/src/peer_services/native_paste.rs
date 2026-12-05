//! Recognize the standard paste shortcut across applications when a remote file
//! offer is pending, stage the files into a local temporary folder, publish
//! native file references on the clipboard, and replay the paste to the same
//! frontmost destination.
use super::{shortcut, PasteIntent};
use tauri::AppHandle;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Target {
    window: usize,
    desktop: bool,
}

impl Target {
    fn matches(self, current: Self) -> bool {
        // Windows Explorer may host the desktop in either Progman or WorkerW.
        // Treat both as the same paste destination while still rejecting a
        // switch from a folder to the desktop (or to another folder).
        self == current || (self.desktop && current.desktop)
    }
}

pub(super) fn replay(intent: &PasteIntent) -> bool {
    os::replay(intent.target)
}

pub(super) use os::{set_enabled, stamp};

#[cfg(target_os = "macos")]
mod os {
    use super::*;
    use core_foundation::{
        base::TCFType,
        runloop::{kCFRunLoopCommonModes, CFRunLoop, CFRunLoopSource},
    };
    use core_graphics::event::{
        CGEvent, CGEventFlags, CGEventTap, CGEventTapLocation, CGEventTapOptions,
        CGEventTapPlacement, CGEventType, CallbackResult, EventField, KeyCode,
    };
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
    use objc2_app_kit::{NSPasteboard, NSWorkspace};
    use std::{cell::RefCell, ffi::c_void};

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventTapIsEnabled(tap: *const c_void) -> bool;
    }

    const REPLAY: i64 = 0x5353_5053;
    const COMMAND: CGEventFlags = CGEventFlags::CGEventFlagCommand;
    const OTHERS: CGEventFlags = CGEventFlags::CGEventFlagShift
        .union(CGEventFlags::CGEventFlagControl)
        .union(CGEventFlags::CGEventFlagAlternate)
        .union(CGEventFlags::CGEventFlagSecondaryFn);

    struct Installed {
        tap: CGEventTap<'static>,
        source: CFRunLoopSource,
    }
    impl Drop for Installed {
        fn drop(&mut self) {
            CFRunLoop::get_current().remove_source(&self.source, unsafe { kCFRunLoopCommonModes });
        }
    }
    thread_local! { static TAP: RefCell<Option<Installed>> = const { RefCell::new(None) }; }

    pub(in super::super) fn stamp() -> Option<u64> {
        Some(NSPasteboard::generalPasteboard().changeCount() as u64)
    }

    fn active_target() -> Option<Target> {
        let active = NSWorkspace::sharedWorkspace().frontmostApplication()?;
        let pid = active.processIdentifier();
        (pid > 0 && pid != std::process::id() as i32).then_some(Target {
            window: pid as usize,
            desktop: false,
        })
    }

    pub(in super::super) fn set_enabled(app: &AppHandle, enabled: bool) -> bool {
        TAP.with(|slot| {
            let mut slot = slot.borrow_mut();
            if !enabled || !crate::permissions::clipboard_ready() {
                slot.take();
                return false;
            }
            if let Some(installed) = slot.as_ref() {
                if !unsafe {
                    CGEventTapIsEnabled(installed.tap.mach_port().as_concrete_TypeRef().cast())
                } {
                    installed.tap.enable();
                }
                return true;
            }
            let app = app.clone();
            let Ok(tap) = CGEventTap::new(
                CGEventTapLocation::Session,
                CGEventTapPlacement::HeadInsertEventTap,
                CGEventTapOptions::Default,
                vec![CGEventType::KeyDown],
                move |_, kind, event| {
                    if !matches!(kind, CGEventType::KeyDown)
                        || event.get_integer_value_field(EventField::KEYBOARD_EVENT_KEYCODE)
                            != KeyCode::ANSI_V as i64
                        || event.get_integer_value_field(EventField::EVENT_SOURCE_USER_DATA)
                            == REPLAY
                        || !event.get_flags().contains(COMMAND)
                        || event.get_flags().intersects(OTHERS)
                    {
                        return CallbackResult::Keep;
                    }
                    if active_target().is_some_and(|target| shortcut(&app, target)) {
                        CallbackResult::Drop
                    } else {
                        CallbackResult::Keep
                    }
                },
            ) else {
                return false;
            };
            let Ok(source) = tap.mach_port().create_runloop_source(0) else {
                return false;
            };
            CFRunLoop::get_current().add_source(&source, unsafe { kCFRunLoopCommonModes });
            tap.enable();
            *slot = Some(Installed { tap, source });
            true
        })
    }

    pub(super) fn replay(target: Target) -> bool {
        if !active_target().is_some_and(|current| target.matches(current)) {
            return false;
        }
        let Ok(source) = CGEventSource::new(CGEventSourceStateID::Private) else {
            return false;
        };
        let (Ok(down), Ok(up)) = (
            CGEvent::new_keyboard_event(source.clone(), KeyCode::ANSI_V, true),
            CGEvent::new_keyboard_event(source, KeyCode::ANSI_V, false),
        ) else {
            return false;
        };
        for event in [down, up] {
            event.set_flags(COMMAND);
            event.set_integer_value_field(EventField::EVENT_SOURCE_USER_DATA, REPLAY);
            event.post(CGEventTapLocation::Session);
        }
        true
    }
}

#[cfg(windows)]
mod os {
    use super::*;
    use std::{cell::RefCell, mem::size_of, ptr::null_mut};
    use windows_sys::Win32::{
        Foundation::{LPARAM, LRESULT, WPARAM},
        System::{DataExchange::GetClipboardSequenceNumber, LibraryLoader::GetModuleHandleW},
        UI::{
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
                KEYEVENTF_KEYUP, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT, VK_V,
            },
            WindowsAndMessaging::{
                CallNextHookEx, GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId,
                SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT,
                WH_KEYBOARD_LL, WM_KEYDOWN,
            },
        },
    };

    const REPLAY: usize = 0x5353_5053;
    struct Installed {
        handle: HHOOK,
        app: AppHandle,
    }
    impl Drop for Installed {
        fn drop(&mut self) {
            unsafe {
                UnhookWindowsHookEx(self.handle);
            }
        }
    }
    thread_local! { static HOOK: RefCell<Option<Installed>> = const { RefCell::new(None) }; }

    pub(in super::super) fn stamp() -> Option<u64> {
        let n = unsafe { GetClipboardSequenceNumber() };
        (n != 0).then_some(n as u64)
    }

    fn active_target() -> Option<Target> {
        let window = unsafe { GetForegroundWindow() };
        if window.is_null() {
            return None;
        }
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(window, &mut pid);
        }
        if pid == std::process::id() {
            return None;
        }
        let mut class = [0u16; 32];
        let len = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) };
        let desktop = if len > 0 {
            let name = String::from_utf16_lossy(&class[..len as usize]);
            matches!(name.as_str(), "Progman" | "WorkerW")
        } else {
            false
        };
        Some(Target {
            window: window as usize,
            desktop,
        })
    }

    fn held(key: u16) -> bool {
        unsafe { GetAsyncKeyState(key as i32) < 0 }
    }
    fn other_modifiers() -> bool {
        [VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN].into_iter().any(held)
    }

    unsafe extern "system" fn keyboard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        if code == HC_ACTION as i32 && w == WM_KEYDOWN as usize {
            let key = &*(l as *const KBDLLHOOKSTRUCT);
            if key.vkCode == VK_V as u32
                && key.dwExtraInfo != REPLAY
                && held(VK_CONTROL)
                && !other_modifiers()
            {
                if let Some(target) = active_target() {
                    let handled = HOOK
                        .try_with(|slot| {
                            slot.try_borrow()
                                .ok()
                                .and_then(|hook| {
                                    hook.as_ref()
                                        .map(|installed| shortcut(&installed.app, target))
                                })
                                .unwrap_or(false)
                        })
                        .unwrap_or(false);
                    if handled {
                        return 1;
                    }
                }
            }
        }
        CallNextHookEx(null_mut(), code, w, l)
    }

    pub(in super::super) fn set_enabled(app: &AppHandle, enabled: bool) -> bool {
        HOOK.with(|slot| {
            let mut slot = slot.borrow_mut();
            if !enabled {
                slot.take();
                return false;
            }
            if slot.is_some() {
                return true;
            }
            let handle = unsafe {
                SetWindowsHookExW(
                    WH_KEYBOARD_LL,
                    Some(keyboard),
                    GetModuleHandleW(std::ptr::null()),
                    0,
                )
            };
            if handle.is_null() {
                return false;
            }
            *slot = Some(Installed {
                handle,
                app: app.clone(),
            });
            true
        })
    }

    pub(super) fn replay(target: Target) -> bool {
        if !active_target().is_some_and(|current| target.matches(current)) || other_modifiers() {
            return false;
        }
        let key = |w_vk, release| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: w_vk,
                    dwFlags: if release { KEYEVENTF_KEYUP } else { 0 },
                    dwExtraInfo: REPLAY,
                    ..Default::default()
                },
            },
        };
        let events = [
            key(VK_CONTROL, false),
            key(VK_V, false),
            key(VK_V, true),
            key(VK_CONTROL, true),
        ];
        let events = if held(VK_CONTROL) {
            &events[1..3]
        } else {
            &events[..]
        };
        let count = events.len() as u32;
        (unsafe { SendInput(count, events.as_ptr(), size_of::<INPUT>() as i32) }) == count
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod os {
    use super::*;
    pub(in super::super) fn stamp() -> Option<u64> {
        None
    }
    pub(in super::super) fn set_enabled(_: &AppHandle, _: bool) -> bool {
        false
    }
    pub(super) fn replay(_: Target) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::Target;

    fn target(window: usize, desktop: bool) -> Target {
        Target { window, desktop }
    }

    #[test]
    fn target_matches_same_window_or_windows_desktop() {
        let folder = target(10, false);
        let other_folder = target(11, false);
        let desktop = target(20, true);
        let other_desktop = target(21, true);

        assert!(folder.matches(folder));
        assert!(!folder.matches(other_folder));
        assert!(!folder.matches(desktop));
        assert!(desktop.matches(other_desktop));
        assert!(!desktop.matches(folder));
    }
}
