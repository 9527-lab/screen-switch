//! Read the macOS Application Firewall as the current user. Only an explicit
//! user action can add/allow one of the two app identities, with macOS consent.
use super::{bundle_for_executable, check, open_settings, AppState, Check, Permission, Status};
use anyhow::{anyhow, ensure, Context, Result};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;

const FIREWALL: &str = "/usr/libexec/ApplicationFirewall/socketfilterfw";

#[derive(Debug)]
enum Policy {
    Disabled,
    BlockAll,
    Rules(Vec<(PathBuf, bool)>),
    Unknown,
}

impl Policy {
    fn status(&self, exe: Option<&Path>) -> Status {
        match self {
            Self::Disabled => Status::Granted,
            Self::BlockAll => Status::Restricted,
            Self::Rules(rules) => {
                let Some(exe) = exe else {
                    return Status::Unknown;
                };
                let matches = rules.iter().filter(|(path, _)| matches_identity(path, exe));
                let mut listed = false;
                for (_, allowed) in matches {
                    if !allowed {
                        return Status::Missing;
                    }
                    listed = true;
                }
                // Unlisted apps may be automatically allowed depending on the
                // signature policy; don't mistake that for a verified rule.
                if listed {
                    Status::Granted
                } else {
                    Status::Unknown
                }
            }
            Self::Unknown => Status::Unknown,
        }
    }
}

fn matches_identity(path: &Path, executable: &Path) -> bool {
    path == executable || bundle_for_executable(executable).is_ok_and(|bundle| path == bundle)
}

async fn firewall_output(arg: &str) -> Option<String> {
    let mut command = Command::new(FIREWALL);
    command.arg(arg).env("LC_ALL", "C").kill_on_drop(true);
    let result = tokio::time::timeout(Duration::from_secs(2), command.output())
        .await
        .ok()?
        .ok()?;
    result
        .status
        .success()
        .then(|| String::from_utf8(result.stdout).ok())
        .flatten()
}

fn global_enabled(output: &str) -> Option<bool> {
    let state = output
        .trim()
        .rsplit_once("(State = ")?
        .1
        .strip_suffix(')')?;
    match state.parse::<u32>().ok()? {
        0 => Some(false),
        _ => Some(true),
    }
}

fn block_all(output: &str) -> Option<bool> {
    match output.trim() {
        "Firewall has block all state set to enabled." => Some(true),
        "Firewall has block all state set to disabled." => Some(false),
        _ => None,
    }
}

fn parse_rules(output: &str) -> Option<Vec<(PathBuf, bool)>> {
    let mut lines = output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let count: usize = lines
        .next()?
        .strip_prefix("Total number of apps = ")?
        .parse()
        .ok()?;
    let mut rules = Vec::new();
    while let Some(line) = lines.next() {
        let (index, path) = line.split_once(" : ")?;
        if index.parse::<usize>().ok()? != rules.len() + 1 || !path.starts_with('/') {
            return None;
        }
        let allowed = match lines.next()? {
            "(Allow incoming connections)" => true,
            "(Block incoming connections)" => false,
            _ => return None,
        };
        rules.push((PathBuf::from(path), allowed));
    }
    (count == rules.len()).then_some(rules)
}

async fn policy() -> Policy {
    let (global, block) = tokio::join!(
        firewall_output("--getglobalstate"),
        firewall_output("--getblockall")
    );
    match global.as_deref().and_then(global_enabled) {
        Some(false) => Policy::Disabled,
        Some(true) => match block.as_deref().and_then(block_all) {
            Some(true) => Policy::BlockAll,
            Some(false) => firewall_output("--listapps")
                .await
                .as_deref()
                .and_then(parse_rules)
                .map_or(Policy::Unknown, Policy::Rules),
            None => Policy::Unknown,
        },
        None => Policy::Unknown,
    }
}

pub(super) async fn checks(state: &AppState, input: bool) -> Vec<Check> {
    let policy = policy().await;
    if matches!(policy, Policy::Disabled) {
        return Vec::new();
    }
    let app = std::env::current_exe().ok();
    let mut checks = vec![check(
        Permission::AppFirewall,
        policy.status(app.as_deref()),
    )];
    if input {
        let deskflow = state.sharing.macos_image_path().ok();
        checks.push(check(
            Permission::DeskflowFirewall,
            policy.status(deskflow.as_deref()),
        ));
    }
    checks
}

