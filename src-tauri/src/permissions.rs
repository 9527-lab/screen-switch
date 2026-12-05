//! Permission checks and explicit, local user actions. Checks do not prompt
//! for privileges or change system policy.
use crate::commands::AppState;
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::{State, WebviewWindow};
use tokio::process::Command;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Permission {
    LocalNetwork,
    DeskflowAccessibility,
    ClipboardAccessibility,
    InputMonitoring,
    AppFirewall,
    DeskflowFirewall,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Status {
    Granted,
    Missing,
    Unknown,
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

#[tauri::command]
pub async fn permission_status(
    window: WebviewWindow,
    state: State<'_, AppState>,
    check_network: bool,
) -> Result<Vec<Check>, String> {
    if window.label() != "main" {
        return Err("invalid window".into());
    }
    let sharing = state.store.lock().await.value.sharing;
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
        let (network, deskflow) = tokio::join!(network, deskflow);
        if check_local_network {
            checks.push(check(Permission::LocalNetwork, network));
        }
        if sharing.input {
            checks.push(check(Permission::DeskflowAccessibility, deskflow));
        }
        if sharing.clipboard {
            let (accessibility, monitoring) = mac::clipboard();
            checks.push(check(Permission::ClipboardAccessibility, accessibility));
            checks.push(check(Permission::InputMonitoring, monitoring));
        }
    }
    #[cfg(windows)]
    {
        let _ = check_network;
        let engine = if sharing.input {
            state.sharing.unpack().await.ok()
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
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (sharing, check_network, &mut checks);
    }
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
    open_settings(permission)
        .await
        .map_err(|err| err.to_string())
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
    return mac::guide(window, &state, permission, &locale)
        .await
        .map_err(|err| err.to_string());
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
) -> Result<bool, String> {
    if window.label() != "main" {
        return Err("invalid window".into());
    }
    #[cfg(windows)]
    {
        let engine = match permission {
            Permission::AppFirewall => false,
            Permission::DeskflowFirewall => true,
            _ => return Err("unsupported permission".into()),
        };
        let sharing = state.store.lock().await.value.sharing;
        if engine && !sharing.input {
            return Err("input sharing is disabled".into());
        }
        let path = app_path(&state, engine)
            .await
            .map_err(|err| err.to_string())?;
        return tokio::task::spawn_blocking(move || {
            win::authorize(
                &path,
                engine,
                sharing.input,
                sharing.clipboard || sharing.diagnostics,
            )
            .map_err(|err| {
                tracing::warn!(target: "screenswitch", event = "firewall_authorization_failed", %err);
                "could not add or verify the private firewall rules".into()
            })
        })
        .await
        .map_err(|err| err.to_string())?;
    }
    #[cfg(not(windows))]
    {
        let _ = (state, permission);
        Err("unsupported permission".into())
    }
}

#[tauri::command]
pub async fn reveal_permission_app(
    window: WebviewWindow,
    state: State<'_, AppState>,
    permission: Permission,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("invalid window".into());
    }
    reveal(&state, permission)
        .await
        .map_err(|err| err.to_string())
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
    executable
        .ancestors()
        .find(|path| path.extension().is_some_and(|ext| ext == "app"))
        .map(PathBuf::from)
        .context("app bundle not found")
}

async fn reveal(state: &AppState, permission: Permission) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let bundle = mac_app_bundle(state, permission).await?;
        return launch(Command::new("/usr/bin/open").arg("-R").arg(bundle)).await;
    }
    #[cfg(windows)]
    {
        ensure!(matches!(
            permission,
            Permission::AppFirewall | Permission::DeskflowFirewall
        ));
        let path = app_path(state, matches!(permission, Permission::DeskflowFirewall)).await?;
        let mut select = std::ffi::OsString::from("/select,");
        select.push(path);
        // Explorer can return a nonzero status after handing off to the shell.
        Command::new(win::system_exe("explorer.exe")?)
            .arg(select)
            .spawn()?;
        return Ok(());
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (state, permission);
        anyhow::bail!("unsupported permission")
    }
}

#[cfg(target_os = "macos")]
mod mac;
#[cfg(windows)]
mod win;
