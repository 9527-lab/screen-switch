//! Track only the time of supported local keyboard or mouse activity.
//! Deskflow injects desktop events, not device input on these interfaces.
//!
//! - macOS reads HID device values through IOHIDManager (Input Monitoring).
//! - Windows reads Raw Input; injected `SendInput` events carry no device handle.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

static BASE: OnceLock<Instant> = OnceLock::new();
/// Nanoseconds after `BASE` of the latest physical input, plus one (0 = none).
static LAST: AtomicU64 = AtomicU64::new(0);

fn base() -> Instant {
    *BASE.get_or_init(Instant::now)
}

#[cfg(any(target_os = "macos", windows, test))]
fn mark() {
    let elapsed = base().elapsed().as_nanos() as u64;
    LAST.fetch_max(elapsed.saturating_add(1), Ordering::Relaxed);
}

/// When this computer last received input from a physical keyboard or mouse.
pub(crate) fn last_activity() -> Option<Instant> {
    match LAST.load(Ordering::Relaxed) {
        0 => None,
        value => Some(base() + Duration::from_nanos(value - 1)),
    }
}

pub(crate) fn start() {
    base();
    platform::start();
}

#[cfg(target_os = "macos")]
mod platform {
    use core_foundation::array::CFArray;
    use core_foundation::base::{CFRelease, CFType, TCFType};
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::number::CFNumber;
    use core_foundation::runloop::{kCFRunLoopDefaultMode, CFRunLoop};
    use core_foundation::string::CFString;
    use std::ffi::c_void;
    use std::time::Duration;

    type IOHIDManagerRef = *mut c_void;
    const K_IOHID_OPTIONS_TYPE_NONE: u32 = 0;
    // HID Generic Desktop page: pointer, mouse, keyboard.
    const GENERIC_DESKTOP: i32 = 0x01;
    const USAGES: [i32; 3] = [0x01, 0x02, 0x06];

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        fn IOHIDManagerCreate(allocator: *const c_void, options: u32) -> IOHIDManagerRef;
        fn IOHIDManagerSetDeviceMatchingMultiple(manager: IOHIDManagerRef, multiple: *const c_void);
        fn IOHIDManagerRegisterInputValueCallback(
            manager: IOHIDManagerRef,
            callback: extern "C" fn(*mut c_void, i32, *mut c_void, *mut c_void),
            context: *mut c_void,
        );
        fn IOHIDManagerScheduleWithRunLoop(
            manager: IOHIDManagerRef,
            run_loop: *const c_void,
            mode: *const c_void,
        );
        fn IOHIDManagerOpen(manager: IOHIDManagerRef, options: u32) -> i32;
        fn IOHIDValueGetElement(value: *mut c_void) -> *mut c_void;
        fn IOHIDValueGetLength(value: *mut c_void) -> isize;
        fn IOHIDValueGetIntegerValue(value: *mut c_void) -> isize;
        fn IOHIDElementGetUsagePage(element: *mut c_void) -> u32;
        fn IOHIDElementGetUsage(element: *mut c_void) -> u32;
        fn IOHIDElementIsRelative(element: *mut c_void) -> u8;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGPreflightListenEventAccess() -> bool;
    }

    extern "C" fn on_value(_: *mut c_void, result: i32, _: *mut c_void, value: *mut c_void) {
        if result != 0 || value.is_null() {
            return;
        }
        unsafe {
            let element = IOHIDValueGetElement(value);
            // Ignore initial absolute positions, releases, and status reports.
            let interactive = !element.is_null()
                && (1..=std::mem::size_of::<isize>() as isize)
                    .contains(&IOHIDValueGetLength(value))
                && match IOHIDElementGetUsagePage(element) {
                    0x07 => (0x04..=0xE7).contains(&IOHIDElementGetUsage(element)), // Keyboard key usages only.
                    0x09 => true,                                                   // Mouse button.
                    0x01 => {
                        IOHIDElementIsRelative(element) != 0
                            && matches!(IOHIDElementGetUsage(element), 0x30 | 0x31 | 0x38)
                    } // X / Y / wheel.
                    _ => false,
                };
            if interactive && IOHIDValueGetIntegerValue(value) != 0 {
                super::mark();
            }
        }
    }

    fn run() {
        // Opening the HID manager without Input Monitoring would trigger a
        // system prompt. Wait until the user grants it in the permissions guide.
        while !unsafe { CGPreflightListenEventAccess() } {
            std::thread::sleep(Duration::from_secs(2));
        }
        let matching: Vec<CFDictionary<CFString, CFType>> = USAGES
            .iter()
            .map(|usage| {
                CFDictionary::from_CFType_pairs(&[
                    (
                        CFString::new("DeviceUsagePage"),
                        CFNumber::from(GENERIC_DESKTOP).as_CFType(),
                    ),
                    (
                        CFString::new("DeviceUsage"),
                        CFNumber::from(*usage).as_CFType(),
                    ),
                ])
            })
            .collect();
        let matching = CFArray::from_CFTypes(&matching);
        unsafe {
            let manager = IOHIDManagerCreate(std::ptr::null(), K_IOHID_OPTIONS_TYPE_NONE);
            if manager.is_null() {
                tracing::warn!(target: "screenswitch", event = "physical_input_monitor_failed", stage = "create");
                return;
            }
            IOHIDManagerSetDeviceMatchingMultiple(manager, matching.as_concrete_TypeRef().cast());
            IOHIDManagerRegisterInputValueCallback(manager, on_value, std::ptr::null_mut());
            let result = IOHIDManagerOpen(manager, K_IOHID_OPTIONS_TYPE_NONE);
            if result != 0 {
                CFRelease(manager.cast());
                tracing::warn!(target: "screenswitch", event = "physical_input_monitor_failed", stage = "open", result);
                return;
            }
            let run_loop = CFRunLoop::get_current();
            IOHIDManagerScheduleWithRunLoop(
                manager,
                run_loop.as_concrete_TypeRef().cast(),
                kCFRunLoopDefaultMode.cast(),
            );
            tracing::info!(target: "screenswitch", event = "physical_input_monitor_started");
            CFRunLoop::run_current();
            CFRelease(manager.cast());
        }
    }

    pub(super) fn start() {
        if let Err(error) = std::thread::Builder::new()
            .name("screenswitch-physical-input".into())
            .spawn(run)
        {
            tracing::warn!(target: "screenswitch", event = "physical_input_monitor_failed", %error);
        }
    }
}