pub(super) async fn guide(state: &AppState, permission: Permission, locale: &str) -> Result<()> {
    static GUIDE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = GUIDE.try_lock().context("firewall guide already open")?;
    let policy = policy().await;
    let rules = match policy {
        Policy::Disabled => return Ok(()),
        Policy::BlockAll | Policy::Unknown => return open_settings(permission).await,
        Policy::Rules(ref rules) => rules,
    };
    let engine = permission == Permission::DeskflowFirewall;
    let exe = super::app_path(state, engine)
        .await
        .map_err(|_| anyhow!("permissionFirewallRuntimeUnavailable"))?;
    if policy.status(Some(&exe)) == Status::Granted {
        return Ok(());
    }
    let bundle = bundle_for_executable(&exe)?;
    let registered: Vec<_> = rules
        .iter()
        .filter(|(path, _)| matches_identity(path, &exe))
        .collect();
    // App paths are derived locally, not supplied by the webview or a peer.
    // `quoted form` is also needed for app paths containing shell metacharacters.
    const SCRIPT: &str = r#"
        on run argv
            set commandText to ""
            if item 2 of argv is "add" then
                set commandText to "/usr/libexec/ApplicationFirewall/socketfilterfw --add " & quoted form of (item 3 of argv) & " && "
            end if
            repeat with i from 3 to count of argv
                if i > 3 then set commandText to commandText & " && "
                set commandText to commandText & "/usr/libexec/ApplicationFirewall/socketfilterfw --unblockapp " & quoted form of (item i of argv)
            end repeat
            try
                do shell script commandText with prompt (item 1 of argv) with administrator privileges
                return "allowed"
            on error errorMessage number errorNumber
                if errorNumber is -128 then return "cancelled"
                error errorMessage number errorNumber
            end try
        end run
    "#;
    let name = if engine { "Deskflow" } else { "ScreenSwitch" };
    let prompt = if locale == "zh-CN" {
        format!("允许 {name} 接收传入连接以使用 ScreenSwitch 局域网功能？")
    } else {
        format!(
            "Allow {name} to receive incoming connections for ScreenSwitch on your local network?"
        )
    };
    let mut command = Command::new("/usr/bin/osascript");
    command.args(["-e", SCRIPT, &prompt]);
    if registered.is_empty() {
        command.arg("add").arg(bundle);
    } else {
        command
            .arg("allow")
            .args(registered.iter().map(|(path, _)| path));
    }
    let output = command.output().await?;
    ensure!(output.status.success(), "permissionMacFirewallError");
    if output.stdout == b"cancelled\n" {
        return Err(anyhow!("permissionFirewallCancelled"));
    }
    ensure!(
        output.stdout == b"allowed\n" && self::policy().await.status(Some(&exe)) == Status::Granted,
        "permissionMacFirewallUnverified"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_global_and_block_all_state() {
        assert_eq!(
            global_enabled("Firewall is disabled. (State = 0)\n"),
            Some(false)
        );
        assert_eq!(
            global_enabled("Firewall is enabled. (State = 1)\n"),
            Some(true)
        );
        assert_eq!(global_enabled("Permission denied"), None);
        assert_eq!(
            block_all("Firewall has block all state set to enabled.\n"),
            Some(true)
        );
        assert_eq!(
            block_all("Firewall has block all state set to disabled.\n"),
            Some(false)
        );
    }

    #[test]
    fn requires_a_complete_list_and_an_exact_app_or_executable_match() {
        let exe = Path::new("/Support Folder/Deskflow.app/Contents/MacOS/deskflow-core");
        let rules = "Total number of apps = 2 \n1 : /Applications/ScreenSwitch.app \n (Allow incoming connections)\n2 : /Support Folder/Deskflow.app \n (Block incoming connections)\n";
        assert!(parse_rules(&rules.replace("= 2", "= 3")).is_none());
        assert_eq!(
            Policy::Rules(parse_rules(rules).unwrap()).status(Some(exe)),
            Status::Missing
        );
        let rules = rules.replace("Block incoming", "Allow incoming");
        assert_eq!(
            Policy::Rules(parse_rules(&rules).unwrap()).status(Some(exe)),
            Status::Granted
        );
        assert_eq!(
            Policy::Rules(parse_rules(&rules).unwrap()).status(Some(Path::new(
                "/Copies/Deskflow.app/Contents/MacOS/deskflow-core"
            ))),
            Status::Unknown
        );
        assert_eq!(
            Policy::Rules(vec![(exe.into(), true)]).status(Some(exe)),
            Status::Granted
        );
        assert_eq!(Policy::BlockAll.status(Some(exe)), Status::Restricted);
        assert_eq!(Policy::Disabled.status(Some(exe)), Status::Granted);
    }
}
