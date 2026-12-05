use super::*;
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{FromRawHandle, OwnedHandle},
    },
    path::Path,
    sync::Mutex,
};
use windows::{
    core::{w, BSTR, HRESULT, PCWSTR},
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND, WAIT_OBJECT_0},
        NetworkManagement::WindowsFirewall::*,
        System::{
            Com::*,
            SystemInformation::GetSystemDirectoryW,
            Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE},
            Variant::{VariantClear, VARIANT, VT_BOOL},
        },
        UI::{Shell::*, WindowsAndMessaging::SW_HIDE},
    },
};

pub(super) fn system_exe(name: &str) -> Result<PathBuf> {
    let root =
        PathBuf::from(std::env::var_os("SystemRoot").context("missing Windows system root")?);
    Ok(if name == "explorer.exe" {
        root.join(name)
    } else {
        root.join("System32").join(name)
    })
}

struct Apartment;
impl Apartment {
    fn init() -> windows::core::Result<Self> {
        Self::init_with(COINIT_MULTITHREADED)
    }

    fn init_with(flags: COINIT) -> windows::core::Result<Self> {
        unsafe {
            CoInitializeEx(None, flags).ok()?;
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

fn allowed(mgr: &INetFwMgr, path: &Path, port: u16, protocol: NET_FW_IP_PROTOCOL) -> Option<bool> {
    let path = BSTR::from_wide(&path.as_os_str().encode_wide().collect::<Vec<_>>());
    let (mut allowed, mut restricted) = (VARIANT::default(), VARIANT::default());
    unsafe {
        // Query Windows Firewall for this image/port across local interfaces.
        // "Restricted" also covers valid local-subnet rules, so it isn't denial.
        let result = mgr
            .IsPortAllowed(
                &path,
                NET_FW_IP_VERSION_V4,
                port.into(),
                &BSTR::default(),
                protocol,
                &mut allowed,
                &mut restricted,
            )
            .ok()
            .and_then(|()| {
                let value = &*allowed.Anonymous.Anonymous;
                (value.vt == VT_BOOL).then(|| value.Anonymous.boolVal.as_bool())
            });
        let _ = VariantClear(&mut allowed);
        let _ = VariantClear(&mut restricted);
        result
    }
}

fn combine(results: impl IntoIterator<Item = Option<bool>>) -> Status {
    let mut unknown = false;
    for result in results {
        match result {
            Some(false) => return Status::Missing,
            None => unknown = true,
            Some(true) => {}
        }
    }
    if unknown {
        Status::Unknown
    } else {
        Status::Granted
    }
}

#[derive(Debug, PartialEq, Eq)]
struct FirewallRule {
    protocol: NET_FW_IP_PROTOCOL,
    ports: Vec<u16>,
}

const LAN_PROFILES: i32 = NET_FW_PROFILE2_PRIVATE.0 | NET_FW_PROFILE2_PUBLIC.0;

fn firewall_image(path: &Path) -> Vec<u16> {
    // Use one native spelling for netsh, rule identity and readback. Do not
    // canonicalize: preflight runs before extraction, and the firewall needs a
    // DOS path, not the verbatim path returned by Windows canonicalize().
    path.as_os_str()
        .encode_wide()
        .map(|ch| {
            if ch == u16::from(b'/') {
                u16::from(b'\\')
            } else {
                ch
            }
        })
        .collect()
}

fn rules_for(engine: bool, input: bool, services: bool) -> Vec<FirewallRule> {
    let tcp = |ports| FirewallRule {
        protocol: NET_FW_IP_PROTOCOL_TCP,
        ports,
    };
    if engine {
        return vec![tcp(vec![crate::sharing::PORT])];
    }
    let mut rules = vec![FirewallRule {
        protocol: NET_FW_IP_PROTOCOL_UDP,
        ports: vec![crate::lan::PORT],
    }];
    let mut ports = Vec::new();
    if input {
        ports.push(crate::input_control::CONTROL_PORT);
    }
    if services {
        ports.push(crate::peer_services::PORT);
    }
    if !ports.is_empty() {
        rules.push(tcp(ports));
    }
    rules
}

impl FirewallRule {
    fn protocol_name(&self) -> &'static str {
        if self.protocol == NET_FW_IP_PROTOCOL_UDP {
            "UDP"
        } else {
            "TCP"
        }
    }

    fn port_list(&self) -> String {
        self.ports
            .iter()
            .map(u16::to_string)
            .collect::<Vec<_>>()
            .join(",")
    }

    fn name(&self, image: &[u16], engine: bool) -> String {
        let mut hash = Sha256::new();
        for unit in image {
            hash.update(unit.to_le_bytes());
        }
        let id = hex::encode(&hash.finalize()[..8]);
        let app = if engine {
            "ScreenSwitch Deskflow"
        } else {
            "ScreenSwitch"
        };
        format!(
            "{app} Local Subnet {} {} ({id})",
            self.protocol_name(),
            self.port_list()
        )
    }

    fn args(&self, image: &[u16], name: &str) -> Result<Vec<u16>> {
        // ShellExecute passes this directly to netsh.exe, not a shell. Keep the
        // application a single quoted argument, even for non-ASCII paths. Do
        // not accept embedded quotes or paths that netsh might expand.
        ensure!(image.iter().all(|&ch| !matches!(ch, 0..=31 | 34 | 37 | 47)));
        ensure!(image.last() != Some(&(b'\\' as u16)));
        let mut args: Vec<u16> = format!(
            "advfirewall firewall add rule name=\"{name}\" dir=in action=allow enable=yes profile=private,public remoteip=localsubnet protocol={} localport={} program=\"",
            self.protocol_name(), self.port_list(),
        ).encode_utf16().collect();
        args.extend_from_slice(image);
        args.extend([b'"' as u16, 0]);
        Ok(args)
    }

    fn installed(&self, rules: &INetFwRules, image: &[u16], name: &str) -> Result<bool> {
        unsafe {
            let rule = match rules.Item(&BSTR::from(name)) {
                Ok(rule) => rule,
                Err(err) if err.code() == HRESULT::from_win32(2) => return Ok(false),
                Err(err) => return Err(err.into()),
            };
            ensure!(
                rule.Enabled()?.as_bool()
                    && rule.Profiles()? == LAN_PROFILES
                    && rule.Direction()? == NET_FW_RULE_DIR_IN
                    && rule.Action()? == NET_FW_ACTION_ALLOW
                    && rule.Protocol()? == self.protocol.0
                    && rule.LocalPorts()?.to_string() == self.port_list()
                    && rule
                        .RemoteAddresses()?
                        .to_string()
                        .eq_ignore_ascii_case("LocalSubnet")
                    && String::from_utf16_lossy(&firewall_image(Path::new(&OsString::from_wide(
                        &rule.ApplicationName()?
                    ),)))
                    .eq_ignore_ascii_case(&String::from_utf16_lossy(image)),
                "existing firewall rule differs from the requested rule: {name}"
            );
            Ok(true)
        }
    }
}

// Only elevate the OS's netsh, never ScreenSwitch, Deskflow or a generated
// script. One UAC confirmation per missing protocol rule may be necessary.
fn elevated_netsh(parameters: &[u16], owner: isize) -> Result<bool> {
    let mut system = vec![0u16; 32_768];
    let length = unsafe { GetSystemDirectoryW(Some(&mut system)) } as usize;
    ensure!(
        length > 0 && length < system.len(),
        "Windows system directory not found"
    );
    system.truncate(length + 1);
    let exe = PathBuf::from(OsString::from_wide(&system[..length])).join("netsh.exe");
    let program: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
    let mut request = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        hwnd: HWND(owner as *mut _),
        lpVerb: w!("runas"),
        lpFile: PCWSTR(program.as_ptr()),
        lpDirectory: PCWSTR(system.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        if let Err(err) = ShellExecuteExW(&mut request) {
            if err.code() == HRESULT::from_win32(ERROR_CANCELLED.0) {
                return Ok(false);
            }
            return Err(err.into());
        }
        ensure!(
            !request.hProcess.is_invalid(),
            "no firewall process returned"
        );
        let _handle = OwnedHandle::from_raw_handle(request.hProcess.0);
        ensure!(WaitForSingleObject(request.hProcess, INFINITE) == WAIT_OBJECT_0);
        let mut code = 0;
        GetExitCodeProcess(request.hProcess, &mut code)?;
        ensure!(code == 0, "netsh returned exit code {code}");
    }
    Ok(true)
}

pub(super) fn authorize(
    path: &Path,
    engine: bool,
    input: bool,
    services: bool,
    owner: isize,
) -> Result<FirewallAuthorization> {
    static REQUEST: Mutex<()> = Mutex::new(());
    let _request = REQUEST
        .try_lock()
        .ok()
        .context("another firewall request is in progress")?;
    ensure!(
        path.is_absolute()
            && path.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    );
    let image = firewall_image(path);
    // ShellExecuteEx may delegate to COM shell extensions; initialize this
    // worker's apartment before using the shell and the firewall automation API.
    let _apartment = Apartment::init_with(COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)?;
    let policy: INetFwPolicy2 =
        unsafe { CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER)? };
    for rule in rules_for(engine, input, services) {
        let name = rule.name(&image, engine);
        let read_rule = || rule.installed(&unsafe { policy.Rules()? }, &image, &name);
        match read_rule() {
            Ok(true) => continue,
            Ok(false) => {}
            Err(err) => {
                tracing::warn!(target: "screenswitch", event = "firewall_rule_precheck_failed", rule = %name, error = %format_args!("{err:#}"));
                return Ok(FirewallAuthorization::VerificationFailed);
            }
        }
        match rule
            .args(&image, &name)
            .and_then(|args| elevated_netsh(&args, owner))
        {
            Ok(true) => {}
            Ok(false) => return Ok(FirewallAuthorization::Cancelled),
            Err(err) => {
                tracing::warn!(target: "screenswitch", event = "firewall_rule_add_failed", rule = %name, error = %format_args!("{err:#}"));
                return Ok(FirewallAuthorization::AddFailed);
            }
        }
        match read_rule() {
            Ok(true) => {
                tracing::info!(target: "screenswitch", event = "firewall_rule_added", rule = %name)
            }
            result => {
                let err = result
                    .err()
                    .unwrap_or_else(|| anyhow::anyhow!("rule not found after netsh succeeded"));
                tracing::warn!(target: "screenswitch", event = "firewall_rule_readback_failed", rule = %name, error = %format_args!("{err:#}"));
                return Ok(FirewallAuthorization::VerificationFailed);
            }
        }
    }
    let mgr: INetFwMgr = unsafe { CoCreateInstance(&NetFwMgr, None, CLSCTX_INPROC_SERVER)? };
    let path = OsString::from_wide(&image);
    Ok(
        match firewall_status(&mgr, Path::new(&path), engine, input, services) {
            Status::Granted => FirewallAuthorization::Ready,
            _ => FirewallAuthorization::NotEffective,
        },
    )
}

// Called by the authorization page and before Windows may host Deskflow.
pub(super) fn engine_firewall(path: &Path) -> Status {
    fn check(path: &Path) -> Result<Status> {
        let _apartment = Apartment::init_with(COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)?;
        let policy: INetFwPolicy2 =
            unsafe { CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER)? };
        let rule = &rules_for(true, false, false)[0];
        let image = firewall_image(path);
        let installed = rule.installed(
            &unsafe { policy.Rules()? },
            &image,
            &rule.name(&image, true),
        )?;
        let mgr: INetFwMgr = unsafe { CoCreateInstance(&NetFwMgr, None, CLSCTX_INPROC_SERVER)? };
        let path = OsString::from_wide(&image);
        Ok(
            match allowed(
                &mgr,
                Path::new(&path),
                crate::sharing::PORT,
                NET_FW_IP_PROTOCOL_TCP,
            ) {
                Some(true) => Status::Granted,
                Some(false) if installed => Status::Ineffective,
                Some(false) => Status::Missing,
                None => Status::Unknown,
            },
        )
    }
    check(path).unwrap_or_else(|err| {
        tracing::warn!(target: "screenswitch", event = "deskflow_firewall_check_failed", error = %format_args!("{err:#}"));
        Status::Unknown
    })
}

