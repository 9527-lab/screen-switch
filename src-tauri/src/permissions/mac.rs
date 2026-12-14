use super::*;
use block2::{Block, RcBlock};
use std::ffi::{c_char, c_void};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tauri::Emitter;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightListenEventAccess() -> bool;
    fn CGPreflightPostEventAccess() -> bool;
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> u8;
}

extern "C" {
    fn screenswitch_show_permission_guide(
        session: u64,
        input_monitoring: bool,
        app_path: *const c_char,
        locale: *const c_char,
    );
    fn screenswitch_permission_guide_is_open(session: u64) -> bool;
    fn screenswitch_finish_permission_guide(session: u64) -> u8;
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
    static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);
    let session = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    let monitoring = matches!(permission, Permission::InputMonitoring);
    let guide_window = window.clone();
    window.run_on_main_thread(move || {
        remember_reopen(&guide_window, permission);
        // The Swift bridge copies both strings before this closure returns.
        unsafe {
            screenswitch_show_permission_guide(session, monitoring, path.as_ptr(), locale.as_ptr());
        }
        tauri::async_runtime::spawn(watch_guide(guide_window, session, permission));
    })?;
    Ok(())
}

async fn watch_guide(window: WebviewWindow, session: u64, permission: Permission) {
    loop {
        // Don't rely on the WebView's visibility/timer while Settings is in
        // front, or treat a successful drop as proof that TCC access works.
        tokio::time::sleep(Duration::from_secs(1)).await;
        let (reply, open) = tokio::sync::oneshot::channel();
        if window
            .run_on_main_thread(move || {
                let _ = reply.send(unsafe { screenswitch_permission_guide_is_open(session) });
            })
            .is_err()
            || !open.await.unwrap_or(false)
        {
            return;
        }
        let granted = match permission {
            Permission::DeskflowAccessibility => {
                deskflow(window.state::<AppState>().inner()).await == Status::Granted
            }
            Permission::ClipboardAccessibility => clipboard_capabilities().0,
            Permission::InputMonitoring => clipboard_capabilities().1,
            _ => return,
        };
        if granted {
            let completion_window = window.clone();
            let _ = window.run_on_main_thread(move || {
                // Revalidate after the async probe in case the user closed
                // this guide or opened a different one in the meantime.
                let result = unsafe { screenswitch_finish_permission_guide(session) };
                if result == 0 {
                    return;
                }
                if relaunches_screenswitch(permission) {
                    if let Ok(directory) = completion_window.path().app_data_dir() {
                        let _ = take_permission_resume(&directory);
                    }
                }
                if result == 2
                    && completion_window.is_visible().unwrap_or(false)
                    && !completion_window.is_minimized().unwrap_or(true)
                {
                    let _ = completion_window.set_focus();
                }
                let _ = completion_window.emit_to(
                    completion_window.label(),
                    "permission-guide-completed",
                    (),
                );
            });
            return;
        }
    }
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

const REOPEN_FILE: &str = "permission-reopen.json";
const REOPEN_TTL: Duration = Duration::from_secs(30 * 60);

#[derive(Deserialize, Serialize)]
struct PermissionReopen {
    executable: PathBuf,
    permission: Permission,
}

fn relaunches_screenswitch(permission: Permission) -> bool {
    matches!(
        permission,
        Permission::ClipboardAccessibility | Permission::InputMonitoring
    )
}

pub(super) fn remember_reopen(window: &WebviewWindow, permission: Permission) {
    if !relaunches_screenswitch(permission) {
        return;
    }
    let result = (|| -> Result<()> {
        let directory = window.path().app_data_dir()?;
        let mut temp = tempfile::NamedTempFile::new_in(&directory)?;
        serde_json::to_writer(
            &mut temp,
            &PermissionReopen {
                executable: std::env::current_exe()?,
                permission,
            },
        )?;
        temp.flush()?;
        temp.persist(directory.join(REOPEN_FILE))?;
        Ok(())
    })();
    if result.is_err() {
        // Failing to restore a page must not prevent opening the system guide.
        tracing::warn!(target: "screenswitch", event = "permission_reopen_save_failed", ?permission);
    }
}

pub(crate) fn take_permission_resume(directory: &Path) -> Option<Permission> {
    take_reopen(directory, &std::env::current_exe().ok()?, REOPEN_TTL)
}

fn take_reopen(directory: &Path, executable: &Path, ttl: Duration) -> Option<Permission> {
    let path = directory.join(REOPEN_FILE);
    let modified = path.metadata().ok()?.modified();
    let data = std::fs::read(&path);
    let Ok(entry) = serde_json::from_slice::<PermissionReopen>(&data.ok()?) else {
        let _ = std::fs::remove_file(path);
        return None;
    };
    // Leave the marker for the installation that requested permission, even
    // when there is also a locally built copy with the same bundle identifier.
    if entry.executable != executable {
        return None;
    }
    std::fs::remove_file(path).ok()?;
    let age = modified.ok()?.elapsed().ok()?;
    (age < ttl && relaunches_screenswitch(entry.permission)).then_some(entry.permission)
}

fn clipboard_capabilities() -> (bool, bool) {
    // Accessibility trust and permission to post paste events are distinct
    // checks. The privacy list alone is not proof that this process can do both.
    unsafe {
        (
            AXIsProcessTrusted() != 0 && CGPreflightPostEventAccess(),
            CGPreflightListenEventAccess(),
        )
    }
}

pub(crate) fn clipboard_ready() -> bool {
    let (accessibility, monitoring) = clipboard_capabilities();
    accessibility && monitoring
}

pub(super) fn clipboard() -> (Status, Status) {
    let (accessibility, monitoring) = clipboard_capabilities();
    let status = |ready| {
        if ready {
            Status::Granted
        } else {
            Status::Ineffective
        }
    };
    (status(accessibility), status(monitoring))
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
            b"missing\n" => Status::Ineffective,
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

pub(super) async fn wake_for_network_access() -> Status {
    let mut command = Command::new("/usr/bin/pmset");
    command.kill_on_drop(true).args(["-g", "custom"]);
    match tokio::time::timeout(Duration::from_secs(2), command.output()).await {
        Ok(Ok(result)) if result.status.success() => {
            parse_pmset_womp(&String::from_utf8_lossy(&result.stdout))
        }
        _ => Status::Unknown,
    }
}

fn parse_pmset_womp(output: &str) -> Status {
    let mut in_ac_power = false;
    let mut ac_womp = None;
    let mut any_womp = None;
    for raw_line in output.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if line.ends_with(':') {
            in_ac_power = line.eq_ignore_ascii_case("AC Power:");
            continue;
        }
        let mut parts = line.split_whitespace();
        if parts.next() == Some("womp") {
            let enabled = match parts.next() {
                Some("1") => Some(true),
                Some("0") => Some(false),
                _ => None,
            };
            if let Some(enabled) = enabled {
                if in_ac_power {
                    ac_womp = Some(enabled);
                }
                any_womp.get_or_insert(enabled);
                if enabled {
                    any_womp = Some(true);
                }
            }
        }
    }
    match ac_womp.or(any_womp) {
        Some(true) => Status::Granted,
        Some(false) => Status::Missing,
        None => Status::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_marker(directory: &Path, executable: &Path, permission: Permission) {
        let entry = PermissionReopen {
            executable: executable.into(),
            permission,
        };
        std::fs::write(
            directory.join(REOPEN_FILE),
            serde_json::to_vec(&entry).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn reopen_honors_the_installation_and_is_consumed_once() {
        let directory = tempfile::tempdir().unwrap();
        let installed = Path::new("/Applications/ScreenSwitch.app/Contents/MacOS/ScreenSwitch");
        write_marker(directory.path(), installed, Permission::InputMonitoring);
        assert!(take_reopen(
            directory.path(),
            Path::new("/test/ScreenSwitch"),
            REOPEN_TTL
        )
        .is_none());
        assert!(matches!(
            take_reopen(directory.path(), installed, REOPEN_TTL),
            Some(Permission::InputMonitoring)
        ));
        assert!(take_reopen(directory.path(), installed, REOPEN_TTL).is_none());
    }

    #[test]
    fn reopen_ignores_expired_markers_and_helper_permissions() {
        let directory = tempfile::tempdir().unwrap();
        let app = Path::new("/test/ScreenSwitch");
        write_marker(directory.path(), app, Permission::ClipboardAccessibility);
        assert!(take_reopen(directory.path(), app, Duration::ZERO).is_none());
        assert!(!directory.path().join(REOPEN_FILE).exists());
        write_marker(directory.path(), app, Permission::DeskflowAccessibility);
        assert!(take_reopen(directory.path(), app, REOPEN_TTL).is_none());
    }

    #[test]
    fn parses_pmset_womp_across_mac_power_profiles() {
        let laptop_disabled = "\
Battery Power:
 standby 1
 womp 0
AC Power:
 womp 0
";
        assert_eq!(parse_pmset_womp(laptop_disabled), Status::Missing);

        let laptop_ac_enabled = "\
Battery Power:
 womp 0
AC Power:
 womp 1
";
        assert_eq!(parse_pmset_womp(laptop_ac_enabled), Status::Granted);

        let desktop_or_global = "\
System-wide power settings:
Currently in use:
 womp 1
";
        assert_eq!(parse_pmset_womp(desktop_or_global), Status::Granted);
        assert_eq!(parse_pmset_womp(""), Status::Unknown);
    }
}