#[cfg(windows)]
mod platform {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Input::{
        GetRawInputData, RegisterRawInputDevices, HRAWINPUT, MOUSE_MOVE_ABSOLUTE, RAWINPUT,
        RAWINPUTDEVICE, RAWINPUTHEADER, RAWKEYBOARD, RAWMOUSE, RIDEV_INPUTSINK, RID_INPUT,
        RIM_TYPEKEYBOARD, RIM_TYPEMOUSE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW,
        HWND_MESSAGE, MSG, RI_KEY_BREAK, RI_MOUSE_BUTTON_4_DOWN, RI_MOUSE_BUTTON_5_DOWN,
        RI_MOUSE_HWHEEL, RI_MOUSE_LEFT_BUTTON_DOWN, RI_MOUSE_MIDDLE_BUTTON_DOWN,
        RI_MOUSE_RIGHT_BUTTON_DOWN, RI_MOUSE_WHEEL, WM_INPUT, WNDCLASSW,
    };

    #[repr(C, align(8))]
    struct RawBuffer([u8; 128]);

    unsafe extern "system" fn window_proc(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == WM_INPUT {
            let mut buffer = RawBuffer([0; 128]);
            let mut size = std::mem::size_of::<RawBuffer>() as u32;
            let header_size = std::mem::size_of::<RAWINPUTHEADER>() as u32;
            let read = unsafe {
                GetRawInputData(
                    lparam as HRAWINPUT,
                    RID_INPUT,
                    buffer.0.as_mut_ptr().cast(),
                    &mut size,
                    header_size,
                )
            };
            if read != u32::MAX && read >= header_size && (read as usize) <= buffer.0.len() {
                let input = unsafe { &*buffer.0.as_ptr().cast::<RAWINPUT>() };
                if !input.header.hDevice.is_null()
                    && active_input(input, (read - header_size) as usize)
                {
                    super::mark();
                }
            }
        }
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    fn active_input(input: &RAWINPUT, size: usize) -> bool {
        match input.header.dwType {
            RIM_TYPEKEYBOARD if size >= std::mem::size_of::<RAWKEYBOARD>() => {
                u32::from(unsafe { input.data.keyboard.Flags }) & RI_KEY_BREAK == 0
            }
            RIM_TYPEMOUSE if size >= std::mem::size_of::<RAWMOUSE>() => {
                let mouse = unsafe { input.data.mouse };
                let buttons = u32::from(unsafe { mouse.Anonymous.Anonymous.usButtonFlags });
                let press = RI_MOUSE_LEFT_BUTTON_DOWN
                    | RI_MOUSE_MIDDLE_BUTTON_DOWN
                    | RI_MOUSE_RIGHT_BUTTON_DOWN
                    | RI_MOUSE_BUTTON_4_DOWN
                    | RI_MOUSE_BUTTON_5_DOWN
                    | RI_MOUSE_WHEEL
                    | RI_MOUSE_HWHEEL;
                buttons & press != 0
                    || (mouse.usFlags & MOUSE_MOVE_ABSOLUTE == 0
                        && (mouse.lLastX != 0 || mouse.lLastY != 0))
            }
            _ => false,
        }
    }

    unsafe fn run() {
        let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
        let class_name: Vec<u16> = "ScreenSwitchPhysicalInput\0".encode_utf16().collect();
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: class_name.as_ptr(),
            ..Default::default()
        };
        if unsafe { RegisterClassW(&class) } == 0 {
            tracing::warn!(target: "screenswitch", event = "physical_input_monitor_failed", stage = "class");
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
            tracing::warn!(target: "screenswitch", event = "physical_input_monitor_failed", stage = "window");
            return;
        }
        // Generic Desktop mouse (0x02) and keyboard (0x06), even in the background.
        let devices = [0x02u16, 0x06].map(|usage| RAWINPUTDEVICE {
            usUsagePage: 0x01,
            usUsage: usage,
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: window,
        });
        let registered = unsafe {
            RegisterRawInputDevices(
                devices.as_ptr(),
                devices.len() as u32,
                std::mem::size_of::<RAWINPUTDEVICE>() as u32,
            )
        };
        if registered == 0 {
            tracing::warn!(target: "screenswitch", event = "physical_input_monitor_failed", stage = "register");
            return;
        }
        tracing::info!(target: "screenswitch", event = "physical_input_monitor_started");
        let mut message: MSG = unsafe { std::mem::zeroed() };
        while unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) } > 0 {
            unsafe { DispatchMessageW(&message) };
        }
    }

    pub(super) fn start() {
        if let Err(error) = std::thread::Builder::new()
            .name("screenswitch-physical-input".into())
            .spawn(|| unsafe { run() })
        {
            tracing::warn!(target: "screenswitch", event = "physical_input_monitor_failed", %error);
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod platform {
    pub(super) fn start() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_is_monotonic_and_recent() {
        let before = Instant::now();
        mark();
        let seen = last_activity().unwrap();
        assert!(seen + Duration::from_millis(5) >= before);
        assert!(seen <= Instant::now());
    }
}
