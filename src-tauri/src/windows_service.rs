//! Protected Windows LocalSystem service launcher for Deskflow.
//!
//! Running Deskflow from an unprivileged user session cannot cross Windows UIPI
//! or open the `WinSta0\Winlogon` secure desktop (sign-in, lock screen, UAC).
//! When authorized by an administrator, this module installs a locked-down
//! service under `%ProgramData%\ScreenSwitch` that duplicates the active
//! console `winlogon.exe` primary token (`SYSTEM` + `TokenUIAccess`) to run the
//! verified bundled `deskflow-core.exe`.

use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const SERVICE_NAME: &str = "ScreenSwitchInputService";
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const UPDATER_MINISIGN_PUBKEY: &str =
    "RWRxH4XCw9WnabyJNjLhGXwzHY1an9FLowN0XTIeZosoW274O+mXOE/b";
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const TRUST_MANIFEST_NAME: &str = "windows-service-trust.json";
#[cfg_attr(not(windows), allow(dead_code))]
const PIPE_NAME: &str = r"\\.\pipe\ScreenSwitchInputService";
#[cfg_attr(not(windows), allow(dead_code))]
const MAX_REQUEST_BYTES: usize = 40 * 1024;

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn protected_root() -> PathBuf {
    let base = std::env::var_os("ProgramData")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    base.join("ScreenSwitch")
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn protected_service_exe() -> PathBuf {
    protected_root().join("service").join("ScreenSwitch.exe")
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn protected_deskflow_dir() -> PathBuf {
    protected_root().join("deskflow")
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn protected_engine_path() -> PathBuf {
    protected_deskflow_dir()
        .join("runtime")
        .join("deskflow-core.exe")
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn protected_session_dir() -> PathBuf {
    protected_root().join("session")
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn protected_ipc_dir() -> PathBuf {
    protected_session_dir().join("ipc")
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ServiceStartRequest {
    pub host: bool,
    pub settings_ini: String,
    pub server_conf: Option<String>,
    pub certificate_pem: String,
    pub peer_fingerprint: String,
    pub backspace_to_delete: bool,
}

impl ServiceStartRequest {
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            self.settings_ini.len() <= 16_384 && !self.settings_ini.contains('\0'),
            "invalid Deskflow settings"
        );
        if self.host {
            let server = self
                .server_conf
                .as_deref()
                .context("missing server config for host")?;
            ensure!(
                server.len() <= 8_192 && !server.contains('\0'),
                "invalid Deskflow server config"
            );
        }
        ensure!(
            self.certificate_pem.len() <= 16_384
                && !self.certificate_pem.contains('\0')
                && self.certificate_pem.contains("BEGIN CERTIFICATE"),
            "invalid TLS certificate"
        );
        ensure!(
            self.peer_fingerprint.len() == 64
                && self
                    .peer_fingerprint
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "invalid peer TLS fingerprint"
        );
        Ok(())
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn bind_protected_paths(&self, cert_path: &str, server_path: &str) -> String {
        let mut out = String::with_capacity(self.settings_ini.len() + 128);
        for line in self.settings_ini.lines() {
            if line.starts_with("certificate=") {
                out.push_str(&format!("certificate={cert_path}\n"));
            } else if line.starts_with("externalConfigFile=") {
                out.push_str(&format!("externalConfigFile={server_path}\n"));
            } else {
                out.push_str(line);
                out.push('\n');
            }
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) struct ServiceTrustManifest {
    pub version: u32,
    pub service_exe_sha256: String,
    pub deskflow_archive_sha256: String,
    pub signature: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) struct ServiceUpgradeRequest {
    pub source_exe: String,
    pub source_archive: String,
    pub service_exe_sha256: String,
    pub deskflow_archive_sha256: String,
    pub signature: String,
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn service_trust_payload(exe_sha256: &str, archive_sha256: &str) -> String {
    format!("screenswitch-windows-service-v1\nexe:{exe_sha256}\narchive:{archive_sha256}\n")
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn verify_service_trust_signature(
    pubkey_base64: &str,
    exe_sha256: &str,
    archive_sha256: &str,
    signature_text: &str,
) -> Result<()> {
    ensure!(is_sha256_hex(exe_sha256), "invalid service binary digest");
    ensure!(
        is_sha256_hex(archive_sha256),
        "invalid deskflow archive digest"
    );
    ensure!(
        !signature_text.contains('\0') && signature_text.len() <= 4096,
        "invalid service signature"
    );
    let key = minisign_verify::PublicKey::from_base64(pubkey_base64)
        .map_err(|err| anyhow::anyhow!("invalid updater public key: {err}"))?;
    let signature = minisign_verify::Signature::decode(signature_text.trim())
        .map_err(|err| anyhow::anyhow!("invalid service trust signature: {err}"))?;
    let payload = service_trust_payload(exe_sha256, archive_sha256);
    key.verify(payload.as_bytes(), &signature, false)
        .map_err(|err| anyhow::anyhow!("service trust signature verification failed: {err}"))?;
    Ok(())
}

impl ServiceUpgradeRequest {
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            !self.source_exe.is_empty()
                && self.source_exe.len() <= 4096
                && !self.source_exe.contains('\0'),
            "invalid source executable path"
        );
        ensure!(
            !self.source_archive.is_empty()
                && self.source_archive.len() <= 4096
                && !self.source_archive.contains('\0'),
            "invalid source archive path"
        );
        verify_service_trust_signature(
            UPDATER_MINISIGN_PUBKEY,
            &self.service_exe_sha256,
            &self.deskflow_archive_sha256,
            &self.signature,
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "camelCase")]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) enum ServiceCommand {
    Start {
        #[serde(flatten)]
        request: ServiceStartRequest,
    },
    Upgrade {
        #[serde(flatten)]
        request: ServiceUpgradeRequest,
    },
    Stop,
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn extend_env_block(base: &[u16], extra: &[(&str, &str)]) -> Vec<u16> {
    let mut entries: Vec<String> = Vec::new();
    let mut start = 0;
    while start < base.len() {
        let Some(end_rel) = base[start..].iter().position(|&unit| unit == 0) else {
            break;
        };
        if end_rel == 0 {
            break;
        }
        let item = String::from_utf16_lossy(&base[start..start + end_rel]);
        let key = item.split_once('=').map(|(k, _)| k).unwrap_or("");
        if !extra
            .iter()
            .any(|(override_key, _)| override_key.eq_ignore_ascii_case(key))
        {
            entries.push(item);
        }
        start += end_rel + 1;
    }
    for (key, value) in extra {
        entries.push(format!("{key}={value}"));
    }
    let mut out = Vec::new();
    for entry in entries {
        out.extend(entry.encode_utf16());
        out.push(0);
    }
    out.push(0);
    out
}

#[cfg(windows)]
mod platform {
    use super::*;
    use anyhow::bail;
    use std::ffi::{c_void, OsString};
    use std::fs;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use std::path::Path;
    use std::ptr::{null, null_mut};
    use std::sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Condvar, Mutex, OnceLock,
    };
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{
        CloseHandle, LocalFree, ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_DOES_NOT_EXIST,
        GENERIC_READ, GENERIC_WRITE, HANDLE, HLOCAL, HWND, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SetNamedSecurityInfoW, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::{
        DuplicateTokenEx, SecurityImpersonation, SetTokenInformation, TokenPrimary, TokenUIAccess,
        ACL, DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
        SECURITY_ATTRIBUTES, TOKEN_ALL_ACCESS, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_QUERY,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_SHARE_NONE, OPEN_EXISTING,
        PIPE_ACCESS_DUPLEX, SYNCHRONIZE,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Environment::{
        CreateEnvironmentBlock, DestroyEnvironmentBlock,
    };
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, CreatePipe, DisconnectNamedPipe,
        GetNamedPipeClientProcessId, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
        PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };
    use windows_sys::Win32::System::RemoteDesktop::{
        ProcessIdToSessionId, WTSGetActiveConsoleSessionId,
    };
    use windows_sys::Win32::System::Services::{
        ChangeServiceConfigW, CloseServiceHandle, ControlService, CreateServiceW, OpenSCManagerW,
        OpenServiceW, QueryServiceStatusEx, RegisterServiceCtrlHandlerExW, SetServiceStatus,
        StartServiceCtrlDispatcherW, StartServiceW, SC_MANAGER_ALL_ACCESS, SC_MANAGER_CONNECT,
        SC_STATUS_PROCESS_INFO, SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP, SERVICE_AUTO_START,
        SERVICE_CONTROL_INTERROGATE, SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP,
        SERVICE_ERROR_NORMAL, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START_PENDING,
        SERVICE_STATUS, SERVICE_STATUS_CURRENT_STATE, SERVICE_STATUS_HANDLE,
        SERVICE_STATUS_PROCESS, SERVICE_STOPPED, SERVICE_STOP_PENDING, SERVICE_TABLE_ENTRYW,
        SERVICE_WIN32_OWN_PROCESS,
    };
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    use windows_sys::Win32::System::Threading::{
        CreateEventW, CreateProcessAsUserW, GetExitCodeProcess, OpenProcess, OpenProcessToken,
        SetEvent, TerminateProcess, WaitForMultipleObjects, WaitForSingleObject, CREATE_NO_WINDOW,
        CREATE_UNICODE_ENVIRONMENT, DETACHED_PROCESS, INFINITE, PROCESS_INFORMATION,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, STARTF_USESHOWWINDOW,
        STARTF_USESTDHANDLES, STARTUPINFOW,
    };
    use windows_sys::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS,
        SHELLEXECUTEINFOW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    const ARCHIVE_RECEIPT: &str = "archive.sha256";
    const SERVICE_RECEIPT: &str = "service.sha256";
    // SYSTEM and Built-in Administrators: Full; Built-in Users: Read + Execute.
    const SDDL_PROTECTED_PROGRAM_DATA: &str =
        "D:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)";
    // SYSTEM and Built-in Administrators: Full only (protects TLS key material).
    const SDDL_ADMIN_ONLY: &str = "D:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";
    // Interactive users may write/rename route files in the IPC mailbox.
    const SDDL_IPC_DIR: &str = "D:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1301bf;;;IU)";
    // Local pipe access for Interactive Users, Admins, and SYSTEM.
    const SDDL_PIPE: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)";

    static SERVICE_STATUS_HANDLE_CELL: OnceLock<isize> = OnceLock::new();
    static STOP_EVENT_CELL: OnceLock<isize> = OnceLock::new();
    static SERVICE_STOPPING: AtomicBool = AtomicBool::new(false);
    static SERVICE_UPGRADE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    static CLIENT_UPGRADE_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    static CLIENT_UPGRADE_FAILED: AtomicBool = AtomicBool::new(false);

    struct ServiceHandle(windows_sys::Win32::System::Services::SC_HANDLE);
    impl Drop for ServiceHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CloseServiceHandle(self.0) };
            }
        }
    }

    struct EnvBlock(*mut c_void);
    impl Drop for EnvBlock {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { DestroyEnvironmentBlock(self.0) };
            }
        }
    }

    struct LocalSd(PSECURITY_DESCRIPTOR);
    impl LocalSd {
        fn from_sddl(sddl: &str) -> Result<Self> {
            let wide = wide_null(sddl);
            let mut sd: PSECURITY_DESCRIPTOR = null_mut();
            let ok = unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    wide.as_ptr(),
                    1,
                    &mut sd,
                    null_mut(),
                )
            };
            ensure!(ok != 0 && !sd.is_null(), "invalid SDDL security descriptor");
            Ok(Self(sd))
        }
    }
    impl Drop for LocalSd {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { LocalFree(self.0 as HLOCAL) };
            }
        }
    }

    fn wide_null(value: &str) -> Vec<u16> {
        OsString::from(value)
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect()
    }

    fn path_wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain([0]).collect()
    }

    fn apply_file_sddl(path: &Path, sddl: &str) -> Result<()> {
        use windows_sys::Win32::Security::GetSecurityDescriptorDacl;
        let sd = LocalSd::from_sddl(sddl)?;
        let mut present = 0;
        let mut dacl: *mut ACL = null_mut();
        let mut defaulted = 0;
        let ok =
            unsafe { GetSecurityDescriptorDacl(sd.0, &mut present, &mut dacl, &mut defaulted) };
        ensure!(ok != 0 && present != 0, "missing DACL in descriptor");
        let target = path_wide(path);
        let status = unsafe {
            SetNamedSecurityInfoW(
                target.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                dacl,
                null_mut(),
            )
        };
        ensure!(status == 0, "SetNamedSecurityInfoW failed: {status}");
        Ok(())
    }

    fn quote_arg(value: &str) -> String {
        format!("\"{}\"", value.replace('"', "\\\""))
    }

    fn qt_escaped(path: &Path) -> Result<String> {
        let raw = path
            .to_str()
            .context("non-Unicode path")?
            .replace('\\', "/");
        ensure!(!raw.chars().any(char::is_control), "invalid path");
        Ok(format!("\"{}\"", raw.replace('"', "\\\"")))
    }

    fn sha256_file(path: &Path) -> Result<String> {
        use sha2::{Digest, Sha256};
        use std::io::Read;

        let mut file = fs::File::open(path)?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 8192];
        loop {
            let read = file.read(&mut buf)?;
            if read == 0 {
                break;
            }
            hasher.update(&buf[..read]);
        }
        Ok(hex::encode(hasher.finalize()))
    }

    fn current_exe_sha256() -> Option<&'static str> {
        static SHA: OnceLock<Option<String>> = OnceLock::new();
        SHA.get_or_init(|| {
            let exe = std::env::current_exe().ok()?;
            sha256_file(&exe).ok()
        })
        .as_deref()
    }

    fn system_directory() -> Result<PathBuf> {
        let mut system = vec![0u16; 32_768];
        let len = unsafe { GetSystemDirectoryW(system.as_mut_ptr(), system.len() as u32) } as usize;
        ensure!(len > 0 && len < system.len(), "missing System32 directory");
        Ok(PathBuf::from(OsString::from_wide(&system[..len])))
    }

    pub(crate) fn status(expected_archive_sha256: &str) -> bool {
        if !protected_engine_path().is_file() {
            return false;
        }
        let Ok(receipt) = fs::read_to_string(protected_deskflow_dir().join(ARCHIVE_RECEIPT)) else {
            return false;
        };
        if receipt.trim() != expected_archive_sha256 {
            return false;
        }
        let Some(expected_exe_sha) = current_exe_sha256() else {
            return false;
        };
        let Ok(service_receipt) =
            fs::read_to_string(protected_root().join("service").join(SERVICE_RECEIPT))
        else {
            return false;
        };
        if service_receipt.trim() != expected_exe_sha {
            return false;
        }
        service_running().unwrap_or(false)
    }

    fn service_status() -> Result<Option<SERVICE_STATUS_PROCESS>> {
        let scm = ServiceHandle(unsafe { OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT) });
        if scm.0.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        let name = wide_null(SERVICE_NAME);
        let svc =
            ServiceHandle(unsafe { OpenServiceW(scm.0, name.as_ptr(), SERVICE_QUERY_STATUS) });
        if svc.0.is_null() {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST as i32) {
                return Ok(None);
            }
            return Err(err.into());
        }
        let mut proc_status: SERVICE_STATUS_PROCESS = unsafe { std::mem::zeroed() };
        let mut needed = 0u32;
        let ok = unsafe {
            QueryServiceStatusEx(
                svc.0,
                SC_STATUS_PROCESS_INFO,
                (&mut proc_status as *mut SERVICE_STATUS_PROCESS).cast(),
                std::mem::size_of::<SERVICE_STATUS_PROCESS>() as u32,
                &mut needed,
            )
        };
        ensure!(ok != 0, "QueryServiceStatusEx failed");
        Ok(Some(proc_status))
    }

    fn service_running() -> Result<bool> {
        Ok(service_status()?.is_some_and(|status| status.dwCurrentState == SERVICE_RUNNING))
    }

    pub(crate) fn authorize(
        source_deskflow_dir: &Path,
        expected_archive_sha256: &str,
        owner_hwnd: isize,
    ) -> Result<bool> {
        let exe = std::env::current_exe().context("missing current executable")?;
        let program = path_wide(&exe);
        let source_arg = source_deskflow_dir
            .to_str()
            .context("non-Unicode Deskflow path")?;
        let params = format!("--authorize-windows-service {}", quote_arg(source_arg));
        let params_w = wide_null(&params);
        let verb = wide_null("runas");
        let mut request = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
            hwnd: owner_hwnd as HWND,
            lpVerb: verb.as_ptr(),
            lpFile: program.as_ptr(),
            lpParameters: params_w.as_ptr(),
            nShow: SW_HIDE as i32,
            ..Default::default()
        };
        unsafe {
            if ShellExecuteExW(&mut request) == 0 {
                let err = std::io::Error::last_os_error();
                if err.raw_os_error()
                    == Some(windows_sys::Win32::Foundation::ERROR_CANCELLED as i32)
                {
                    return Ok(false);
                }
                return Err(err.into());
            }
            ensure!(
                request.hProcess != INVALID_HANDLE_VALUE && !request.hProcess.is_null(),
                "no elevation handle returned"
            );
            let _proc = OwnedHandle::from_raw_handle(request.hProcess);
            ensure!(
                WaitForSingleObject(request.hProcess, INFINITE) == WAIT_OBJECT_0,
                "elevated helper failed to wait"
            );
            let mut exit_code = 1u32;
            ensure!(
                GetExitCodeProcess(request.hProcess, &mut exit_code) != 0,
                "cannot inspect service setup exit code"
            );
            ensure!(exit_code == 0, "service setup exited with {exit_code}");
        }
        ensure!(
            status(expected_archive_sha256),
            "Windows service did not reach running state"
        );
        CLIENT_UPGRADE_FAILED.store(false, Ordering::Release);
        Ok(true)
    }

    pub(crate) fn maybe_run_cli() -> Option<i32> {
        let mut args = std::env::args_os().skip(1);
        let first = args.next()?;
        let flag = first.to_string_lossy();
        if flag == "--windows-input-service" {
            return Some(match run_windows_service() {
                Ok(()) => 0,
                Err(_) => 1,
            });
        }
        if flag == "--authorize-windows-service" {
            let Some(source) = args.next() else {
                return Some(2);
            };
            return Some(match install_and_start_service(Path::new(&source)) {
                Ok(()) => 0,
                Err(_) => 1,
            });
        }
        if flag == "--restart-windows-service" {
            let old_pid = args
                .next()
                .and_then(|arg| arg.to_string_lossy().parse::<u32>().ok())
                .unwrap_or(0);
            return Some(match restart_windows_service(old_pid) {
                Ok(()) => 0,
                Err(_) => 1,
            });
        }
        None
    }

    fn terminate_pid(pid: u32) {
        if pid == 0 {
            return;
        }
        let handle = unsafe { OpenProcess(PROCESS_TERMINATE | SYNCHRONIZE, 0, pid) };
        if !handle.is_null() {
            let _guard = unsafe { OwnedHandle::from_raw_handle(handle) };
            unsafe {
                TerminateProcess(handle, 1);
                WaitForSingleObject(handle, 2000);
            }
        }
    }

    fn terminate_named_processes(exe_name: &str) {
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot == INVALID_HANDLE_VALUE {
            return;
        }
        let _snap_guard = unsafe { OwnedHandle::from_raw_handle(snapshot) };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..unsafe { std::mem::zeroed() }
        };
        if unsafe { Process32FirstW(snapshot, &mut entry) } == 0 {
            return;
        }
        loop {
            let end = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let exe = String::from_utf16_lossy(&entry.szExeFile[..end]);
            if exe.eq_ignore_ascii_case(exe_name) {
                terminate_pid(entry.th32ProcessID);
            }
            if unsafe { Process32NextW(snapshot, &mut entry) } == 0 {
                break;
            }
        }
    }

    fn stop_existing_service(
        existing: windows_sys::Win32::System::Services::SC_HANDLE,
        fallback_pid: u32,
        graceful_timeout: Duration,
    ) {
        let mut stopped = SERVICE_STATUS::default();
        let _ = unsafe { ControlService(existing, SERVICE_CONTROL_STOP, &mut stopped) };
        let deadline = Instant::now() + graceful_timeout;
        while Instant::now() < deadline {
            if matches!(
                service_status(),
                Ok(None)
                    | Ok(Some(SERVICE_STATUS_PROCESS {
                        dwCurrentState: SERVICE_STOPPED,
                        ..
                    }))
            ) {
                return;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        let pid = service_status()
            .ok()
            .flatten()
            .and_then(|s| {
                (s.dwCurrentState != SERVICE_STOPPED && s.dwProcessId != 0).then_some(s.dwProcessId)
            })
            .or_else(|| (fallback_pid != 0).then_some(fallback_pid));
        if let Some(pid) = pid {
            terminate_pid(pid);
        }
        let kill_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < kill_deadline {
            if matches!(
                service_status(),
                Ok(None)
                    | Ok(Some(SERVICE_STATUS_PROCESS {
                        dwCurrentState: SERVICE_STOPPED,
                        ..
                    }))
            ) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn wait_pid_exit(pid: u32) {
        if pid == 0 {
            return;
        }
        let handle = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
        if !handle.is_null() {
            let _guard = unsafe { OwnedHandle::from_raw_handle(handle) };
            unsafe { WaitForSingleObject(handle, 2000) };
        }
    }

    fn cleanup_stale_old_binary() {
        let old_exe = protected_root()
            .join("service")
            .join("ScreenSwitch.exe.old");
        for _ in 0..10 {
            if !old_exe.exists() || fs::remove_file(&old_exe).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn start_and_wait_service(svc: windows_sys::Win32::System::Services::SC_HANDLE) -> Result<()> {
        for attempt in 0..5 {
            let started = unsafe { StartServiceW(svc, 0, null()) };
            if started != 0 {
                break;
            }
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(ERROR_SERVICE_ALREADY_RUNNING as i32) {
                break;
            }
            if attempt == 4 {
                bail!("StartServiceW failed: {err}");
            }
            std::thread::sleep(Duration::from_millis(120));
        }
        for _ in 0..40 {
            if service_running().unwrap_or(false) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        bail!("ScreenSwitchInputService did not enter running state");
    }

    fn restart_windows_service(old_pid: u32) -> Result<()> {
        let scm = ServiceHandle(unsafe { OpenSCManagerW(null(), null(), SC_MANAGER_ALL_ACCESS) });
        ensure!(!scm.0.is_null(), "OpenSCManagerW failed");
        let svc_name = wide_null(SERVICE_NAME);
        let svc = ServiceHandle(unsafe {
            OpenServiceW(
                scm.0,
                svc_name.as_ptr(),
                windows_sys::Win32::System::Services::SERVICE_ALL_ACCESS,
            )
        });
        ensure!(!svc.0.is_null(), "OpenServiceW failed");
        stop_existing_service(svc.0, old_pid, Duration::from_secs(5));
        wait_pid_exit(old_pid);
        cleanup_stale_old_binary();
        start_and_wait_service(svc.0)
    }

    fn replace_protected_service_binary(staged_exe: &Path, service_dir: &Path) -> Result<()> {
        let target_exe = service_dir.join("ScreenSwitch.exe");
        let next_exe = service_dir.join("ScreenSwitch.exe.new");
        let backup_exe = service_dir.join("ScreenSwitch.exe.old");
        let _ = fs::remove_file(&next_exe);
        fs::copy(staged_exe, &next_exe).context("cannot copy staged service binary")?;
        let _ = fs::remove_file(&backup_exe);
        if target_exe.exists() {
            fs::rename(&target_exe, &backup_exe).context("cannot rotate running service binary")?;
            if let Err(err) = fs::rename(&next_exe, &target_exe) {
                let _ = fs::rename(&backup_exe, &target_exe);
                return Err(err).context("cannot publish upgraded service binary");
            }
        } else {
            fs::rename(&next_exe, &target_exe).context("cannot install service binary")?;
        }
        let _ = fs::remove_file(&backup_exe);
        Ok(())
    }

    fn install_and_start_service(source_deskflow: &Path) -> Result<()> {
        let source_exe = source_deskflow.join("runtime").join("deskflow-core.exe");
        let source_receipt = source_deskflow.join(ARCHIVE_RECEIPT);
        ensure!(source_exe.is_file(), "source deskflow-core.exe missing");
        ensure!(source_receipt.is_file(), "source archive.sha256 missing");

        let root = protected_root();
        let service_dir = root.join("service");
        let deskflow_dir = protected_deskflow_dir();
        let session_dir = protected_session_dir();
        let ipc_dir = protected_ipc_dir();
        fs::create_dir_all(&service_dir)?;
        fs::create_dir_all(&session_dir)?;
        fs::create_dir_all(&ipc_dir)?;
        apply_file_sddl(&root, SDDL_PROTECTED_PROGRAM_DATA)?;
        apply_file_sddl(&session_dir, SDDL_ADMIN_ONLY)?;
        apply_file_sddl(&ipc_dir, SDDL_IPC_DIR)?;

        let current_exe = std::env::current_exe()?;
        let target_exe = protected_service_exe();

        let scm = ServiceHandle(unsafe { OpenSCManagerW(null(), null(), SC_MANAGER_ALL_ACCESS) });
        ensure!(!scm.0.is_null(), "OpenSCManagerW failed");
        let svc_name = wide_null(SERVICE_NAME);
        let existing = ServiceHandle(unsafe {
            OpenServiceW(
                scm.0,
                svc_name.as_ptr(),
                windows_sys::Win32::System::Services::SERVICE_ALL_ACCESS,
            )
        });
        if !existing.0.is_null() {
            stop_existing_service(existing.0, 0, Duration::from_secs(3));
        }
        // A prior wedged service session can leave deskflow-core.exe holding files open.
        terminate_named_processes("deskflow-core.exe");

        replace_protected_service_binary(&current_exe, &service_dir)?;
        if let Some(sha) = current_exe_sha256() {
            fs::write(service_dir.join(SERVICE_RECEIPT), format!("{sha}\n"))?;
        }
        copy_dir_replace(source_deskflow, &deskflow_dir)?;
        apply_file_sddl(&service_dir, SDDL_PROTECTED_PROGRAM_DATA)?;
        apply_file_sddl(&deskflow_dir, SDDL_PROTECTED_PROGRAM_DATA)?;
        ensure_service_firewall_rule(&protected_engine_path())?;

        let bin_path = format!(
            "{} --windows-input-service",
            quote_arg(&target_exe.to_string_lossy())
        );
        let bin_path_w = wide_null(&bin_path);
        let display_w = wide_null("ScreenSwitch Input Service");
        let svc = if !existing.0.is_null() {
            let ok = unsafe {
                ChangeServiceConfigW(
                    existing.0,
                    SERVICE_WIN32_OWN_PROCESS,
                    SERVICE_AUTO_START,
                    SERVICE_ERROR_NORMAL,
                    bin_path_w.as_ptr(),
                    null(),
                    null_mut(),
                    null(),
                    null(),
                    null(),
                    display_w.as_ptr(),
                )
            };
            ensure!(ok != 0, "ChangeServiceConfigW failed");
            existing
        } else {
            let handle = ServiceHandle(unsafe {
                CreateServiceW(
                    scm.0,
                    svc_name.as_ptr(),
                    display_w.as_ptr(),
                    windows_sys::Win32::System::Services::SERVICE_ALL_ACCESS,
                    SERVICE_WIN32_OWN_PROCESS,
                    SERVICE_AUTO_START,
                    SERVICE_ERROR_NORMAL,
                    bin_path_w.as_ptr(),
                    null(),
                    null_mut(),
                    null(),
                    null(),
                    null(),
                )
            });
            ensure!(!handle.0.is_null(), "CreateServiceW failed");
            handle
        };
        start_and_wait_service(svc.0)
    }

    fn perform_self_upgrade(request: &ServiceUpgradeRequest) -> Result<()> {
        use std::os::windows::process::CommandExt;

        let _guard = SERVICE_UPGRADE_LOCK
            .get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap();

        let root = protected_root();
        let service_dir = root.join("service");
        let deskflow_dir = protected_deskflow_dir();
        let service_staging = root.join("service-staging");
        let deskflow_staging = root.join("deskflow-staging");

        if service_staging.exists() {
            let _ = fs::remove_dir_all(&service_staging);
        }
        if deskflow_staging.exists() {
            let _ = fs::remove_dir_all(&deskflow_staging);
        }
        fs::create_dir_all(&service_dir)?;
        fs::create_dir_all(&service_staging)?;
        fs::create_dir_all(&deskflow_staging)?;
        apply_file_sddl(&root, SDDL_PROTECTED_PROGRAM_DATA)?;
        apply_file_sddl(&service_staging, SDDL_ADMIN_ONLY)?;
        apply_file_sddl(&deskflow_staging, SDDL_ADMIN_ONLY)?;

        let result = (|| -> Result<()> {
            let staged_exe = service_staging.join("ScreenSwitch.exe");
            fs::copy(&request.source_exe, &staged_exe)
                .context("cannot stage upgraded service binary")?;
            let actual_exe_sha = sha256_file(&staged_exe)?;
            ensure!(
                actual_exe_sha == request.service_exe_sha256,
                "staged service binary digest mismatch"
            );

            let staged_archive = deskflow_staging.join("runtime.tar.gz");
            fs::copy(&request.source_archive, &staged_archive)
                .context("cannot stage upgraded Deskflow archive")?;
            let actual_archive_sha = sha256_file(&staged_archive)?;
            ensure!(
                actual_archive_sha == request.deskflow_archive_sha256,
                "staged Deskflow archive digest mismatch"
            );

            let tar = system_directory()?.join("tar.exe");
            let extract = std::process::Command::new(tar)
                .creation_flags(CREATE_NO_WINDOW)
                .arg("-xzf")
                .arg(&staged_archive)
                .arg("-C")
                .arg(&deskflow_staging)
                .output()?;
            ensure!(
                extract.status.success(),
                "cannot extract upgraded Deskflow archive"
            );
            let _ = fs::remove_file(&staged_archive);
            ensure!(
                deskflow_staging
                    .join("runtime")
                    .join("deskflow-core.exe")
                    .is_file(),
                "extracted Deskflow engine missing"
            );
            fs::write(
                deskflow_staging.join(ARCHIVE_RECEIPT),
                &request.deskflow_archive_sha256,
            )?;

            preempt_active_session();
            terminate_named_processes("deskflow-core.exe");

            if deskflow_dir.exists() {
                let backup = root.join("deskflow-old");
                if backup.exists() {
                    let _ = fs::remove_dir_all(&backup);
                }
                fs::rename(&deskflow_dir, &backup)?;
                if let Err(err) = fs::rename(&deskflow_staging, &deskflow_dir) {
                    let _ = fs::rename(&backup, &deskflow_dir);
                    return Err(err.into());
                }
                let _ = fs::remove_dir_all(&backup);
            } else {
                fs::rename(&deskflow_staging, &deskflow_dir)?;
            }
            apply_file_sddl(&deskflow_dir, SDDL_PROTECTED_PROGRAM_DATA)?;
            ensure_service_firewall_rule(&protected_engine_path())?;

            replace_protected_service_binary(&staged_exe, &service_dir)?;
            fs::write(
                service_dir.join(SERVICE_RECEIPT),
                format!("{}\n", request.service_exe_sha256),
            )?;
            apply_file_sddl(&service_dir, SDDL_PROTECTED_PROGRAM_DATA)?;
            Ok(())
        })();

        let _ = fs::remove_dir_all(&service_staging);
        let _ = fs::remove_dir_all(&deskflow_staging);
        result
    }

    fn copy_dir_replace(src: &Path, dst: &Path) -> Result<()> {
        let staging = dst.with_file_name("deskflow-staging");
        if staging.exists() {
            fs::remove_dir_all(&staging)?;
        }
        copy_dir_recursive(src, &staging)?;
        if dst.exists() {
            let backup = dst.with_file_name("deskflow-old");
            if backup.exists() {
                let _ = fs::remove_dir_all(&backup);
            }
            fs::rename(dst, &backup)?;
            if let Err(err) = fs::rename(&staging, dst) {
                let _ = fs::rename(&backup, dst);
                return Err(err.into());
            }
            let _ = fs::remove_dir_all(&backup);
        } else {
            fs::rename(&staging, dst)?;
        }
        Ok(())
    }

    fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            let ty = entry.file_type()?;
            let to = dst.join(entry.file_name());
            if ty.is_dir() {
                copy_dir_recursive(&entry.path(), &to)?;
            } else if ty.is_file() {
                fs::copy(entry.path(), &to)?;
            }
        }
        Ok(())
    }

    fn ensure_service_firewall_rule(engine: &Path) -> Result<()> {
        let system_dir = system_directory()?;
        let netsh = system_dir.join("netsh.exe");
        let rule_name = "ScreenSwitch Elevated Input Service TCP 48220";
        let _ = std::process::Command::new(&netsh)
            .args([
                "advfirewall",
                "firewall",
                "delete",
                "rule",
                &format!("name={rule_name}"),
            ])
            .status();
        let output = std::process::Command::new(&netsh)
            .args([
                "advfirewall",
                "firewall",
                "add",
                "rule",
                &format!("name={rule_name}"),
                "dir=in",
                "action=allow",
                "enable=yes",
                "profile=private,public",
                "remoteip=localsubnet",
                "protocol=TCP",
                &format!("localport={}", crate::sharing::PORT),
                &format!("program={}", engine.display()),
            ])
            .output()?;
        ensure!(output.status.success(), "netsh failed adding firewall rule");
        Ok(())
    }

    fn run_windows_service() -> Result<()> {
        let mut name = wide_null(SERVICE_NAME);
        let table = [
            SERVICE_TABLE_ENTRYW {
                lpServiceName: name.as_mut_ptr(),
                lpServiceProc: Some(service_main),
            },
            SERVICE_TABLE_ENTRYW {
                lpServiceName: null_mut(),
                lpServiceProc: None,
            },
        ];
        ensure!(
            unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) } != 0,
            "StartServiceCtrlDispatcherW failed"
        );
        Ok(())
    }

    fn set_service_status(state: SERVICE_STATUS_CURRENT_STATE, wait_hint_ms: u32) {
        let Some(&raw_handle) = SERVICE_STATUS_HANDLE_CELL.get() else {
            return;
        };
        let handle = raw_handle as SERVICE_STATUS_HANDLE;
        let controls = if state == SERVICE_RUNNING {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
        } else {
            0
        };
        let status = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: state,
            dwControlsAccepted: controls,
            dwWin32ExitCode: 0,
            dwServiceSpecificExitCode: 0,
            dwCheckPoint: 0,
            dwWaitHint: wait_hint_ms,
        };
        unsafe { SetServiceStatus(handle, &status) };
    }

    fn wake_pipe_listener() {
        let pipe_name = wide_null(PIPE_NAME);
        let handle = unsafe {
            CreateFileW(
                pipe_name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_NONE,
                null(),
                OPEN_EXISTING,
                0,
                null_mut(),
            )
        };
        if handle != INVALID_HANDLE_VALUE {
            unsafe { CloseHandle(handle) };
        }
    }

    unsafe extern "system" fn service_ctrl_handler(
        control: u32,
        _event_type: u32,
        _event_data: *mut c_void,
        _context: *mut c_void,
    ) -> u32 {
        match control {
            SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
                SERVICE_STOPPING.store(true, Ordering::Release);
                set_service_status(SERVICE_STOP_PENDING, 3000);
                if let Some(&event_raw) = STOP_EVENT_CELL.get() {
                    unsafe { SetEvent(event_raw as HANDLE) };
                }
                wake_pipe_listener();
                0
            }
            SERVICE_CONTROL_INTERROGATE => 0,
            _ => 0,
        }
    }

    unsafe extern "system" fn service_main(_argc: u32, _argv: *mut windows_sys::core::PWSTR) {
        let name = wide_null(SERVICE_NAME);
        let status_handle = unsafe {
            RegisterServiceCtrlHandlerExW(name.as_ptr(), Some(service_ctrl_handler), null_mut())
        };
        if status_handle.is_null() {
            return;
        }
        let _ = SERVICE_STATUS_HANDLE_CELL.set(status_handle as isize);
        let stop_event = unsafe { CreateEventW(null(), 1, 0, null()) };
        if stop_event.is_null() {
            set_service_status(SERVICE_STOPPED, 0);
            return;
        }
        let _stop_guard = unsafe { OwnedHandle::from_raw_handle(stop_event) };
        let _ = STOP_EVENT_CELL.set(stop_event as isize);
        set_service_status(SERVICE_START_PENDING, 3000);
        set_service_status(SERVICE_RUNNING, 0);
        cleanup_stale_old_binary();
        service_loop(stop_event);
        set_service_status(SERVICE_STOPPED, 0);
    }

    struct RunningSession {
        id: u64,
        cancel_event: isize,
    }

    struct SessionCoordinator {
        next_id: AtomicU64,
        active: Mutex<Option<RunningSession>>,
        cleared: Condvar,
    }

    impl SessionCoordinator {
        fn new() -> Self {
            Self {
                next_id: AtomicU64::new(1),
                active: Mutex::new(None),
                cleared: Condvar::new(),
            }
        }
    }

    static COORDINATOR: OnceLock<SessionCoordinator> = OnceLock::new();

    fn coordinator() -> &'static SessionCoordinator {
        COORDINATOR.get_or_init(SessionCoordinator::new)
    }

    fn preempt_active_session() {
        let coord = coordinator();
        let mut active = coord.active.lock().unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while let Some(session) = active.as_ref() {
            unsafe { SetEvent(session.cancel_event as HANDLE) };
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let (next_guard, result) = coord.cleared.wait_timeout(active, remaining).unwrap();
            active = next_guard;
            if result.timed_out() && active.is_some() {
                break;
            }
        }
    }

    struct CoordinatorSlot(u64);
    impl Drop for CoordinatorSlot {
        fn drop(&mut self) {
            let coord = coordinator();
            let mut active = coord.active.lock().unwrap();
            if active.as_ref().is_some_and(|session| session.id == self.0) {
                *active = None;
                coord.cleared.notify_all();
            }
        }
    }

    fn create_session_pipe(sd: &LocalSd) -> Result<OwnedHandle> {
        let mut sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: 0,
        };
        let pipe_name = wide_null(PIPE_NAME);
        let handle = unsafe {
            CreateNamedPipeW(
                pipe_name.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                16_384,
                MAX_REQUEST_BYTES as u32,
                0,
                &mut sa,
            )
        };
        ensure!(handle != INVALID_HANDLE_VALUE, "CreateNamedPipeW failed");
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    }

    fn service_loop(stop_event: HANDLE) {
        let Ok(sd) = LocalSd::from_sddl(SDDL_PIPE) else {
            return;
        };
        let stop_addr = stop_event as isize;
        while !SERVICE_STOPPING.load(Ordering::Acquire) {
            let Ok(pipe) = create_session_pipe(&sd) else {
                std::thread::sleep(Duration::from_millis(500));
                continue;
            };
            use std::os::windows::io::AsRawHandle;
            let raw_pipe = pipe.as_raw_handle() as HANDLE;
            let connected = unsafe { ConnectNamedPipe(raw_pipe, null_mut()) } != 0
                || std::io::Error::last_os_error().raw_os_error()
                    == Some(windows_sys::Win32::Foundation::ERROR_PIPE_CONNECTED as i32);
            if !connected || SERVICE_STOPPING.load(Ordering::Acquire) {
                unsafe { DisconnectNamedPipe(raw_pipe) };
                continue;
            }
            std::thread::spawn(move || {
                use std::os::windows::io::AsRawHandle;
                let raw = pipe.as_raw_handle() as HANDLE;
                let _ = handle_pipe_client(raw, stop_addr as HANDLE);
                unsafe { DisconnectNamedPipe(raw) };
                drop(pipe);
            });
        }
    }

    fn read_command_line(pipe: HANDLE) -> Result<ServiceCommand> {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let mut read = 0u32;
            let ok = unsafe {
                ReadFile(
                    pipe,
                    chunk.as_mut_ptr(),
                    chunk.len() as u32,
                    &mut read,
                    null_mut(),
                )
            };
            ensure!(ok != 0 && read > 0, "pipe closed before request");
            buf.extend_from_slice(&chunk[..read as usize]);
            ensure!(buf.len() <= MAX_REQUEST_BYTES, "oversized service request");
            if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                let command: ServiceCommand = serde_json::from_slice(&buf[..pos])?;
                match &command {
                    ServiceCommand::Start { request } => request.validate()?,
                    ServiceCommand::Upgrade { request } => request.validate()?,
                    ServiceCommand::Stop => {}
                }
                return Ok(command);
            }
        }
    }

    fn find_console_winlogon_token() -> Result<OwnedHandle> {
        let session_id = unsafe { WTSGetActiveConsoleSessionId() };
        ensure!(session_id != u32::MAX, "no active console session");
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        ensure!(snapshot != INVALID_HANDLE_VALUE, "snapshot failed");
        let _snap_guard = unsafe { OwnedHandle::from_raw_handle(snapshot) };

        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..unsafe { std::mem::zeroed() }
        };
        ensure!(
            unsafe { Process32FirstW(snapshot, &mut entry) } != 0,
            "Process32FirstW failed"
        );
        let mut pid = 0u32;
        loop {
            let mut proc_session = 0u32;
            if unsafe { ProcessIdToSessionId(entry.th32ProcessID, &mut proc_session) } != 0
                && proc_session == session_id
            {
                let end = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let exe = String::from_utf16_lossy(&entry.szExeFile[..end]);
                if exe.eq_ignore_ascii_case("winlogon.exe") {
                    pid = entry.szExeFile[0] as u32;
                    let _ = pid;
                    pid = entry.th32ProcessID;
                    break;
                }
            }
            if unsafe { Process32NextW(snapshot, &mut entry) } == 0 {
                break;
            }
        }
        ensure!(pid != 0, "winlogon.exe not found in console session");
        let proc_handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        ensure!(!proc_handle.is_null(), "OpenProcess winlogon failed");
        let _proc_guard = unsafe { OwnedHandle::from_raw_handle(proc_handle) };

        let mut raw_token: HANDLE = null_mut();
        ensure!(
            unsafe {
                OpenProcessToken(
                    proc_handle,
                    TOKEN_ASSIGN_PRIMARY | TOKEN_DUPLICATE | TOKEN_QUERY,
                    &mut raw_token,
                )
            } != 0,
            "OpenProcessToken failed"
        );
        let _tok_guard = unsafe { OwnedHandle::from_raw_handle(raw_token) };

        let mut dup_token: HANDLE = null_mut();
        ensure!(
            unsafe {
                DuplicateTokenEx(
                    raw_token,
                    TOKEN_ALL_ACCESS,
                    null(),
                    SecurityImpersonation,
                    TokenPrimary,
                    &mut dup_token,
                )
            } != 0,
            "DuplicateTokenEx failed"
        );
        let dup_guard = unsafe { OwnedHandle::from_raw_handle(dup_token) };
        let ui_access: u32 = 1;
        ensure!(
            unsafe {
                SetTokenInformation(
                    dup_token,
                    TokenUIAccess,
                    (&ui_access as *const u32).cast(),
                    std::mem::size_of::<u32>() as u32,
                )
            } != 0,
            "SetTokenInformation TokenUIAccess failed"
        );
        Ok(dup_guard)
    }

    fn write_pipe_line(pipe: HANDLE, line: &[u8]) {
        let mut written = 0u32;
        let _ = unsafe {
            WriteFile(
                pipe,
                line.as_ptr(),
                line.len() as u32,
                &mut written,
                null_mut(),
            )
        };
        unsafe { FlushFileBuffers(pipe) };
    }

    fn handle_pipe_client(pipe: HANDLE, stop_event: HANDLE) -> Result<()> {
        use std::os::windows::process::CommandExt;

        let mut client_pid = 0u32;
        ensure!(
            unsafe { GetNamedPipeClientProcessId(pipe, &mut client_pid) } != 0 && client_pid != 0,
            "GetNamedPipeClientProcessId failed"
        );
        let client_proc = unsafe { OpenProcess(SYNCHRONIZE, 0, client_pid) };
        ensure!(!client_proc.is_null(), "OpenProcess client failed");
        let _client_guard = unsafe { OwnedHandle::from_raw_handle(client_proc) };

        let request = match read_command_line(pipe)? {
            ServiceCommand::Stop => {
                preempt_active_session();
                write_pipe_line(pipe, b"OK\n");
                return Ok(());
            }
            ServiceCommand::Upgrade { request } => {
                perform_self_upgrade(&request)?;
                let current_pid = std::process::id();
                let ack = format!("OK {current_pid}\n");
                write_pipe_line(pipe, ack.as_bytes());
                let _ = std::process::Command::new(protected_service_exe())
                    .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS)
                    .arg("--restart-windows-service")
                    .arg(current_pid.to_string())
                    .spawn();
                return Ok(());
            }
            ServiceCommand::Start { request } => request,
        };
        preempt_active_session();
        let engine_exe = protected_engine_path();
        ensure!(engine_exe.is_file(), "protected deskflow-core.exe missing");

        let session_dir = protected_session_dir();
        let ipc_dir = protected_ipc_dir();
        let tls_dir = session_dir.join("tls");
        fs::create_dir_all(&tls_dir)?;
        fs::create_dir_all(&ipc_dir)?;
        let _ = apply_file_sddl(&session_dir, SDDL_ADMIN_ONLY);
        let _ = apply_file_sddl(&ipc_dir, SDDL_IPC_DIR);

        let cert_path = session_dir.join("certificate.pem");
        let server_path = session_dir.join("server.conf");
        let settings_path = session_dir.join("Deskflow.conf");
        fs::write(&cert_path, &request.certificate_pem)?;
        for name in ["trusted-servers", "trusted-clients"] {
            fs::write(
                tls_dir.join(name),
                format!("v2:sha256:{}\n", request.peer_fingerprint),
            )?;
        }
        if let Some(server_conf) = &request.server_conf {
            fs::write(&server_path, server_conf)?;
        }
        let _ = fs::remove_file(ipc_dir.join("route"));
        let _ = fs::remove_file(ipc_dir.join("route-result"));
        let bound_settings =
            request.bind_protected_paths(&qt_escaped(&cert_path)?, &qt_escaped(&server_path)?);
        fs::write(&settings_path, bound_settings)?;

        let portable = protected_deskflow_dir().join("runtime").join("settings");
        fs::create_dir_all(&portable)?;
        fs::write(portable.join("Deskflow.conf"), "[core]\n")?;

        let token = find_console_winlogon_token()?;
        use std::os::windows::io::AsRawHandle;
        let raw_token = token.as_raw_handle() as HANDLE;

        let mut raw_env: *mut c_void = null_mut();
        ensure!(
            unsafe { CreateEnvironmentBlock(&mut raw_env, raw_token, 0) } != 0,
            "CreateEnvironmentBlock failed"
        );
        let _env_guard = EnvBlock(raw_env);
        let base_env = unsafe {
            let ptr = raw_env.cast::<u16>();
            let mut len = 0usize;
            while len < 65_536 && (*ptr.add(len) != 0 || *ptr.add(len + 1) != 0) {
                len += 1;
            }
            std::slice::from_raw_parts(ptr, len + 2)
        };
        let ipc_str = ipc_dir.to_string_lossy().into_owned();
        let pid_str = client_pid.to_string();
        let mut extra = vec![
            ("SCREENSWITCH_ROUTE_DIR", ipc_str.as_str()),
            ("SCREENSWITCH_PARENT_PID", pid_str.as_str()),
        ];
        if request.backspace_to_delete {
            extra.push(("SCREENSWITCH_BACKSPACE_TO_DELETE", "1"));
        }
        let env_block = extend_env_block(base_env, &extra);

        let mut pipe_sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: null_mut(),
            bInheritHandle: 1,
        };
        let mut out_read: HANDLE = null_mut();
        let mut out_write: HANDLE = null_mut();
        ensure!(
            unsafe { CreatePipe(&mut out_read, &mut out_write, &mut pipe_sa, 0) } != 0,
            "CreatePipe failed"
        );
        let out_read_guard = unsafe { OwnedHandle::from_raw_handle(out_read) };
        let out_write_guard = unsafe { OwnedHandle::from_raw_handle(out_write) };
        // Prevent the client read end from being inherited by deskflow-core.
        unsafe {
            windows_sys::Win32::Foundation::SetHandleInformation(
                out_read,
                windows_sys::Win32::Foundation::HANDLE_FLAG_INHERIT,
                0,
            );
        }

        let mode = if request.host { "server" } else { "client" };
        let cmd = format!(
            "{} {} --settings {} --new-instance",
            quote_arg(&engine_exe.to_string_lossy()),
            mode,
            quote_arg(&settings_path.to_string_lossy())
        );
        let mut cmd_w = wide_null(&cmd);
        let mut desktop_w = wide_null(r"winsta0\Default");
        let si = STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOW>() as u32,
            lpDesktop: desktop_w.as_mut_ptr(),
            dwFlags: STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW,
            wShowWindow: SW_HIDE as u16,
            hStdOutput: out_write,
            hStdError: out_write,
            ..unsafe { std::mem::zeroed() }
        };
        let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
        let created = unsafe {
            CreateProcessAsUserW(
                raw_token,
                null(),
                cmd_w.as_mut_ptr(),
                null(),
                null(),
                1,
                CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
                env_block.as_ptr().cast(),
                null(),
                &si,
                &mut pi,
            )
        };
        drop(out_write_guard);
        ensure!(created != 0, "CreateProcessAsUserW deskflow-core failed");
        let child_proc = unsafe { OwnedHandle::from_raw_handle(pi.hProcess) };
        let _child_thread = unsafe { OwnedHandle::from_raw_handle(pi.hThread) };

        let pipe_addr = pipe as usize;
        let relay = std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            loop {
                let mut read = 0u32;
                let ok = unsafe {
                    ReadFile(
                        out_read_guard.as_raw_handle() as HANDLE,
                        buffer.as_mut_ptr(),
                        buffer.len() as u32,
                        &mut read,
                        null_mut(),
                    )
                };
                if ok == 0 || read == 0 {
                    break;
                }
                let mut written = 0u32;
                let wrote = unsafe {
                    WriteFile(
                        pipe_addr as HANDLE,
                        buffer.as_ptr(),
                        read,
                        &mut written,
                        null_mut(),
                    )
                };
                if wrote == 0 {
                    break;
                }
            }
        });

        let cancel_event = unsafe { CreateEventW(null(), 1, 0, null()) };
        ensure!(!cancel_event.is_null(), "CreateEventW cancel failed");
        let cancel_guard = unsafe { OwnedHandle::from_raw_handle(cancel_event) };
        let session_id = coordinator().next_id.fetch_add(1, Ordering::AcqRel);
        {
            let coord = coordinator();
            let mut active = coord.active.lock().unwrap();
            *active = Some(RunningSession {
                id: session_id,
                cancel_event: cancel_event as isize,
            });
        }
        let _slot_guard = CoordinatorSlot(session_id);

        let wait_handles = [
            child_proc.as_raw_handle() as HANDLE,
            client_proc,
            stop_event,
            cancel_guard.as_raw_handle() as HANDLE,
        ];
        unsafe {
            WaitForMultipleObjects(
                wait_handles.len() as u32,
                wait_handles.as_ptr(),
                0,
                INFINITE,
            )
        };

        unsafe { TerminateProcess(child_proc.as_raw_handle() as HANDLE, 0) };
        unsafe { WaitForSingleObject(child_proc.as_raw_handle() as HANDLE, 2000) };
        let _ = fs::remove_file(&cert_path);
        let _ = relay.join();
        drop(_slot_guard);
        Ok(())
    }

    pub(crate) struct ServiceSession {
        writer: Option<tokio::io::WriteHalf<tokio::net::windows::named_pipe::NamedPipeClient>>,
        exited: Arc<AtomicBool>,
    }

    impl ServiceSession {
        pub(crate) fn exited_flag(&self) -> Arc<AtomicBool> {
            Arc::clone(&self.exited)
        }

        pub(crate) fn has_exited(&self) -> bool {
            self.exited.load(Ordering::Acquire)
        }

        pub(crate) async fn stop(&mut self) {
            use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
            use tokio::net::windows::named_pipe::ClientOptions;

            self.exited.store(true, Ordering::Release);
            drop(self.writer.take());
            let _ = tokio::time::timeout(Duration::from_millis(1500), async {
                let mut client = ClientOptions::new().open(PIPE_NAME)?;
                let mut line = serde_json::to_vec(&ServiceCommand::Stop)?;
                line.push(b'\n');
                client.write_all(&line).await?;
                client.flush().await?;
                let mut ack = String::new();
                let _ = BufReader::new(client).read_line(&mut ack).await?;
                Ok::<(), anyhow::Error>(())
            })
            .await;
        }
    }

    async fn connect_service_pipe() -> Result<tokio::net::windows::named_pipe::NamedPipeClient> {
        use tokio::net::windows::named_pipe::ClientOptions;

        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            match ClientOptions::new().open(PIPE_NAME) {
                Ok(client) => return Ok(client),
                Err(_) if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(60)).await;
                }
                Err(error) => {
                    return Err(error).context("cannot connect to ScreenSwitchInputService")
                }
            }
        }
    }

    async fn try_self_upgrade(
        expected_archive_sha256: &str,
        archive_path: &Path,
        trust_path: &Path,
    ) -> Result<u32> {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let trust: ServiceTrustManifest = serde_json::from_slice(
            &tokio::fs::read(trust_path)
                .await
                .context("missing windows-service-trust.json")?,
        )?;
        ensure!(
            trust.version == 1,
            "unsupported service trust manifest version"
        );
        let current_exe = std::env::current_exe().context("missing current executable")?;
        let current_exe_sha = current_exe_sha256().context("cannot hash current executable")?;
        ensure!(
            trust.service_exe_sha256 == current_exe_sha,
            "service trust manifest does not match current ScreenSwitch.exe"
        );
        ensure!(
            trust.deskflow_archive_sha256 == expected_archive_sha256,
            "service trust manifest does not match bundled Deskflow archive"
        );
        ensure!(archive_path.is_file(), "bundled Deskflow archive missing");
        verify_service_trust_signature(
            UPDATER_MINISIGN_PUBKEY,
            &trust.service_exe_sha256,
            &trust.deskflow_archive_sha256,
            &trust.signature,
        )?;

        let source_exe = current_exe
            .to_str()
            .context("non-Unicode ScreenSwitch.exe path")?
            .to_owned();
        let source_archive = archive_path
            .to_str()
            .context("non-Unicode Deskflow archive path")?
            .to_owned();
        let request = ServiceUpgradeRequest {
            source_exe,
            source_archive,
            service_exe_sha256: trust.service_exe_sha256,
            deskflow_archive_sha256: trust.deskflow_archive_sha256,
            signature: trust.signature,
        };
        request.validate()?;

        let mut client = connect_service_pipe().await?;
        let mut line = serde_json::to_vec(&ServiceCommand::Upgrade { request })?;
        line.push(b'\n');
        client.write_all(&line).await?;
        client.flush().await?;

        let mut ack = String::new();
        let read = tokio::time::timeout(
            Duration::from_secs(15),
            BufReader::new(client).read_line(&mut ack),
        )
        .await
        .context("timed out waiting for service self-upgrade")??;
        ensure!(read > 0, "service closed pipe without accepting upgrade");
        let old_pid: u32 = ack
            .trim()
            .strip_prefix("OK ")
            .and_then(|value| value.parse().ok())
            .context("unexpected service upgrade acknowledgment")?;

        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if let Ok(Some(proc_status)) = service_status() {
                if proc_status.dwCurrentState == SERVICE_RUNNING
                    && proc_status.dwProcessId != 0
                    && proc_status.dwProcessId != old_pid
                    && status(expected_archive_sha256)
                {
                    return Ok(proc_status.dwProcessId);
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        bail!("upgraded ScreenSwitchInputService did not enter running state")
    }

    pub(crate) async fn ensure_ready(
        expected_archive_sha256: &str,
        archive_path: &Path,
        trust_path: &Path,
    ) -> bool {
        if status(expected_archive_sha256) {
            return true;
        }
        if CLIENT_UPGRADE_FAILED.load(Ordering::Acquire) {
            return false;
        }
        if !matches!(service_status(), Ok(Some(_))) {
            return false;
        }
        let _guard = CLIENT_UPGRADE_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        if status(expected_archive_sha256) {
            return true;
        }
        if CLIENT_UPGRADE_FAILED.load(Ordering::Acquire) {
            return false;
        }
        match try_self_upgrade(expected_archive_sha256, archive_path, trust_path).await {
            Ok(new_pid) => {
                tracing::info!(
                    target: "screenswitch",
                    event = "windows_service_self_upgraded",
                    new_pid
                );
                true
            }
            Err(error) => {
                CLIENT_UPGRADE_FAILED.store(true, Ordering::Release);
                tracing::warn!(
                    target: "screenswitch",
                    event = "windows_service_self_upgrade_failed",
                    %error
                );
                false
            }
        }
    }

    pub(crate) async fn spawn_session(
        request: ServiceStartRequest,
    ) -> Result<(ServiceSession, Box<dyn tokio::io::AsyncRead + Unpin + Send>)> {
        use tokio::io::AsyncWriteExt;

        request.validate()?;
        let client = connect_service_pipe().await?;
        let (reader, mut writer) = tokio::io::split(client);
        let mut line = serde_json::to_vec(&ServiceCommand::Start { request })?;
        line.push(b'\n');
        writer.write_all(&line).await?;
        writer.flush().await?;
        Ok((
            ServiceSession {
                writer: Some(writer),
                exited: Arc::new(AtomicBool::new(false)),
            },
            Box::new(reader),
        ))
    }
}

#[cfg(windows)]
pub(crate) use platform::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_and_binds_service_requests_to_protected_paths() {
        let valid = ServiceStartRequest {
            host: true,
            settings_ini: "[security]\ncertificate=\"C:/old/cert.pem\"\n[server]\nexternalConfigFile=\"C:/old/server.conf\"\n".into(),
            server_conf: Some("section: options\nend\n".into()),
            certificate_pem: "-----BEGIN CERTIFICATE-----\nABC\n-----END CERTIFICATE-----\n".into(),
            peer_fingerprint: "a".repeat(64),
            backspace_to_delete: false,
        };
        assert!(valid.validate().is_ok());
        let bound = valid.bind_protected_paths(
            "\"C:/ProgramData/ScreenSwitch/session/certificate.pem\"",
            "\"C:/ProgramData/ScreenSwitch/session/server.conf\"",
        );
        assert!(
            bound.contains("certificate=\"C:/ProgramData/ScreenSwitch/session/certificate.pem\"")
        );
        assert!(bound
            .contains("externalConfigFile=\"C:/ProgramData/ScreenSwitch/session/server.conf\""));
        assert!(!bound.contains("C:/old/"));

        let mut bad_fp = valid.clone();
        bad_fp.peer_fingerprint = "bad".into();
        assert!(bad_fp.validate().is_err());

        let mut missing_server = valid;
        missing_server.server_conf = None;
        assert!(missing_server.validate().is_err());
    }

    #[test]
    fn extends_wide_environment_block_and_overrides_case_insensitively() {
        let mut base = Vec::new();
        for item in ["PATH=C:\\Windows", "screenswitch_route_dir=C:\\stale"] {
            base.extend(item.encode_utf16());
            base.push(0);
        }
        base.push(0);
        let updated = extend_env_block(
            &base,
            &[
                (
                    "SCREENSWITCH_ROUTE_DIR",
                    "C:\\ProgramData\\ScreenSwitch\\session\\ipc",
                ),
                ("SCREENSWITCH_BACKSPACE_TO_DELETE", "1"),
            ],
        );
        let text = String::from_utf16_lossy(&updated);
        assert!(text.contains("PATH=C:\\Windows\0"));
        assert!(!text.contains("C:\\stale"));
        assert!(
            text.contains("SCREENSWITCH_ROUTE_DIR=C:\\ProgramData\\ScreenSwitch\\session\\ipc\0")
        );
        assert!(text.contains("SCREENSWITCH_BACKSPACE_TO_DELETE=1\0"));
        assert!(updated.ends_with(&[0, 0]));
    }

    #[test]
    fn verifies_updater_pubkey_and_service_trust_signature() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let configured_b64 = conf["plugins"]["updater"]["pubkey"].as_str().unwrap();
        let decoded_bytes = tauri_pubkey_bytes(configured_b64);
        let decoded_str = std::str::from_utf8(&decoded_bytes).unwrap();
        let configured_key_line = decoded_str.lines().nth(1).unwrap().trim();
        assert_eq!(configured_key_line, UPDATER_MINISIGN_PUBKEY);
        assert_eq!(
            minisign_verify::PublicKey::from_base64(configured_key_line).unwrap(),
            minisign_verify::PublicKey::from_base64(UPDATER_MINISIGN_PUBKEY).unwrap(),
        );

        let test_pubkey = "RWTEgfanHMHcqxItZ/yqfXNsAMBrt7ajTuT7Rv0NRbirfwdzDjlx6+Vb";
        let exe_sha = format!("{:064x}", 1u8);
        let archive_sha = format!("{:064x}", 2u8);
        let signature = "untrusted comment: signature from tauri secret key\n\
RUTEgfanHMHcq21LV2v8WluQxT3qAo8P6ePFwW+f8eJhn61Lip45W/Ky6WVoaZcfEiz7ROH94a8TOXb62WClVORz25429w9ZgAM=\n\
trusted comment: timestamp:1796559097\tfile:payload.txt\n\
OpuEcQIo5LinV7ZajlMDaPj0OGU2vfqT8SLniDzzVKtE52EMK/0YTpJjL8UGOpszfj439nNtMnAYq4H+0zd+DA==\n";

        assert!(
            verify_service_trust_signature(test_pubkey, &exe_sha, &archive_sha, signature).is_ok()
        );
        let tampered_exe = format!("{:064x}", 3u8);
        assert!(verify_service_trust_signature(
            test_pubkey,
            &tampered_exe,
            &archive_sha,
            signature
        )
        .is_err());
        assert!(
            verify_service_trust_signature(test_pubkey, "short", &archive_sha, signature).is_err()
        );
    }

    fn tauri_pubkey_bytes(encoded: &str) -> Vec<u8> {
        let bytes = encoded.as_bytes();
        let mut out = Vec::new();
        let mut val = 0u32;
        let mut bits = -8i32;
        for &b in bytes {
            let d = match b {
                b'A'..=b'Z' => (b - b'A') as u32,
                b'a'..=b'z' => (b - b'a' + 26) as u32,
                b'0'..=b'9' => (b - b'0' + 52) as u32,
                b'+' => 62,
                b'/' => 63,
                b'=' | b'\r' | b'\n' => continue,
                _ => panic!("invalid base64"),
            };
            val = (val << 6) | d;
            bits += 6;
            if bits >= 0 {
                out.push(((val >> bits) & 0xff) as u8);
                bits -= 8;
            }
        }
        out
    }
}