fn firewall_status(
    mgr: &INetFwMgr,
    path: &Path,
    engine: bool,
    input: bool,
    services: bool,
) -> Status {
    combine(
        rules_for(engine, input, services)
            .iter()
            .flat_map(|rule| rule.ports.iter().map(move |&port| (port, rule.protocol)))
            .map(|(port, protocol)| allowed(mgr, path, port, protocol)),
    )
}

pub(super) fn firewall(
    engine: Option<PathBuf>,
    input: bool,
    clipboard: bool,
    diagnostics: bool,
) -> (Status, Status) {
    let engine = engine.as_deref().map_or(Status::Unknown, engine_firewall);
    let Ok(_apartment) = Apartment::init() else {
        return (Status::Unknown, engine);
    };
    let Ok(mgr): windows::core::Result<INetFwMgr> =
        (unsafe { CoCreateInstance(&NetFwMgr, None, CLSCTX_INPROC_SERVER) })
    else {
        return (Status::Unknown, engine);
    };
    let app = std::env::current_exe()
        .ok()
        .map_or(Status::Unknown, |path| {
            firewall_status(&mgr, &path, false, input, clipboard || diagnostics)
        });
    (app, engine)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scopes_rules_by_executable_and_enabled_service() {
        let describe = |rules: Vec<FirewallRule>| {
            rules
                .into_iter()
                .map(|rule| (rule.protocol_name(), rule.port_list()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            describe(rules_for(true, true, true)),
            [("TCP", "48220".into())]
        );
        assert_eq!(
            describe(rules_for(false, false, false)),
            [("UDP", "48219".into())]
        );
        assert_eq!(
            describe(rules_for(false, false, true)),
            [("UDP", "48219".into()), ("TCP", "48221".into())]
        );
        assert_eq!(
            describe(rules_for(false, true, true)),
            [("UDP", "48219".into()), ("TCP", "48219,48221".into())]
        );
    }

    #[test]
    fn netsh_request_covers_both_network_profiles_but_only_the_local_subnet() {
        let rule = &rules_for(true, true, true)[0];
        let path = |s: &str| s.encode_utf16().collect::<Vec<_>>();
        let image = firewall_image(Path::new(r"C:\Users\我的电脑\App Data/deskflow-core.exe"));
        assert_eq!(
            image,
            firewall_image(Path::new(r"C:\Users\我的电脑\App Data\deskflow-core.exe"))
        );
        let name = rule.name(&image, true);
        let args = rule.args(&image, &name).unwrap();
        assert_eq!(args.last(), Some(&0));
        assert_eq!(
            String::from_utf16(&args[..args.len() - 1]).unwrap(),
            format!(
                r#"advfirewall firewall add rule name="{name}" dir=in action=allow enable=yes profile=private,public remoteip=localsubnet protocol=TCP localport=48220 program="C:\Users\我的电脑\App Data\deskflow-core.exe""#
            ),
        );
        assert!(rule.args(&path(r#"C:\app.exe" other=arg"#), &name).is_err());
        assert!(rule.args(&path(r"%LOCALAPPDATA%\app.exe"), &name).is_err());
    }

    #[test]
    fn reports_confirmed_blocks_and_preserves_unknown_results() {
        assert_eq!(combine([Some(true), Some(true)]), Status::Granted);
        assert_eq!(combine([Some(true), None]), Status::Unknown);
        assert_eq!(combine([None, Some(false)]), Status::Missing);
    }
}
