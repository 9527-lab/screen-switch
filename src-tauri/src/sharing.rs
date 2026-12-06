//! ScreenSwitch-owned Deskflow session. No global Deskflow settings or trust databases.
use anyhow::{anyhow, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    net::IpAddr,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, BufReader},
    process::{Child, Command},
    sync::{Mutex, Notify, OnceCell},
};
use uuid::Uuid;

pub(crate) const PORT: u16 = 48220;
#[cfg(windows)]
const WINDOWS_RUNTIME: &str = "runtime-windows";
#[cfg(windows)]
const WINDOWS_ENGINE: &str = r"runtime\deskflow-core.exe";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Offer {
    pub instance: Uuid,
    pub certificate: String,
    pub can_host: bool,
}

impl Offer {
    pub fn valid(&self) -> bool {
        !self.instance.is_nil()
            && self.certificate.len() == 64
            && self
                .certificate
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }
}

/// Only the device not displayed needs to capture and forward hardware input.
/// The displayed device remains a client, so its local hardware works natively.
pub fn host_for_target(
    local: &Offer,
    peer: &Offer,
    target_is_local: bool,
) -> Result<bool, &'static str> {
    let local_host = !target_is_local;
    if !local.valid()
        || !peer.valid()
        || !(if local_host {
            local.can_host
        } else {
            peer.can_host
        })
    {
        return Err("shareUnsupportedPair");
    }
    Ok(local_host)
}

const EMERGENCY_RECLAIM_KEYSTROKE: &str = "Control+Alt+Shift+F12";

/// Translate a ScreenSwitch shortcut string into Deskflow `server.conf`
/// `keystroke(...)` syntax for the given Host platform.
pub(crate) fn deskflow_keystroke(shortcut: &str, host_platform: &str) -> Option<String> {
    let mut ctrl = false;
    let mut shift = false;
    let mut alt = false;
    let mut cmd = false;
    let mut main_key: Option<String> = None;

    for raw in shortcut.split('+') {
        let token = raw.trim();
        if token.is_empty() {
            return None;
        }
        match token.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => ctrl = true,
            "shift" => shift = true,
            "alt" | "option" => alt = true,
            "cmd" | "command" | "super" | "meta" | "win" => cmd = true,
            _ => {
                if main_key.is_some() {
                    return None;
                }
                main_key = Some(map_deskflow_key(token)?);
            }
        }
    }

    let key = main_key?;
    let mut parts: Vec<&str> = Vec::new();
    if ctrl {
        parts.push("Control");
    }
    if shift {
        parts.push("Shift");
    }
    // Deskflow's OSXKeyState maps KeyModifierAlt -> cmdKey (⌘) and
    // KeyModifierSuper -> optionKey (⌥), whereas MSWindowsComputer maps
    // KeyModifierAlt -> MOD_ALT and KeyModifierSuper -> MOD_WIN.
    if host_platform == "darwin" {
        if cmd {
            parts.push("Alt");
        }
        if alt {
            parts.push("Super");
        }
    } else {
        if alt {
            parts.push("Alt");
        }
        if cmd {
            parts.push("Super");
        }
    }
    if parts.is_empty() && !key.starts_with('F') {
        return None;
    }
    parts.push(&key);
    Some(parts.join("+"))
}

fn map_deskflow_key(token: &str) -> Option<String> {
    let upper = token.to_ascii_uppercase();
    if let Some(letter) = upper.strip_prefix("KEY") {
        if letter.len() == 1 && letter.bytes().all(|b| b.is_ascii_uppercase()) {
            return Some(letter.to_ascii_lowercase());
        }
    }
    if let Some(digit) = upper.strip_prefix("DIGIT") {
        if digit.len() == 1 && digit.bytes().all(|b| b.is_ascii_digit()) {
            return Some(digit.to_owned());
        }
    }
    if token.len() == 1 {
        let ch = token.chars().next()?;
        if ch.is_ascii_alphabetic() {
            return Some(ch.to_ascii_lowercase().to_string());
        }
        if ch.is_ascii_digit() {
            return Some(ch.to_string());
        }
    }
    if let Some(num) = upper.strip_prefix('F') {
        if let Ok(n) = num.parse::<u8>() {
            if (1..=35).contains(&n) {
                return Some(format!("F{n}"));
            }
        }
    }
    let mapped = match upper.as_str() {
        "ARROWUP" | "UP" => "Up",
        "ARROWDOWN" | "DOWN" => "Down",
        "ARROWLEFT" | "LEFT" => "Left",
        "ARROWRIGHT" | "RIGHT" => "Right",
        "SPACE" => "Space",
        "ENTER" | "RETURN" => "Return",
        "TAB" => "Tab",
        "BACKSPACE" => "BackSpace",
        "DELETE" => "Delete",
        "ESCAPE" | "ESC" => "Escape",
        "HOME" => "Home",
        "END" => "End",
        "PAGEUP" => "PageUp",
        "PAGEDOWN" => "PageDown",
        "MINUS" | "-" => "Minus",
        "EQUAL" | "=" => "Equal",
        "BRACKETLEFT" | "[" => "BracketL",
        "BRACKETRIGHT" | "]" => "BracketR",
        "BACKSLASH" | "\\" => "Backslash",
        "SEMICOLON" | ";" => "Semicolon",
        "QUOTE" | "'" => "Apostrophe",
        "COMMA" | "," => "Comma",
        "PERIOD" | "." => "Period",
        "SLASH" | "/" => "Slash",
        "BACKQUOTE" | "`" => "Grave",
        _ => return None,
    };
    Some(mapped.to_owned())
}

fn render_server(primary: &str, host_shortcut: Option<&str>) -> String {
    // Deskflow 1.27 takes screen names from QSettings. Leave out edge links;
    // only ScreenSwitch selects the visible endpoint after a DDC write.
    // Bind both the emergency escape and the user's configured switch shortcut
    // so pressing the shortcut on the Host hardware always reclaims local input
    // even if the remote peer is asleep, locked, or unreachable.
    let mut config = format!(
        "section: options\n    clipboardSharing = false\n    keystroke({EMERGENCY_RECLAIM_KEYSTROKE}) = switchToScreen({primary})\n"
    );
    if let Some(shortcut) = host_shortcut.filter(|ks| {
        !ks.eq_ignore_ascii_case(EMERGENCY_RECLAIM_KEYSTROKE)
            && ks
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'_')
    }) {
        config.push_str(&format!(
            "    keystroke({shortcut}) = switchToScreen({primary})\n"
        ));
    }
    config.push_str("end\n");
    config
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RouteFailure {
    MacAccessibility,
    SessionSuperseded,
}

impl std::fmt::Display for RouteFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MacAccessibility => f.write_str("macOS denied Deskflow accessibility access"),
            Self::SessionSuperseded => f.write_str("input session was released or superseded"),
        }
    }
}

impl std::error::Error for RouteFailure {}

const MAC_ACCESSIBILITY_DENIED: &str =
    "FATAL: a runtime error occurred: assistive devices does not trust this process, allow it in system settings.";

