use super::*;
use std::{os::windows::ffi::OsStrExt, path::Path};
use windows::{
    core::BSTR,
    Win32::{
        NetworkManagement::WindowsFirewall::*,
        System::{
            Com::*,
            Variant::{VariantClear, VARIANT, VT_BOOL},
        },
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
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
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

pub(super) fn firewall(
    engine: Option<PathBuf>,
    input: bool,
    clipboard: bool,
    diagnostics: bool,
) -> (Status, Status) {
    let Ok(_apartment) = Apartment::init() else {
        return (Status::Unknown, Status::Unknown);
    };
    let Ok(mgr): windows::core::Result<INetFwMgr> =
        (unsafe { CoCreateInstance(&NetFwMgr, None, CLSCTX_INPROC_SERVER) })
    else {
        return (Status::Unknown, Status::Unknown);
    };
    let app = std::env::current_exe()
        .ok()
        .map_or(Status::Unknown, |path| {
            let mut ports = vec![(crate::lan::PORT, NET_FW_IP_PROTOCOL_UDP)];
            if input {
                ports.push((crate::input_control::CONTROL_PORT, NET_FW_IP_PROTOCOL_TCP));
            }
            if clipboard || diagnostics {
                ports.push((crate::peer_services::PORT, NET_FW_IP_PROTOCOL_TCP));
            }
            combine(
                ports
                    .into_iter()
                    .map(|(port, protocol)| allowed(&mgr, &path, port, protocol)),
            )
        });
    let engine = engine.map_or(Status::Unknown, |path| {
        combine([allowed(
            &mgr,
            &path,
            crate::sharing::PORT,
            NET_FW_IP_PROTOCOL_TCP,
        )])
    });
    (app, engine)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reports_confirmed_blocks_and_preserves_unknown_results() {
        assert_eq!(combine([Some(true), Some(true)]), Status::Granted);
        assert_eq!(combine([Some(true), None]), Status::Unknown);
        assert_eq!(combine([None, Some(false)]), Status::Missing);
    }
}
