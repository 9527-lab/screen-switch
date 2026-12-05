use super::*;
use block2::{Block, RcBlock};
use std::ffi::{c_char, c_void};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightListenEventAccess() -> bool;
    fn CGPreflightPostEventAccess() -> bool;
}

extern "C" {
    fn screenswitch_show_permission_guide(
        input_monitoring: bool,
        app_path: *const c_char,
        locale: *const c_char,
    );
}

pub(super) async fn guide(
    window: WebviewWindow,
    state: &AppState,
    permission: Permission,
    locale: &str,
) -> Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let bundle = super::mac_app_bundle(state, permission).await?;
    let path = CString::new(bundle.as_os_str().as_bytes())?;
    let locale = CString::new(if locale == "zh-CN" { "zh-Hans" } else { "en" })?;
    let monitoring = matches!(permission, Permission::InputMonitoring);
    window.run_on_main_thread(move || unsafe {
        // The Swift bridge copies both strings before this closure returns.
        screenswitch_show_permission_guide(monitoring, path.as_ptr(), locale.as_ptr());
    })?;
    Ok(())
}

// Local Network privacy controls first appeared in macOS 15. If the
// version cannot be determined, keep the check available as unverified.
pub(super) fn has_local_network_setting() -> bool {
    static HAS_SETTING: OnceLock<bool> = OnceLock::new();
    *HAS_SETTING.get_or_init(|| {
        let mut version = [0_u8; 64];
        let mut len = version.len();
        let result = unsafe {
            libc::sysctlbyname(
                c"kern.osproductversion".as_ptr(),
                version.as_mut_ptr().cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        if result != 0 {
            return true;
        }
        let major = version.split(|byte| *byte == b'.' || *byte == 0).next();
        major
            .and_then(|major| std::str::from_utf8(major).ok())
            .and_then(|major| major.parse::<u32>().ok())
            .is_none_or(|major| major >= 15)
    })
}

pub(super) fn clipboard() -> (bool, bool) {
    unsafe { (CGPreflightPostEventAccess(), CGPreflightListenEventAccess()) }
}

pub(super) async fn deskflow(state: &AppState) -> Status {
    let Ok(binary) = state.sharing.unpack().await else {
        return Status::Unknown;
    };
    let mut command = Command::new(binary);
    command
        .kill_on_drop(true)
        .arg("--screenswitch-accessibility-status");
    match tokio::time::timeout(Duration::from_secs(2), command.output()).await {
        Ok(Ok(result)) if result.status.success() => match result.stdout.as_slice() {
            b"granted\n" => Status::Granted,
            b"missing\n" => Status::Missing,
            _ => Status::Unknown,
        },
        _ => Status::Unknown,
    }
}

// Public Network.framework API, using the exact signature of the SDK block.
// Browse only; we do not advertise, use results, or connect to any devices.
type Obj = *mut c_void;
const BROWSER_READY: i32 = 1;
const BROWSER_FAILED: i32 = 2;
const BROWSER_WAITING: i32 = 4;
const ERROR_DNS: i32 = 2;
const DNS_POLICY_DENIED: i32 = -65570;

#[link(name = "Network", kind = "framework")]
extern "C" {
    fn nw_browse_descriptor_create_bonjour_service(
        kind: *const c_char,
        domain: *const c_char,
    ) -> Obj;
    fn nw_browser_create(descriptor: Obj, parameters: Obj) -> Obj;
    fn nw_browser_set_queue(browser: Obj, queue: Obj);
    fn nw_browser_set_state_changed_handler(browser: Obj, handler: *mut Block<dyn Fn(i32, Obj)>);
    fn nw_browser_start(browser: Obj);
    fn nw_browser_cancel(browser: Obj);
    fn nw_error_get_error_domain(error: Obj) -> i32;
    fn nw_error_get_error_code(error: Obj) -> i32;
}
extern "C" {
    fn dispatch_get_global_queue(identifier: isize, flags: usize) -> Obj;
    fn objc_release(obj: Obj);
}

// Created with retained ownership. Network invokes the copied handler on its
// queue; neither the browser pointer nor the callback touches application state.
struct Browser(Obj);
unsafe impl Send for Browser {}
impl Drop for Browser {
    fn drop(&mut self) {
        unsafe {
            nw_browser_cancel(self.0);
            objc_release(self.0);
        }
    }
}

pub(super) async fn local_network() -> Status {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let browser = {
        let sender = Mutex::new(Some(sender));
        let callback = RcBlock::new(move |state: i32, error: Obj| {
            let denied = !error.is_null()
                && unsafe {
                    nw_error_get_error_domain(error) == ERROR_DNS
                        && nw_error_get_error_code(error) == DNS_POLICY_DENIED
                };
            let status = match state {
                BROWSER_READY => Status::Granted,
                BROWSER_WAITING | BROWSER_FAILED if denied => Status::Missing,
                BROWSER_FAILED => Status::Unknown,
                _ => return,
            };
            if let Some(sender) = sender.lock().unwrap().take() {
                let _ = sender.send(status);
            }
        });
        unsafe {
            let descriptor = nw_browse_descriptor_create_bonjour_service(
                c"_screenswitch._tcp".as_ptr(),
                c"local.".as_ptr(),
            );
            if descriptor.is_null() {
                return Status::Unknown;
            }
            let browser = nw_browser_create(descriptor, std::ptr::null_mut());
            objc_release(descriptor);
            if browser.is_null() {
                return Status::Unknown;
            }
            nw_browser_set_queue(browser, dispatch_get_global_queue(0, 0));
            nw_browser_set_state_changed_handler(browser, RcBlock::as_ptr(&callback));
            nw_browser_start(browser);
            Browser(browser)
        }
    };
    let status = tokio::time::timeout(Duration::from_secs(2), receiver)
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or(Status::Unknown);
    drop(browser);
    status
}