struct Identity {
    offer: Offer,
    pem: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    binary: PathBuf,
    sha256: String,
    archive_sha256: String,
    #[serde(default)]
    input_route: bool,
}

#[derive(Clone, PartialEq, Eq)]
struct Peer {
    id: Uuid,
    address: IpAddr,
    offer: Offer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MacosModifierTarget {
    Ctrl,
    Win,
    Alt,
    Shift,
    None,
}

impl MacosModifierTarget {
    pub(crate) fn deskflow_option(self) -> &'static str {
        match self {
            Self::Ctrl => "ctrl",
            Self::Win => "super",
            Self::Alt => "alt",
            Self::Shift => "shift",
            Self::None => "none",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MacosDeleteTarget {
    Backspace,
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MacosKeyMap {
    pub command: MacosModifierTarget,
    pub control: MacosModifierTarget,
    pub option: MacosModifierTarget,
    pub delete: MacosDeleteTarget,
}

impl Default for MacosKeyMap {
    fn default() -> Self {
        Self {
            command: MacosModifierTarget::Ctrl,
            control: MacosModifierTarget::Win,
            option: MacosModifierTarget::Alt,
            delete: MacosDeleteTarget::Backspace,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum EngineRole {
    Host {
        shortcut: Option<String>,
        macos_key_map: Option<MacosKeyMap>,
        reverse_mac_wheel: bool,
    },
    Receiver {
        reverse_scroll: bool,
    },
}

impl EngineRole {
    pub(crate) fn for_sharing(
        local_is_host: bool,
        local_platform: &str,
        peer_platform: &str,
        local_reverse_mouse_scroll: bool,
        host_shortcut: Option<String>,
        local_macos_key_map: Option<MacosKeyMap>,
    ) -> Self {
        let mac_windows_pair = local_platform == "darwin" && peer_platform == "win32";
        if local_is_host {
            let macos_key_map = local_macos_key_map.filter(|_| mac_windows_pair);
            Self::Host {
                shortcut: host_shortcut,
                macos_key_map,
                reverse_mac_wheel: mac_windows_pair && local_reverse_mouse_scroll,
            }
        } else {
            Self::Receiver {
                reverse_scroll: mac_windows_pair && local_reverse_mouse_scroll,
            }
        }
    }

    pub(crate) fn is_host(&self) -> bool {
        matches!(self, Self::Host { .. })
    }

    pub(crate) fn host_shortcut(&self) -> Option<&str> {
        match self {
            Self::Host { shortcut, .. } => shortcut.as_deref(),
            Self::Receiver { .. } => None,
        }
    }

    pub(crate) fn macos_key_map(&self) -> Option<MacosKeyMap> {
        match self {
            Self::Host { macos_key_map, .. } => *macos_key_map,
            Self::Receiver { .. } => None,
        }
    }

    fn reverse_scroll(&self) -> bool {
        matches!(
            self,
            Self::Receiver {
                reverse_scroll: true
            }
        )
    }

    fn reverse_mac_wheel(&self) -> bool {
        matches!(
            self,
            Self::Host {
                reverse_mac_wheel: true,
                ..
            }
        )
    }
}

enum EngineProcess {
    Direct {
        child: Child,
        #[cfg(windows)]
        _job: std::os::windows::io::OwnedHandle,
    },
    #[cfg(windows)]
    Service(crate::windows_service::ServiceSession),
}

impl EngineProcess {
    fn has_exited(&mut self) -> Result<bool> {
        match self {
            Self::Direct { child, .. } => Ok(child.try_wait()?.is_some()),
            #[cfg(windows)]
            Self::Service(session) => Ok(session.has_exited()),
        }
    }

    async fn stop(&mut self) {
        match self {
            Self::Direct { child, .. } => {
                let _ = child.kill().await;
                let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
            }
            #[cfg(windows)]
            Self::Service(session) => session.stop().await,
        }
    }
}

struct Engine {
    peer: Peer,
    process: EngineProcess,
    observers: Vec<tokio::task::JoinHandle<()>>,
    connected: Arc<AtomicBool>,
    connect_epoch: Arc<AtomicU64>,
    disconnected_at_ms: Arc<AtomicU64>,
    started_at: Instant,
    accessibility_denied: Arc<AtomicBool>,
    controls: PathBuf,
    role: EngineRole,
    routed: Option<(Uuid, u64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EngineHealth {
    Stopped,
    Healthy,
    NeedsReroute { target: Uuid },
    Disconnected { elapsed: Duration },
    Exited { accessibility_denied: bool },
}

pub struct Sharing {
    directory: PathBuf,
    resources: PathBuf,
    identity: OnceCell<Identity>,
    engine: Mutex<Option<Engine>>,
    runtime_lock: Mutex<()>,
    reclaim_notify: Arc<Notify>,
}

impl Sharing {
    pub fn new(directory: PathBuf, resources: PathBuf) -> Self {
        Self {
            directory,
            resources,
            identity: OnceCell::new(),
            engine: Mutex::new(None),
            runtime_lock: Mutex::new(()),
            reclaim_notify: Arc::new(Notify::new()),
        }
    }

    pub(crate) async fn wait_reclaim(&self) {
        self.reclaim_notify.notified().await;
    }

    #[cfg(windows)]
    pub(crate) async fn ensure_windows_service_ready(&self) -> bool {
        let Ok(archive_sha) = self.runtime_archive_sha256() else {
            return false;
        };
        let archive_path = self.resources.join("runtime.tar.gz");
        let Some(trust_path) = self.resources.parent().map(|parent| {
            parent
                .join("native")
                .join(crate::windows_service::TRUST_MANIFEST_NAME)
        }) else {
            return false;
        };
        crate::windows_service::ensure_ready(&archive_sha, &archive_path, &trust_path).await
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn runtime_archive_sha256(&self) -> Result<String> {
        Ok(self.manifest()?.archive_sha256)
    }

    fn manifest(&self) -> Result<Manifest> {
        Ok(serde_json::from_slice(&fs::read(
            self.resources.join("manifest.json"),
        )?)?)
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn macos_image_path(&self) -> Result<PathBuf> {
        let binary = self.manifest()?.binary;
        ensure!(
            binary
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_))),
            "invalid manifest path"
        );
        Ok(self.macos_runtime().join(binary))
    }

    #[cfg(target_os = "macos")]
    fn macos_runtime(&self) -> PathBuf {
        self.directory.join("runtime-macos")
    }

    #[cfg(windows)]
    pub(crate) fn windows_image_path(&self) -> PathBuf {
        self.directory.join(WINDOWS_RUNTIME).join(WINDOWS_ENGINE)
    }

    #[cfg(windows)]
    pub(crate) async fn probe_windows_firewall(&self, path: &Path) -> Result<bool> {
        use std::net::Ipv4Addr;

        if crate::permissions::windows_deskflow_firewall_granted(path).await {
            return Ok(true);
        }
        // Do not compete with a running session or replace its TCP listener.
        // Holding the engine lock prevents a new session from racing the probe.
        let mut engine = self.engine.try_lock().context("Deskflow is busy")?;
        if let Some(engine) = engine.as_mut() {
            ensure!(engine.process.has_exited()?, "Deskflow is already running");
        }
        let mut child = windows_firewall_probe(path, Ipv4Addr::UNSPECIFIED, PORT)
            .stdout(Stdio::null())
            .spawn()
            .context("could not start Deskflow firewall probe")?;
        let _job = own_child(&child)?;
        let granted = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                if let Some(status) = child.try_wait()? {
                    anyhow::bail!("Deskflow firewall probe exited early: {status}");
                }
                if crate::permissions::windows_deskflow_firewall_granted(path).await {
                    return Ok::<_, anyhow::Error>(true);
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        })
        .await;
        let _ = child.kill().await;
        granted.unwrap_or(Ok(false))
    }

    async fn identity(&self) -> Result<&Identity> {
        self.identity
            .get_or_try_init(|| async {
                let rcgen::CertifiedKey { cert, key_pair } =
                    rcgen::generate_simple_self_signed(vec!["screenswitch.local".into()])?;
                Ok(Identity {
                    offer: Offer {
                        instance: Uuid::new_v4(),
                        certificate: hash(cert.der()),
                        can_host: self.manifest()?.input_route,
                    },
                    pem: format!("{}{}", cert.pem(), key_pair.serialize_pem()),
                })
            })
            .await
    }

    pub async fn offer(&self) -> Result<Offer> {
        Ok(self.identity().await?.offer.clone())
    }

    pub async fn stop_if_idle(&self, access: &Mutex<()>) -> bool {
        if let Ok(_guard) = access.try_lock() {
            self.stop().await;
            true
        } else {
            false
        }
    }

    pub async fn stop(&self) {
        let existing = self.engine.lock().await.take();
        if let Some(engine) = existing {
            stop_engine_process(engine).await;
            tracing::info!(target: "screenswitch", event = "input_engine_stopped");
        }
    }

    pub(crate) async fn stop_if_host(&self) -> bool {
        let existing = {
            let mut running = self.engine.lock().await;
            if running.as_ref().is_some_and(|engine| engine.role.is_host()) {
                running.take()
            } else {
                None
            }
        };
        if let Some(engine) = existing {
            stop_engine_process(engine).await;
            tracing::info!(target: "screenswitch", event = "input_engine_stopped");
            true
        } else {
            false
        }
    }

    pub(crate) async fn holds_host_shortcut(&self) -> bool {
        let mut running = self.engine.lock().await;
        running.as_mut().is_some_and(|engine| {
            engine.role.host_shortcut().is_some() && !engine.process.has_exited().unwrap_or(true)
        })
    }

    pub(crate) async fn health(&self) -> EngineHealth {
        let mut running = self.engine.lock().await;
        let Some(engine) = running.as_mut() else {
            return EngineHealth::Stopped;
        };
        if engine.process.has_exited().unwrap_or(true) {
            return EngineHealth::Exited {
                accessibility_denied: engine.accessibility_denied.load(Ordering::Acquire),
            };
        }
        if engine.connected.load(Ordering::Acquire) {
            if engine.role.is_host() {
                let current_epoch = engine.connect_epoch.load(Ordering::Acquire);
                if let Some((target, routed_epoch)) = engine.routed {
                    if routed_epoch != current_epoch {
                        return EngineHealth::NeedsReroute { target };
                    }
                }
            }
            return EngineHealth::Healthy;
        }
        let now_ms = engine.started_at.elapsed().as_millis() as u64;
        let since_ms = engine.disconnected_at_ms.load(Ordering::Acquire);
        EngineHealth::Disconnected {
            elapsed: Duration::from_millis(now_ms.saturating_sub(since_ms)),
        }
    }

    pub(crate) async fn prepare(
        &self,
        local: Uuid,
        peer_id: Uuid,
        address: IpAddr,
        offer: Offer,
        role: EngineRole,
        transition: Uuid,
    ) -> Result<()> {
        let local_is_host = role.is_host();
        ensure!(
            matches!(address, IpAddr::V4(ip) if !ip.is_unspecified() && !ip.is_multicast() && !ip.is_broadcast()),
            "invalid address"
        );
        let identity = self.identity().await?;
        ensure!(
            if local_is_host {
                identity.offer.can_host
            } else {
                offer.can_host
            },
            "unsupported host"
        );
        let peer = Peer {
            id: peer_id,
            address,
            offer,
        };
        let mut running = self.engine.lock().await;
        if let Some(engine) = running.as_mut() {
            if engine.peer == peer
                && engine.role == role
                && !engine.process.has_exited()?
                && engine.connected.load(Ordering::Acquire)
            {
                return Ok(());
            }
        }
        if let Some(old_engine) = running.take() {
            stop_engine_process(old_engine).await;
        }
        let executable = self.unpack().await?;
        let base = self.directory.join("session");
        let own = screen(local);
        let remote = screen(peer_id);
        let backspace_to_delete = role
            .macos_key_map()
            .is_some_and(|key_map| key_map.delete == MacosDeleteTarget::Delete);
        let started_at = Instant::now();
        let connected = Arc::new(AtomicBool::new(false));
        let connect_epoch = Arc::new(AtomicU64::new(0));
        let disconnected_at_ms = Arc::new(AtomicU64::new(0));
        let accessibility_denied = Arc::new(AtomicBool::new(false));

        #[cfg(windows)]
        let mut use_service = self.ensure_windows_service_ready().await;
        #[cfg(not(windows))]
        let mut use_service = false;

        #[cfg(windows)]
        let mut service_launch = None;
        #[cfg(windows)]
        if use_service {
            let cert = crate::windows_service::protected_session_dir().join("certificate.pem");
            let server = crate::windows_service::protected_session_dir().join("server.conf");
            let settings_text = build_deskflow_settings(
                &own,
                &remote,
                address,
                &qt_path(&cert)?,
                &qt_path(&server)?,
                &role,
            );
            let request = crate::windows_service::ServiceStartRequest {
                host: local_is_host,
                settings_ini: settings_text,
                server_conf: local_is_host.then(|| render_server(&own, role.host_shortcut())),
                certificate_pem: identity.pem.clone(),
                peer_fingerprint: peer.offer.certificate.clone(),
                backspace_to_delete,
            };
            match crate::windows_service::spawn_session(request).await {
                Ok((session, stream)) => {
                    let exited = session.exited_flag();
                    service_launch = Some((
                        crate::windows_service::protected_ipc_dir(),
                        EngineProcess::Service(session),
                        vec![stream],
                        Some(exited),
                    ));
                }
                Err(error) => {
                    tracing::warn!(
                        target: "screenswitch",
                        event = "windows_service_spawn_failed",
                        %transition,
                        %error
                    );
                    use_service = false;
                }
            }
        }

        #[cfg(windows)]
        let (controls, process, streams, service_exited) = if let Some(launched) = service_launch {
            launched
        } else {
            let settings = base.join("Deskflow.conf");
            let tls = base.join("tls");
            let server = base.join("server.conf");
            let portable = executable
                .parent()
                .context("invalid executable")?
                .join("settings");
            fs::create_dir_all(&portable)?;
            fs::write(portable.join("Deskflow.conf"), "[core]\n")?;
            fs::create_dir_all(&tls)?;
            let cert = base.join("certificate.pem");
            write_secret(&cert, &identity.pem)?;
            for name in ["trusted-servers", "trusted-clients"] {
                fs::write(
                    tls.join(name),
                    format!("v2:sha256:{}\n", peer.offer.certificate),
                )?;
            }
            if local_is_host {
                fs::write(&server, render_server(&own, role.host_shortcut()))?;
            }
            let _ = fs::remove_file(base.join("route"));
            let _ = fs::remove_file(base.join("route-result"));
            let settings_text = build_deskflow_settings(
                &own,
                &remote,
                address,
                &qt_path(&cert)?,
                &qt_path(&server)?,
                &role,
            );
            fs::write(&settings, settings_text)?;
            let mut command = Command::new(&executable);
            command
                .arg(if local_is_host { "server" } else { "client" })
                .arg("--settings")
                .arg(&settings)
                .env("SCREENSWITCH_ROUTE_DIR", &base)
                .env("SCREENSWITCH_PARENT_PID", std::process::id().to_string())
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            if backspace_to_delete {
                command.env("SCREENSWITCH_BACKSPACE_TO_DELETE", "1");
            } else {
                command.env_remove("SCREENSWITCH_BACKSPACE_TO_DELETE");
            }
            if role.reverse_mac_wheel() {
                command.env("SCREENSWITCH_REVERSE_MAC_WHEEL", "1");
            } else {
                command.env_remove("SCREENSWITCH_REVERSE_MAC_WHEEL");
            }
            command.creation_flags(0x08000000);
            command.arg("--new-instance");
            let mut child = command
                .spawn()
                .context("could not start packaged Deskflow")?;
            let job = own_child(&child)?;
            let streams = [
                child
                    .stdout
                    .take()
                    .map(|s| Box::new(s) as Box<dyn AsyncRead + Unpin + Send>),
                child.stderr.take().map(|s| Box::new(s) as _),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
            (
                base,
                EngineProcess::Direct { child, _job: job },
                streams,
                None,
            )
        };

        #[cfg(not(windows))]
        let (controls, process, streams, service_exited) = {
            let _ = &mut use_service;
            let settings = base.join("Deskflow.conf");
            let tls = base.join("tls");
            let server = base.join("server.conf");
            fs::create_dir_all(&tls)?;
            let cert = base.join("certificate.pem");
            write_secret(&cert, &identity.pem)?;
            for name in ["trusted-servers", "trusted-clients"] {
                fs::write(
                    tls.join(name),
                    format!("v2:sha256:{}\n", peer.offer.certificate),
                )?;
            }
            if local_is_host {
                fs::write(&server, render_server(&own, role.host_shortcut()))?;
            }
            let _ = fs::remove_file(base.join("route"));
            let _ = fs::remove_file(base.join("route-result"));
            // Deskflow applies these built-in client settings only when injecting
            // received scroll events. No system-wide interception is involved.
            let settings_text = build_deskflow_settings(
                &own,
                &remote,
                address,
                &qt_path(&cert)?,
                &qt_path(&server)?,
                &role,
            );
            fs::write(&settings, settings_text)?;
            let mut command = Command::new(&executable);
            command
                .arg(if local_is_host { "server" } else { "client" })
                .arg("--settings")
                .arg(&settings)
                .env("SCREENSWITCH_ROUTE_DIR", &base)
                .env("SCREENSWITCH_PARENT_PID", std::process::id().to_string())
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            if backspace_to_delete {
                command.env("SCREENSWITCH_BACKSPACE_TO_DELETE", "1");
            } else {
                command.env_remove("SCREENSWITCH_BACKSPACE_TO_DELETE");
            }
            if role.reverse_mac_wheel() {
                command.env("SCREENSWITCH_REVERSE_MAC_WHEEL", "1");
            } else {
                command.env_remove("SCREENSWITCH_REVERSE_MAC_WHEEL");
            }
            // Each ScreenSwitch instance already supervises a single child in its
            // own session directory; bypass Deskflow's global QSharedMemory check
            // so a recently terminated process can never trigger s_exitDuplicate.
            command.arg("--new-instance");
            let mut child = command
                .spawn()
                .context("could not start packaged Deskflow")?;
            let streams = [
                child
                    .stdout
                    .take()
                    .map(|s| Box::new(s) as Box<dyn AsyncRead + Unpin + Send>),
                child.stderr.take().map(|s| Box::new(s) as _),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
            (base, EngineProcess::Direct { child }, streams, None)
        };
        let mut observers = Vec::with_capacity(streams.len());
        for stream in streams {
            observers.push(tokio::spawn(observe(
                stream,
                Arc::clone(&connected),
                Arc::clone(&connect_epoch),
                Arc::clone(&disconnected_at_ms),
                started_at,
                Arc::clone(&accessibility_denied),
                Arc::clone(&self.reclaim_notify),
                service_exited.clone(),
                transition,
                local_is_host,
                own.clone(),
                remote.clone(),
            )));
        }
        let reverse_shared_scroll = role.reverse_scroll() || role.reverse_mac_wheel();
        *running = Some(Engine {
            peer,
            process,
            observers,
            connected,
            connect_epoch,
            disconnected_at_ms,
            started_at,
            accessibility_denied,
            controls,
            role,
            routed: None,
        });
        tracing::info!(target: "screenswitch", event = "input_engine_started", %transition, host = local_is_host, reverse_shared_scroll, service = use_service);
        Ok(())
    }

    pub async fn wait_connected(&self, transition: Uuid) -> Result<()> {
        for _ in 0..130 {
            let exited = {
                let mut running = self.engine.lock().await;
                let engine = running.as_mut().context("engine missing")?;
                if engine.process.has_exited()? {
                    Some(Arc::clone(&engine.accessibility_denied))
                } else if engine.connected.load(Ordering::Acquire) {
                    tracing::info!(target: "screenswitch", event = "input_engine_connected", %transition);
                    return Ok(());
                } else {
                    None
                }
            };
            if let Some(denied) = exited {
                // Let the bounded output observer drain the fatal line after exit.
                tokio::time::sleep(Duration::from_millis(50)).await;
                if denied.load(Ordering::Acquire) {
                    return Err(RouteFailure::MacAccessibility.into());
                }
                anyhow::bail!("engine exited");
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Err(anyhow!("connection timeout"))
    }

    pub async fn route(&self, transition: Uuid, target: Uuid) -> Result<()> {
        let mut running = self.engine.lock().await;
        let engine = running.as_mut().context("engine missing")?;
        ensure!(
            engine.role.is_host() && engine.connected.load(Ordering::Acquire),
            "not a connected host"
        );
        // Use a different request identifier even on retry; an earlier ACK
        // cannot satisfy the next request. Only the private child reads this.
        let request = Uuid::new_v4().simple().to_string();
        let expected = format!("{request} {}", screen(target));
        let pending = engine.controls.join("route-new");
        fs::write(&pending, &expected)?;
        fs::rename(&pending, engine.controls.join("route"))?;
        for _ in 0..80 {
            ensure!(
                !engine.process.has_exited()? && engine.connected.load(Ordering::Acquire),
                "engine disconnected"
            );
            if fs::read_to_string(engine.controls.join("route-result")).is_ok_and(|v| v == expected)
            {
                let epoch = engine.connect_epoch.load(Ordering::Acquire);
                engine.routed = Some((target, epoch));
                tracing::info!(target: "screenswitch", event = "input_route_confirmed", %transition);
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        Err(anyhow!("route not confirmed"))
    }

    pub(crate) async fn unpack(&self) -> Result<PathBuf> {
        // Preparing a session and checking permissions may both need the engine.
        // Serialize extraction and keep verifying the actual executable on use.
        let _runtime = self.runtime_lock.lock().await;
        let meta = self.manifest()?;
        ensure!(
            meta.binary
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_))),
            "invalid manifest path"
        );
        let archive = self.resources.join("runtime.tar.gz");
        #[cfg(not(any(windows, target_os = "macos")))]
        let runtime = self.directory.join(format!(
            "runtime-{}",
            &hash(meta.archive_sha256.as_bytes())[..16]
        ));
        // Keep the granted app at one path across releases. A receipt still
        // invalidates the cache when anything in the archive (e.g. Qt) changes.
        #[cfg(target_os = "macos")]
        let runtime = self.macos_runtime();
        #[cfg(windows)]
        let runtime = {
            ensure!(
                meta.binary == Path::new(WINDOWS_ENGINE),
                "unexpected Windows Deskflow binary path"
            );
            self.directory.join(WINDOWS_RUNTIME)
        };
        #[cfg(windows)]
        let executable = self.windows_image_path();
        #[cfg(not(windows))]
        let executable = runtime.join(&meta.binary);
        #[cfg(any(windows, target_os = "macos"))]
        let current = fs::read_to_string(runtime.join("archive.sha256"))
            .is_ok_and(|hash| hash == meta.archive_sha256);
        #[cfg(not(any(windows, target_os = "macos")))]
        let current = true;
        if current && executable_matches(&executable, &meta.sha256).await {
            return Ok(executable);
        }
        ensure!(
            hash(&tokio::fs::read(&archive).await?) == meta.archive_sha256,
            "engine archive checksum mismatch"
        );
        #[cfg(any(windows, target_os = "macos"))]
        let staging = {
            fs::create_dir_all(&self.directory)?;
            tempfile::tempdir_in(&self.directory)?
        };
        #[cfg(any(windows, target_os = "macos"))]
        let destination = staging.path();
        #[cfg(not(any(windows, target_os = "macos")))]
        let destination = {
            fs::create_dir_all(&runtime)?;
            runtime.as_path()
        };
        #[cfg(windows)]
        let tar = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .context("missing Windows system root")?
            .join("System32/tar.exe");
        #[cfg(not(windows))]
        let tar = PathBuf::from("/usr/bin/tar");
        let mut command = Command::new(tar);
        #[cfg(windows)]
        command.creation_flags(0x08000000);
        ensure!(
            command
                .arg("-xzf")
                .arg(archive)
                .arg("-C")
                .arg(destination)
                .output()
                .await?
                .status
                .success(),
            "cannot extract engine"
        );
        ensure!(
            executable_matches(&destination.join(&meta.binary), &meta.sha256).await,
            "engine binary checksum mismatch"
        );
        #[cfg(any(windows, target_os = "macos"))]
        {
            fs::write(destination.join("archive.sha256"), &meta.archive_sha256)?;
            #[cfg(target_os = "macos")]
            install_macos_runtime(destination, &runtime)?;
            #[cfg(windows)]
            install_windows_runtime(destination, &runtime)?;
        }
        Ok(executable)
    }
}

#[cfg(windows)]
fn windows_firewall_probe(executable: &Path, address: std::net::Ipv4Addr, port: u16) -> Command {
    let mut command = Command::new(executable);
    command
        .arg("--screenswitch-firewall-probe")
        .arg(address.to_string())
        .arg(port.to_string())
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x08000000)
        .kill_on_drop(true);
    command
}

#[cfg(windows)]
fn install_windows_runtime(staged: &Path, runtime: &Path) -> Result<()> {
    // Firewall rules bind the full image path. Publish a complete verified
    // tree at that path instead of merging new DLLs into an old install.
    if !runtime.exists() {
        return fs::rename(staged, runtime).context("cannot install Deskflow runtime");
    }
    let backup_dir = tempfile::tempdir_in(runtime.parent().context("missing runtime parent")?)?;
    let backup = backup_dir.path().join(WINDOWS_RUNTIME);
    fs::rename(runtime, &backup)
        .context("cannot replace Deskflow runtime; it may still be running")?;
    if let Err(error) = fs::rename(staged, runtime) {
        if fs::rename(&backup, runtime).is_err() {
            let _ = backup_dir.keep();
            anyhow::bail!("cannot update or restore the Deskflow runtime: {error}");
        }
        return Err(error).context("cannot update Deskflow runtime");
    }
    Ok(())
}

async fn executable_matches(path: &Path, sha: &str) -> bool {
    tokio::fs::read(path)
        .await
        .is_ok_and(|bytes| hash(&bytes) == sha)
}

#[cfg(target_os = "macos")]
fn install_macos_runtime(staged: &Path, runtime: &Path) -> Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    if !runtime.exists() {
        fs::rename(staged, runtime)?;
    } else {
        // Publish a complete directory atomically. TempDir removes the old
        // tree now at the staging path, leaving no gap at the authorized path.
        let source = CString::new(staged.as_os_str().as_bytes())?;
        let target = CString::new(runtime.as_os_str().as_bytes())?;
        if unsafe { libc::renamex_np(source.as_ptr(), target.as_ptr(), libc::RENAME_SWAP) } != 0 {
            return Err(std::io::Error::last_os_error()).context("cannot update Deskflow runtime");
        }
    }
    Ok(())
}

#[cfg(windows)]
fn own_child(child: &Child) -> Result<std::os::windows::io::OwnedHandle> {
    use std::{
        os::windows::io::{FromRawHandle, OwnedHandle},
        ptr::null,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    // The job holds only our own freshly spawned process. Closing it on app
    // termination (including a crash) is required to stop remote input.
    let process = child
        .raw_handle()
        .context("engine exited before job assignment")?;
    unsafe {
        let handle = CreateJobObjectW(null(), null());
        if handle.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        let job = OwnedHandle::from_raw_handle(handle);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of_val(&limits) as u32,
        ) == 0
            || AssignProcessToJobObject(handle, process) == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(job)
    }
}

fn hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
fn screen(id: Uuid) -> String {
    format!("ss-{}", id.simple())
}
fn qt_path(path: &Path) -> Result<String> {
    // QSettings INI string escaping (using forward slashes on Windows).
    let path = path
        .to_str()
        .context("non-Unicode path")?
        .replace('\\', "/");
    ensure!(!path.chars().any(char::is_control), "invalid path");
    Ok(format!("\"{}\"", path.replace('"', "\\\"")))
}
fn write_secret(path: &Path, pem: &str) -> Result<()> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(pem.as_bytes())?;
    Ok(())
}

async fn stop_engine_process(mut engine: Engine) {
    for observer in engine.observers.drain(..) {
        observer.abort();
        let _ = observer.await;
    }
    engine.process.stop().await;
    let _ = tokio::fs::remove_file(engine.controls.join("certificate.pem")).await;
}

async fn observe(
    stream: impl AsyncRead + Unpin,
    connected: Arc<AtomicBool>,
    connect_epoch: Arc<AtomicU64>,
    disconnected_at_ms: Arc<AtomicU64>,
    started_at: Instant,
    accessibility_denied: Arc<AtomicBool>,
    reclaim_notify: Arc<Notify>,
    service_exited: Option<Arc<AtomicBool>>,
    transition: Uuid,
    host: bool,
    own: String,
    peer: String,
) {
    let mut lines = BufReader::new(stream).lines();
    let reclaim_pattern = format!("\" to \"{own}\" at ");
    while let Ok(Some(line)) = lines.next_line().await {
        let line = line.trim_end();
        // Strict allowlist. The upstream debug stream is deliberately not saved.
        if line.ends_with(MAC_ACCESSIBILITY_DENIED) {
            accessibility_denied.store(true, Ordering::Release);
            tracing::warn!(target: "screenswitch", event = "input_engine_accessibility_denied", %transition);
        } else if host && line.contains("switch from \"") && line.contains(&reclaim_pattern) {
            tracing::info!(target: "screenswitch", event = "input_host_hotkey_reclaimed", %transition);
            reclaim_notify.notify_one();
        } else if (!host && line.ends_with("DEBUG: connected to server"))
            || (host && line.ends_with(&format!("DEBUG: client \"{peer}\" has connected")))
        {
            connect_epoch.fetch_add(1, Ordering::AcqRel);
            disconnected_at_ms.store(0, Ordering::Release);
            connected.store(true, Ordering::Release);
        } else if (!host && line.ends_with("DEBUG: disconnected from server"))
            || (host
                && (line.ends_with(&format!("client \"{peer}\" has disconnected"))
                    || line.ends_with(&format!("client \"{peer}\" is dead"))
                    || line.ends_with(&format!("disconnecting client \"{peer}\""))
                    || line.ends_with(&format!("forced disconnection of client \"{peer}\""))))
        {
            if connected.swap(false, Ordering::AcqRel) {
                disconnected_at_ms
                    .store(started_at.elapsed().as_millis() as u64, Ordering::Release);
                tracing::info!(target: "screenswitch", event = "input_engine_disconnected", %transition, host);
            }
        }
    }
    if let Some(flag) = service_exited {
        flag.store(true, Ordering::Release);
    }
}

fn build_deskflow_settings(
    own: &str,
    remote: &str,
    address: IpAddr,
    cert: &str,
    server: &str,
    role: &EngineRole,
) -> String {
    let invert = if role.reverse_scroll() {
        "true"
    } else {
        "false"
    };
    let port = PORT.to_string();
    let address = address.to_string();
    let mut pairs: Vec<(String, String)> = vec![
        ("core/computerName".into(), own.into()),
        ("core/port".into(), port),
        // Never prevent idle display or system sleep on either machine;
        // keeping the Host awake while the Receiver sleeps causes
        // shared monitors to auto-switch back to Host with detached input.
        ("core/preventSleep".into(), "false".into()),
        ("client/remoteHost".into(), address),
        ("client/languageSync".into(), "false".into()),
        ("client/invertXScroll".into(), invert.into()),
        ("client/invertYScroll".into(), invert.into()),
        // Deskflow 1.27 reads each known computer and its per-computer
        // modifier overrides from `[computer_<canonicalName>]` INI groups.
        (format!("computer_{own}/name"), own.into()),
        (format!("computer_{remote}/name"), remote.into()),
        ("log/level".into(), "Debug".into()),
        ("security/tlsEnabled".into(), "true".into()),
        ("security/checkPeerFingerprints".into(), "true".into()),
        ("security/certificate".into(), cert.into()),
        ("server/externalConfig".into(), "true".into()),
        ("server/externalConfigFile".into(), server.into()),
        ("server/enableClipboard".into(), "false".into()),
        ("server/disableLockToComputer".into(), "true".into()),
    ];
    if let Some(key_map) = role.macos_key_map() {
        // OSXKeyState sends physical Command as Super, Control as Ctrl, and
        // Option as Alt; translate them per peer in Deskflow's ServerProxy.
        pairs.push((
            format!("computer_{remote}/modifierSuper"),
            key_map.command.deskflow_option().into(),
        ));
        pairs.push((
            format!("computer_{remote}/modifierCtrl"),
            key_map.control.deskflow_option().into(),
        ));
        pairs.push((
            format!("computer_{remote}/modifierAlt"),
            key_map.option.deskflow_option().into(),
        ));
    }
    let refs: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    render_qsettings(&refs)
}

/// Render a QSettings INI file (the format Deskflow reads with `--settings`).
/// Keys use Deskflow's `section/key` form, such as `core/port`.
fn render_qsettings(pairs: &[(&str, &str)]) -> String {
    let mut sections: std::collections::BTreeMap<&str, Vec<(&str, &str)>> = Default::default();
    for (key, value) in pairs {
        match key.split_once('/') {
            Some((section, key)) => sections.entry(section).or_default().push((key, value)),
            None => sections.entry("").or_default().push((key, value)),
        }
    }
    let mut out = String::new();
    for (section, entries) in sections {
        out.push_str(&format!("[{section}]\n"));
        for (key, value) in entries {
            out.push_str(&format!("{key}={value}\n"));
        }
        out.push('\n');
    }
    out.trim_end().to_string() + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qsettings_are_grouped_by_section() {
        let rendered = render_qsettings(&[
            ("core/port", "24800"),
            ("core/computerName", "Mac"),
            ("client/remoteHost", "a,b"),
        ]);
        assert!(rendered.contains("[core]\nport=24800\ncomputerName=Mac\n"));
        assert!(rendered.contains("[client]\nremoteHost=a,b\n"));
    }

    #[test]
    fn reverses_scroll_for_macos_windows_sharing_in_both_directions() {
        for local in ["darwin", "win32", "unsupported"] {
            for peer in ["darwin", "win32", "unsupported"] {
                for host in [true, false] {
                    for local_enabled in [true, false] {
                        let role =
                            EngineRole::for_sharing(host, local, peer, local_enabled, None, None);
                        let expected_receiver =
                            !host && local == "darwin" && peer == "win32" && local_enabled;
                        let expected_host_mac_wheel =
                            host && local == "darwin" && peer == "win32" && local_enabled;
                        assert_eq!(role.reverse_scroll(), expected_receiver);
                        assert_eq!(role.reverse_mac_wheel(), expected_host_mac_wheel);
                    }
                }
            }
        }
    }

    #[test]
    fn maps_macos_keys_only_when_mac_hosts_windows_and_renders_peer_group() {
        let map = MacosKeyMap::default();
        for local in ["darwin", "win32", "unsupported"] {
            for peer in ["darwin", "win32", "unsupported"] {
                for host in [true, false] {
                    for configured in [Some(map), None] {
                        let role = EngineRole::for_sharing(
                            host,
                            local,
                            peer,
                            false,
                            Some("Control+Alt+Right".into()),
                            configured,
                        );
                        let expected =
                            host && local == "darwin" && peer == "win32" && configured.is_some();
                        assert_eq!(role.macos_key_map().is_some(), expected);
                    }
                }
            }
        }

        let settings = build_deskflow_settings(
            "ss-local",
            "ss-peer",
            "127.0.0.1".parse().unwrap(),
            "\"cert.pem\"",
            "\"server.conf\"",
            &EngineRole::for_sharing(
                true,
                "darwin",
                "win32",
                false,
                Some("Control+Alt+Right".into()),
                Some(map),
            ),
        );
        assert!(settings.contains("[computer_ss-local]\nname=ss-local\n"));
        assert!(settings.contains("[computer_ss-peer]\n"));
        assert!(settings.contains("name=ss-peer\n"));
        assert!(settings.contains("modifierSuper=ctrl\n"));
        assert!(settings.contains("modifierCtrl=super\n"));
        assert!(settings.contains("modifierAlt=alt\n"));
    }

    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "requires prepared Windows Deskflow resources; loopback only"]
    async fn bundled_firewall_probe_listens_without_starting_a_session() -> Result<()> {
        use std::net::Ipv4Addr;

        let temp = tempfile::tempdir()?;
        let sharing = Sharing::new(
            temp.path().to_path_buf(),
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/deskflow"),
        );
        let executable = sharing.unpack().await?;
        assert_eq!(executable, sharing.windows_image_path());
        let mut child = windows_firewall_probe(&executable, Ipv4Addr::LOCALHOST, 0)
            .stdout(Stdio::piped())
            .spawn()?;
        let _job = own_child(&child)?;
        let mut output =
            BufReader::new(child.stdout.take().context("probe output missing")?).lines();
        let port: u16 = tokio::time::timeout(Duration::from_secs(5), output.next_line())
            .await??
            .context("probe did not report a port")?
            .parse()?;
        ensure!(port != 0);
        let address = (Ipv4Addr::LOCALHOST, port);
        let _connection = tokio::time::timeout(
            Duration::from_secs(2),
            tokio::net::TcpStream::connect(address),
        )
        .await??;
        assert!(sharing.engine.lock().await.is_none());
        child.kill().await?;
        assert!(tokio::net::TcpStream::connect(address).await.is_err());
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn windows_runtime_reuses_authorized_image_path_and_replaces_old_files() -> Result<()> {
        let temp = tempfile::tempdir()?;
        // The portable archive manifest uses forward slashes. The published
        // and authorized Windows path must not inherit that spelling.
        assert_eq!(
            Path::new("runtime/deskflow-core.exe"),
            Path::new(WINDOWS_ENGINE)
        );
        let runtime = temp.path().join(WINDOWS_RUNTIME);
        let image = runtime.join(WINDOWS_ENGINE);
        assert!(image.ends_with(r"runtime-windows\runtime\deskflow-core.exe"));
        assert!(!image.to_string_lossy().contains('/'));
        for contents in ["old", "new"] {
            let stage = tempfile::tempdir_in(temp.path())?;
            let binary = stage.path().join(WINDOWS_ENGINE);
            fs::create_dir_all(binary.parent().unwrap())?;
            fs::write(binary, contents)?;
            fs::write(stage.path().join("archive.sha256"), contents)?;
            install_windows_runtime(stage.path(), &runtime)?;
            assert_eq!(fs::read_to_string(&image)?, contents);
            assert_eq!(
                fs::read_to_string(runtime.join("archive.sha256"))?,
                contents
            );
            assert!(!runtime.join("obsolete.dll").exists());
            if contents == "old" {
                fs::write(runtime.join("obsolete.dll"), "old")?;
            }
        }
        assert!(install_windows_runtime(&temp.path().join("missing"), &runtime).is_err());
        assert_eq!(fs::read_to_string(image)?, "new");
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_runtime_updates_in_place() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let runtime = temp.path().join("runtime-macos");
        for contents in ["old", "new"] {
            let staging = tempfile::tempdir_in(temp.path())?;
            fs::write(staging.path().join("archive.sha256"), contents)?;
            install_macos_runtime(staging.path(), &runtime)?;
            assert_eq!(
                fs::read_to_string(runtime.join("archive.sha256"))?,
                contents
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn observer_classifies_accessibility_denial_without_marking_connected() {
        let connected = Arc::new(AtomicBool::new(false));
        let denied = Arc::new(AtomicBool::new(false));
        let line = format!("[2026-12-05] {MAC_ACCESSIBILITY_DENIED}\n");
        observe(
            line.as_bytes(),
            connected.clone(),
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicU64::new(0)),
            Instant::now(),
            denied.clone(),
            Arc::new(Notify::new()),
            None,
            Uuid::new_v4(),
            true,
            "own".into(),
            "peer".into(),
        )
        .await;
        assert!(denied.load(Ordering::Acquire));
        assert!(!connected.load(Ordering::Acquire));
    }

    #[test]
    fn only_the_patched_package_can_host() {
        let mut candidate = Offer {
            instance: Uuid::new_v4(),
            certificate: "a".repeat(64),
            can_host: false,
        };
        let mut receiver = candidate.clone();
        assert!(host_for_target(&candidate, &receiver, false).is_err());
        candidate.can_host = true;
        assert_eq!(host_for_target(&candidate, &receiver, false), Ok(true));
        assert_eq!(host_for_target(&receiver, &candidate, true), Ok(false));
        assert!(host_for_target(&candidate, &receiver, true).is_err());
        assert_eq!(host_for_target(&candidate, &candidate, true), Ok(false));
        assert_eq!(host_for_target(&candidate, &candidate, false), Ok(true));
        receiver.certificate = "invalid".into();
        assert!(host_for_target(&candidate, &receiver, false).is_err());
    }

    #[tokio::test]
    async fn only_real_connection_events_enable_readiness() {
        use tokio::io::AsyncWriteExt;
        let (reader, mut writer) = tokio::io::duplex(4096);
        let connected = Arc::new(AtomicBool::new(false));
        let watch = tokio::spawn(observe(
            reader,
            connected.clone(),
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicU64::new(0)),
            Instant::now(),
            Arc::new(AtomicBool::new(false)),
            Arc::new(Notify::new()),
            None,
            Uuid::new_v4(),
            false,
            "own".into(),
            "peer".into(),
        ));
        writer
            .write_all(b"[now] INFO: started client\n")
            .await
            .unwrap();
        tokio::task::yield_now().await;
        assert!(!connected.load(Ordering::Acquire));
        writer
            .write_all(b"[now] DEBUG: connected to server\n")
            .await
            .unwrap();
        for _ in 0..20 {
            if connected.load(Ordering::Acquire) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(connected.load(Ordering::Acquire));
        writer
            .write_all(b"[now] DEBUG: disconnected from server\n")
            .await
            .unwrap();
        drop(writer);
        watch.await.unwrap();
        assert!(!connected.load(Ordering::Acquire));
    }

    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "requires the patched Windows runtime and an interactive desktop"]
    async fn bundled_host_listens_on_deskflow_port() {
        let sharing = Sharing::new(
            std::env::temp_dir().join(format!("screenswitch-host-smoke-{}", Uuid::new_v4())),
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/deskflow"),
        );
        let mut peer = sharing.offer().await.unwrap();
        assert!(peer.can_host);
        peer.instance = Uuid::new_v4();
        peer.certificate = "a".repeat(64);
        let local = Uuid::new_v4();
        let remote = Uuid::new_v4();
        sharing
            .prepare(
                local,
                remote,
                std::net::Ipv4Addr::LOCALHOST.into(),
                peer,
                EngineRole::Host {
                    shortcut: None,
                    macos_key_map: None,
                    reverse_mac_wheel: false,
                },
                Uuid::new_v4(),
            )
            .await
            .unwrap();
        let listening = tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                if tokio::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, PORT))
                    .await
                    .is_ok()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await;
        sharing.stop().await;
        assert!(
            listening.is_ok(),
            "patched Deskflow did not start the server"
        );
    }

    #[cfg(any(target_os = "macos", windows))]
    #[tokio::test]
    #[ignore = "requires a prepared engine and granted OS accessibility permissions"]
    async fn bundled_engines_connect_and_acknowledge_a_local_route() {
        use std::net::{IpAddr, Ipv4Addr};
        let resources = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/deskflow");
        let root = std::env::temp_dir().join(format!("screenswitch-tls-smoke-{}", Uuid::new_v4()));
        let server = Sharing::new(root.join("server"), resources.clone());
        let client = Sharing::new(root.join("client"), resources);
        let server_id = Uuid::new_v4();
        let client_id = Uuid::new_v4();
        let address: IpAddr = Ipv4Addr::LOCALHOST.into();
        let transition = Uuid::new_v4();
        let result: Result<()> = async {
            server
                .prepare(
                    server_id,
                    client_id,
                    address,
                    client.offer().await?,
                    EngineRole::Host {
                        shortcut: None,
                        macos_key_map: None,
                        reverse_mac_wheel: false,
                    },
                    transition,
                )
                .await?;
            client
                .prepare(
                    client_id,
                    server_id,
                    address,
                    server.offer().await?,
                    EngineRole::Receiver {
                        reverse_scroll: false,
                    },
                    transition,
                )
                .await?;
            tokio::try_join!(
                server.wait_connected(transition),
                client.wait_connected(transition)
            )?;
            // Exercise the patched route/ack without detaching the real cursor.
            server.route(transition, server_id).await
        }
        .await;
        client.stop().await;
        server.stop().await;
        result.unwrap();
    }

    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "requires a prepared Windows Deskflow resource; starts an isolated loopback client"]
    async fn bundled_client_starts_without_trusting_global_deskflow() {
        let root = std::env::temp_dir().join(format!("screenswitch-smoke-{}", Uuid::new_v4()));
        let sharing = Sharing::new(
            root,
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/deskflow"),
        );
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, PORT))
            .await
            .unwrap();
        let mut fake_host = sharing.offer().await.unwrap();
        fake_host.can_host = true;
        fake_host.instance = Uuid::new_v4();
        fake_host.certificate = "a".repeat(64);
        let transition = Uuid::new_v4();
        sharing
            .prepare(
                Uuid::new_v4(),
                Uuid::new_v4(),
                std::net::Ipv4Addr::LOCALHOST.into(),
                fake_host,
                EngineRole::Receiver {
                    reverse_scroll: false,
                },
                transition,
            )
            .await
            .unwrap();
        // Read a TLS ClientHello, never act as a Deskflow/keyboard peer.
        let (mut stream, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
            .await
            .unwrap()
            .unwrap();
        use tokio::io::AsyncReadExt;
        let content_type = tokio::time::timeout(Duration::from_secs(2), stream.read_u8())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(content_type, 22);
        assert!(!sharing
            .engine
            .lock()
            .await
            .as_ref()
            .unwrap()
            .connected
            .load(Ordering::Acquire));
        sharing.stop().await;
    }

    #[test]
    fn maps_shortcuts_to_platform_deskflow_keystrokes() {
        assert_eq!(
            deskflow_keystroke("Ctrl+Shift+ArrowRight", "win32").as_deref(),
            Some("Control+Shift+Right")
        );
        assert_eq!(
            deskflow_keystroke("Ctrl+Shift+ArrowRight", "darwin").as_deref(),
            Some("Control+Shift+Right")
        );
        assert_eq!(
            deskflow_keystroke("Cmd+Alt+KeyS", "darwin").as_deref(),
            Some("Alt+Super+s")
        );
        assert_eq!(
            deskflow_keystroke("Cmd+Alt+KeyS", "win32").as_deref(),
            Some("Alt+Super+s")
        );
        assert_eq!(
            deskflow_keystroke("Cmd+Shift+A", "darwin").as_deref(),
            Some("Shift+Alt+a")
        );
        assert_eq!(
            deskflow_keystroke("Cmd+Shift+A", "win32").as_deref(),
            Some("Shift+Super+a")
        );
        assert_eq!(deskflow_keystroke("F12", "win32").as_deref(), Some("F12"));
        assert_eq!(deskflow_keystroke("A", "win32"), None);
        assert_eq!(deskflow_keystroke("", "win32"), None);

        let server = render_server("ss-local", Some("Control+Shift+Right"));
        assert!(server.contains("keystroke(Control+Alt+Shift+F12) = switchToScreen(ss-local)"));
        assert!(server.contains("keystroke(Control+Shift+Right) = switchToScreen(ss-local)"));
    }

    #[tokio::test]
    async fn host_observer_detects_passive_disconnects_and_hotkey_reclaim() {
        use tokio::io::AsyncWriteExt;
        let (reader, mut writer) = tokio::io::duplex(4096);
        let connected = Arc::new(AtomicBool::new(false));
        let reclaim = Arc::new(Notify::new());
        let watch = tokio::spawn(observe(
            reader,
            connected.clone(),
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicU64::new(0)),
            Instant::now(),
            Arc::new(AtomicBool::new(false)),
            reclaim.clone(),
            None,
            Uuid::new_v4(),
            true,
            "ss-local".into(),
            "ss-peer".into(),
        ));
        writer
            .write_all(b"[now] DEBUG: client \"ss-peer\" has connected\n")
            .await
            .unwrap();
        for _ in 0..20 {
            if connected.load(Ordering::Acquire) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(connected.load(Ordering::Acquire));

        let reclaimed = reclaim.notified();
        writer
            .write_all(b"[now] INFO: switch from \"ss-peer\" to \"ss-local\" at 960,540\n")
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(1), reclaimed)
            .await
            .expect("host hotkey reclaim must notify");

        writer
            .write_all(b"[now] DEBUG: client \"ss-peer\" has disconnected\n")
            .await
            .unwrap();
        drop(writer);
        watch.await.unwrap();
        assert!(!connected.load(Ordering::Acquire));
    }
}
