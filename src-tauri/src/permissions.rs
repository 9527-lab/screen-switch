//! Permission checks and explicit, local user actions. Checks do not prompt
//! for privileges or change system policy.
use crate::commands::AppState;
#[cfg(any(windows, target_os = "macos"))]
use anyhow::Context;
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
#[cfg(any(windows, target_os = "macos"))]
use std::path::PathBuf;
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};
use tauri::{Manager, State, WebviewWindow};
use tokio::process::Command;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Permission {
    LocalNetwork,
    DeskflowAccessibility,
    ClipboardAccessibility,
    InputMonitoring,
    WakeForNetworkAccess,
    AppFirewall,
    DeskflowFirewall,
    WindowsElevatedInput,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Status {
    Granted,
    Missing,
    #[cfg(target_os = "macos")]
    Ineffective,
    #[cfg(target_os = "macos")]
    Restricted,
    Unknown,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum FirewallAuthorization {
    Cancelled,
    Ready,
    PromptNotConfirmed,
    NotEffective,
    AddFailed,
    VerificationFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum DeskflowFirewallIssue {
    AuthorizationRequired,
    NotEffective,
    Unverified,
}

#[cfg(windows)]
pub(crate) async fn windows_deskflow_firewall_granted(path: &std::path::Path) -> bool {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || win::engine_firewall(&path) == Status::Granted)
        .await
        .unwrap_or(false)
}

#[cfg(windows)]
pub(crate) async fn deskflow_firewall_issue(state: &AppState) -> Option<DeskflowFirewallIssue> {
    // Check policy on the fixed path, without extracting, starting, or
    // touching the runtime during a latency-sensitive signed LAN probe.
    let path = if state
        .sharing
        .runtime_archive_sha256()
        .is_ok_and(|sha| crate::windows_service::status(&sha))
    {
        crate::windows_service::protected_engine_path()
    } else {
        state.sharing.windows_image_path()
    };
    let status = tokio::time::timeout(
        std::time::Duration::from_millis(500),
        tokio::task::spawn_blocking(move || win::engine_firewall(&path)),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or(Status::Unknown);
    Some(match status {
        Status::Granted => return None,
        Status::Missing => DeskflowFirewallIssue::AuthorizationRequired,
        Status::Unknown => DeskflowFirewallIssue::Unverified,
    })
}

impl From<bool> for Status {
    fn from(allowed: bool) -> Self {
        if allowed {
            Self::Granted
        } else {
            Self::Missing
        }
    }
}

#[derive(Serialize)]
pub struct Check {
    id: Permission,
    status: Status,
}
fn check(id: Permission, status: impl Into<Status>) -> Check {
    Check {
        id,
        status: status.into(),
    }
}

#[derive(Default)]
struct ObservedChecks {
    session: u64,
    statuses: HashMap<Permission, Status>,
}

fn record_checks(checks: &[Check], check_network: bool) {
    static OBSERVED: LazyLock<Mutex<ObservedChecks>> = LazyLock::new(Default::default);
    let Some(session) = crate::diagnostics::session() else {
        return;
    };
    let mut observed = OBSERVED.lock().unwrap();
    if observed.session != session {
        observed.statuses.clear();
        observed.session = session;
    }
    for Check { id, status } in checks {
        // The cheap poll doesn't actually check the macOS network permission.
        if *id == Permission::LocalNetwork && !check_network {
            continue;
        }
        if observed.statuses.insert(*id, *status) != Some(*status) {
            tracing::info!(target: "screenswitch", event = "permission_status", permission = ?id, ?status);
        }
    }
}

#[tauri::command]
pub async fn permission_status(
    window: WebviewWindow,
    state: State<'_, AppState>,
    check_network: bool,
) -> Result<Vec<Check>, String> {
    if window.label() != "main" {
        return Err("invalid window".into());
    }
    let (sharing, wol_enabled) = {
        let store = state.store.lock().await;
        (store.value.sharing, store.value.wol_enabled)
    };
    let mut checks = Vec::new();
    #[cfg(target_os = "macos")]
    {
        // The app already requests Local Network during discovery. The extra
        // Bonjour probe, which can show Apple's prompt, is explicitly opted in.
        let check_local_network = mac::has_local_network_setting();
        let network = async {
            if check_local_network && check_network {
                mac::local_network().await
            } else {
                Status::Unknown
            }
        };
        let deskflow = async {
            if sharing.input {
                mac::deskflow(&state).await
            } else {
                Status::Unknown
            }
        };
        let wake_access = async {
            if wol_enabled {
                mac::wake_for_network_access().await
            } else {
                Status::Unknown
            }
        };
        let firewall = mac_firewall::checks(&state, sharing.input);
        let (network, deskflow, wake_access, firewall) =
            tokio::join!(network, deskflow, wake_access, firewall);
        checks.extend(firewall);
        if check_local_network {
            checks.push(check(Permission::LocalNetwork, network));
        }
        let (accessibility, monitoring) = mac::clipboard();
        if sharing.clipboard {
            checks.push(check(Permission::ClipboardAccessibility, accessibility));
        }
        if sharing.input {
            checks.push(check(Permission::DeskflowAccessibility, deskflow));
        }
        checks.push(check(Permission::InputMonitoring, monitoring));
        if wol_enabled {
            checks.push(check(Permission::WakeForNetworkAccess, wake_access));
        }
    }
    #[cfg(windows)]
    {
        let _ = (check_network, wol_enabled);
        let service_active = if sharing.input {
            state.sharing.ensure_windows_service_ready().await
        } else {
            state
                .sharing
                .runtime_archive_sha256()
                .ok()
                .as_deref()
                .is_some_and(crate::windows_service::status)
        };
        let engine = if sharing.input {
            if service_active {
                Some(crate::windows_service::protected_engine_path())
            } else {
                state.sharing.unpack().await.ok()
            }
        } else {
            None
        };
        let (app, deskflow) = tokio::task::spawn_blocking(move || {
            win::firewall(
                engine,
                sharing.input,
                sharing.clipboard,
                sharing.diagnostics,
            )
        })
        .await
        .unwrap_or((Status::Unknown, Status::Unknown));
        checks.push(check(Permission::AppFirewall, app));
        if sharing.input {
            checks.push(check(Permission::DeskflowFirewall, deskflow));
            checks.push(check(Permission::WindowsElevatedInput, service_active));
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (sharing, wol_enabled, check_network, &mut checks);
    }
    record_checks(&checks, check_network);
    Ok(checks)
}

#[tauri::command]
pub async fn open_permission_settings(
    window: WebviewWindow,
    permission: Permission,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("invalid window".into());
    }
    #[cfg(target_os = "macos")]
    mac::remember_reopen(&window, permission);
    tracing::info!(target: "screenswitch", event = "permission_settings_requested", ?permission);
    let result = open_settings(permission).await;
    tracing::info!(target: "screenswitch", event = "permission_settings_result", ?permission, ok = result.is_ok());
    result.map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn guide_mac_permission(
    window: WebviewWindow,
    state: State<'_, AppState>,
    permission: Permission,
    locale: String,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("invalid window".into());
    }
    #[cfg(target_os = "macos")]
    {
        tracing::info!(target: "screenswitch", event = "permission_guide_requested", ?permission);
        let result = if matches!(
            permission,
            Permission::AppFirewall | Permission::DeskflowFirewall
        ) {
            mac_firewall::guide(&state, permission, &locale).await
        } else {
            mac::guide(window, &state, permission, &locale).await
        };
        tracing::info!(target: "screenswitch", event = "permission_guide_result", ?permission, ok = result.is_ok());
        return result.map_err(|err| err.to_string());
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (state, permission, locale);
        Err("unsupported permission".into())
    }
}

#[tauri::command]
pub async fn authorize_windows_firewall(
    window: WebviewWindow,
    state: State<'_, AppState>,
    permission: Permission,
) -> Result<FirewallAuthorization, String> {
    if window.label() != "main" {
        return Err("invalid window".into());
    }
    #[cfg(windows)]
    {
        let sharing = state.store.lock().await.value.sharing;
        if permission == Permission::WindowsElevatedInput {
            if !sharing.input {
                return Err("input sharing is disabled".into());
            }
            if state.sharing.ensure_windows_service_ready().await {
                return Ok(FirewallAuthorization::Ready);
            }
            tracing::info!(target: "screenswitch", event = "windows_service_authorization_requested");
            let engine_exe = state.sharing.unpack().await.map_err(|_| {
                tracing::warn!(target: "screenswitch", event = "firewall_runtime_unavailable", ?permission);
                "permissionFirewallRuntimeUnavailable".to_string()
            })?;
            let source_dir = engine_exe
                .parent()
                .and_then(|parent| parent.parent())
                .ok_or_else(|| "permissionFirewallRuntimeUnavailable".to_string())?
                .to_path_buf();
            let archive_sha = state
                .sharing
                .runtime_archive_sha256()
                .map_err(|_| "permissionFirewallRuntimeUnavailable".to_string())?;
            let owner = window.hwnd().map_err(|err| err.to_string())?.0 as isize;
            let outcome = tokio::task::spawn_blocking(move || {
                match crate::windows_service::authorize(&source_dir, &archive_sha, owner) {
                    Ok(true) => Ok(FirewallAuthorization::Ready),
                    Ok(false) => Ok(FirewallAuthorization::Cancelled),
                    Err(_) => {
                        tracing::warn!(target: "screenswitch", event = "windows_service_authorization_failed");
                        Err("permissionServiceError".to_owned())
                    }
                }
            })
            .await
            .map_err(|err| err.to_string())??;
            tracing::info!(target: "screenswitch", event = "windows_service_authorization_result", ?outcome);
            return Ok(outcome);
        }
        let engine = match permission {
            Permission::AppFirewall => false,
            Permission::DeskflowFirewall => true,
            _ => return Err("unsupported permission".into()),
        };
        if engine && !sharing.input {
            return Err("input sharing is disabled".into());
        }
        tracing::info!(target: "screenswitch", event = "firewall_authorization_requested", ?permission);
        if engine
            && state
                .sharing
                .runtime_archive_sha256()
                .is_ok_and(|sha| crate::windows_service::status(&sha))
        {
            let outcome = match state
                .sharing
                .probe_windows_firewall(&crate::windows_service::protected_engine_path())
                .await
            {
                Ok(true) => FirewallAuthorization::Ready,
                _ => FirewallAuthorization::PromptNotConfirmed,
            };
            tracing::info!(target: "screenswitch", event = "firewall_authorization_result", ?permission, ?outcome);
            return Ok(outcome);
        }
        let path = app_path(&state, engine)
            .await
            .map_err(|_| {
                tracing::warn!(target: "screenswitch", event = "firewall_runtime_unavailable", ?permission);
                "permissionFirewallRuntimeUnavailable".to_string()
            })?;
        if engine {
            let outcome = match state.sharing.probe_windows_firewall(&path).await {
                Ok(true) => FirewallAuthorization::Ready,
                Ok(false) => FirewallAuthorization::PromptNotConfirmed,
                Err(_) => {
                    tracing::warn!(target: "screenswitch", event = "firewall_probe_failed", ?permission);
                    FirewallAuthorization::PromptNotConfirmed
                }
            };
            tracing::info!(target: "screenswitch", event = "firewall_authorization_result", ?permission, ?outcome);
            return Ok(outcome);
        }
        let owner = window.hwnd().map_err(|err| err.to_string())?.0 as isize;
        let outcome = tokio::task::spawn_blocking(move || {
            win::authorize_app_firewall(
                &path,
                sharing.input,
                sharing.clipboard || sharing.diagnostics,
                owner,
            )
            .map_err(|_| {
                tracing::warn!(target: "screenswitch", event = "firewall_authorization_failed", ?permission);
                "permissionFirewallError".to_owned()
            })
        })
        .await
        .map_err(|err| err.to_string())??;
        tracing::info!(target: "screenswitch", event = "firewall_authorization_result", ?permission, ?outcome);
        return Ok(outcome);
    }
    #[cfg(not(windows))]
    {
        let _ = (state, permission);
        Err("unsupported permission".into())
    }
}

// Only set at startup, never while a permissions guide is being used.
pub(crate) struct PermissionResume(pub Permission);

#[tauri::command]
pub fn permission_resume(window: WebviewWindow) -> Result<Option<Permission>, String> {
    if window.label() != "main" {
        return Err("invalid window".into());
    }
    Ok(window
        .try_state::<PermissionResume>()
        .map(|resume| resume.0))
}

async fn launch(command: &mut Command) -> Result<()> {
    ensure!(
        command.status().await?.success(),
        "system settings could not be opened"
    );
    Ok(())
}

async fn open_settings(permission: Permission) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        if matches!(
            permission,
            Permission::AppFirewall | Permission::DeskflowFirewall
        ) {
            return launch(
                Command::new("/usr/bin/open")
                    .arg("x-apple.systempreferences:com.apple.Network-Settings.extension?Firewall"),
            )
            .await;
        }
        if permission == Permission::WakeForNetworkAccess {
            if launch(
                Command::new("/usr/bin/open")
                    .arg("x-apple.systempreferences:com.apple.Battery-Settings.extension?options"),
            )
            .await
            .is_ok()
            {
                return Ok(());
            }
            return launch(
                Command::new("/usr/bin/open")
                    .arg("x-apple.systempreferences:com.apple.Battery-Settings.extension"),
            )
            .await;
        }
        let pane = match permission {
            Permission::LocalNetwork => "Privacy_LocalNetwork",
            Permission::DeskflowAccessibility | Permission::ClipboardAccessibility => {
                "Privacy_Accessibility"
            }
            Permission::InputMonitoring => "Privacy_ListenEvent",
            _ => anyhow::bail!("unsupported permission"),
        };
        return launch(Command::new("/usr/bin/open").arg(format!(
            "x-apple.systempreferences:com.apple.preference.security?{pane}"
        )))
        .await;
    }
    #[cfg(windows)]
    {
        ensure!(matches!(
            permission,
            Permission::AppFirewall | Permission::DeskflowFirewall
        ));
        return launch(Command::new(win::system_exe("control.exe")?).args([
            "/name",
            "Microsoft.WindowsFirewall",
            "/page",
            "pageConfigureApps",
        ]))
        .await;
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = permission;
        anyhow::bail!("unsupported permission")
    }
}

#[cfg(any(windows, target_os = "macos"))]
async fn app_path(state: &AppState, engine: bool) -> Result<PathBuf> {
    if engine {
        state.sharing.unpack().await
    } else {
        Ok(std::env::current_exe()?)
    }
}

#[cfg(target_os = "macos")]
async fn mac_app_bundle(state: &AppState, permission: Permission) -> Result<PathBuf> {
    let engine = match permission {
        Permission::DeskflowAccessibility => true,
        Permission::ClipboardAccessibility | Permission::InputMonitoring => false,
        _ => anyhow::bail!("unsupported permission"),
    };
    let executable = app_path(state, engine).await?;
    bundle_for_executable(&executable)
}

#[cfg(target_os = "macos")]
fn bundle_for_executable(executable: &std::path::Path) -> Result<PathBuf> {
    executable
        .ancestors()
        .find(|path| path.extension().is_some_and(|ext| ext == "app"))
        .map(PathBuf::from)
        .context("app bundle not found")
}

#[cfg(target_os = "macos")]
pub(crate) use mac::{clipboard_ready, take_permission_resume};
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
mod mac_firewall;
#[cfg(windows)]
mod win;
