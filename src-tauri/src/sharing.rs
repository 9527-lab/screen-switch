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
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, BufReader},
    process::{Child, Command},
    sync::{Mutex, OnceCell},
};
use uuid::Uuid;

const PORT: u16 = 48220;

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

/// The initiator is preferred for a new session; retain the physical host of
/// an established session when switching from either side of the monitor.
pub fn is_host(local: &Offer, peer: &Offer, prefer_local: bool) -> Result<bool, &'static str> {
    if !local.valid() || !peer.valid() || (!local.can_host && !peer.can_host) {
        return Err("shareUnsupportedPair");
    }
    Ok(local.can_host && (prefer_local || !peer.can_host))
}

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

struct Engine {
    peer: Peer,
    child: Child,
    #[cfg(windows)]
    _job: std::os::windows::io::OwnedHandle,
    connected: Arc<AtomicBool>,
    controls: PathBuf,
    local_is_host: bool,
}

pub struct Sharing {
    directory: PathBuf,
    resources: PathBuf,
    identity: OnceCell<Identity>,
    engine: Mutex<Option<Engine>>,
}

impl Sharing {
    pub fn new(directory: PathBuf, resources: PathBuf) -> Self {
        Self {
            directory,
            resources,
            identity: OnceCell::new(),
            engine: Mutex::new(None),
        }
    }

    fn manifest(&self) -> Result<Manifest> {
        Ok(serde_json::from_slice(&fs::read(
            self.resources.join("manifest.json"),
        )?)?)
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

    pub async fn active_host(&self, peer: Uuid, local: Uuid) -> Option<Uuid> {
        let mut running = self.engine.lock().await;
        let engine = running.as_mut()?;
        (engine.peer.id == peer
            && engine.connected.load(Ordering::Acquire)
            && engine.child.try_wait().ok()?.is_none())
        .then_some(if engine.local_is_host { local } else { peer })
    }

    pub async fn stop_if_idle(&self, access: &Mutex<()>) {
        if let Ok(_guard) = access.try_lock() {
            self.stop().await;
        }
    }

    pub async fn stop(&self) {
        if let Some(mut engine) = self.engine.lock().await.take() {
            let _ = engine.child.kill().await;
            let _ = tokio::fs::remove_file(engine.controls.join("certificate.pem")).await;
            tracing::info!(target: "screenswitch", event = "input_engine_stopped");
        }
    }

    pub async fn prepare(
        &self,
        local: Uuid,
        peer_id: Uuid,
        address: IpAddr,
        offer: Offer,
        local_is_host: bool,
        transition: Uuid,
    ) -> Result<()> {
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
                && engine.local_is_host == local_is_host
                && engine.child.try_wait()?.is_none()
            {
                return Ok(());
            }
            let _ = engine.child.kill().await;
        }
        *running = None;
        let executable = self.unpack().await?;
        let base = self.directory.join("session");
        let settings = base.join("Deskflow.conf");
        let tls = base.join("tls");
        let server = base.join("server.conf");
        if cfg!(windows) {
            let portable = executable
                .parent()
                .context("invalid executable")?
                .join("settings");
            fs::create_dir_all(&portable)?;
            fs::write(portable.join("Deskflow.conf"), "[core]\n")?;
        }
        fs::create_dir_all(&tls)?;
        let cert = base.join("certificate.pem");
        write_secret(&cert, &identity.pem)?;
        for name in ["trusted-servers", "trusted-clients"] {
            fs::write(
                tls.join(name),
                format!("v2:sha256:{}\n", peer.offer.certificate),
            )?;
        }
        let own = screen(local);
        let remote = screen(peer_id);
        if local_is_host {
            fs::write(
                &server,
                format!(
                    "section: options\n    clipboardSharing = false\n    keystroke(Control+Alt+Shift+F12) = switchToScreen({own})\nend\n"
                ),
            )?;
        }
        let _ = fs::remove_file(base.join("route"));
        let _ = fs::remove_file(base.join("route-result"));
        fs::write(
            &settings,
            crate::deskflow::render_qsettings(&[
                ("core/computerName", &own),
                ("core/port", &PORT.to_string()),
                ("client/remoteHost", &address.to_string()),
                ("client/languageSync", "false"),
                // Deskflow 1.27 reads screen names from these INI groups.
                ("computer_local/name", &own),
                ("computer_peer/name", &remote),
                ("log/level", "Debug"),
                ("security/tlsEnabled", "true"),
                ("security/checkPeerFingerprints", "true"),
                ("security/certificate", &qt_path(&cert)?),
                ("server/externalConfig", "true"),
                ("server/externalConfigFile", &qt_path(&server)?),
                ("server/enableClipboard", "false"),
                ("server/disableLockToComputer", "true"),
            ]),
        )?;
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
        if cfg!(windows) {
            #[cfg(windows)]
            command.creation_flags(0x08000000);
        }
        // Allow two isolated cores on the same machine only for tests.
        #[cfg(test)]
        command.arg("--new-instance");
        let mut child = command
            .spawn()
            .context("could not start packaged Deskflow")?;
        #[cfg(windows)]
        let job = own_child(&child)?;
        let connected = Arc::new(AtomicBool::new(false));
        for stream in [
            child
                .stdout
                .take()
                .map(|s| Box::new(s) as Box<dyn AsyncRead + Unpin + Send>),
            child.stderr.take().map(|s| Box::new(s) as _),
        ]
        .into_iter()
        .flatten()
        {
            tokio::spawn(observe(
                stream,
                Arc::clone(&connected),
                local_is_host,
                remote.clone(),
            ));
        }
        *running = Some(Engine {
            peer,
            child,
            #[cfg(windows)]
            _job: job,
            connected,
            controls: base,
            local_is_host,
        });
        tracing::info!(target: "screenswitch", event = "input_engine_started", %transition, host = local_is_host);
        Ok(())
    }

    pub async fn wait_connected(&self, transition: Uuid) -> Result<()> {
        for _ in 0..72 {
            {
                let mut running = self.engine.lock().await;
                let engine = running.as_mut().context("engine missing")?;
                ensure!(engine.child.try_wait()?.is_none(), "engine exited");
                if engine.connected.load(Ordering::Acquire) {
                    tracing::info!(target: "screenswitch", event = "input_engine_connected", %transition);
                    return Ok(());
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Err(anyhow!("connection timeout"))
    }

    pub async fn route(&self, transition: Uuid, target: Uuid) -> Result<()> {
        let mut running = self.engine.lock().await;
        let engine = running.as_mut().context("engine missing")?;
        ensure!(
            engine.local_is_host && engine.connected.load(Ordering::Acquire),
            "not a connected host"
        );
        // Use a different request identifier even on retry; an earlier ACK
        // cannot satisfy the next request. Only the private child reads this.
        let request = Uuid::new_v4().simple().to_string();
        let expected = format!("{request} {}", screen(target));
        let pending = engine.controls.join("route-new");
        fs::write(&pending, &expected)?;
        fs::rename(&pending, engine.controls.join("route"))?;
        for _ in 0..36 {
            ensure!(
                engine.child.try_wait()?.is_none() && engine.connected.load(Ordering::Acquire),
                "engine disconnected"
            );
            if fs::read_to_string(engine.controls.join("route-result")).is_ok_and(|v| v == expected)
            {
                tracing::info!(target: "screenswitch", event = "input_route_confirmed", %transition, %target);
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        Err(anyhow!("route not confirmed"))
    }

    async fn unpack(&self) -> Result<PathBuf> {
        let meta = self.manifest()?;
        ensure!(
            meta.binary
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_))),
            "invalid manifest path"
        );
        let archive = self.resources.join("runtime.tar.gz");
        let runtime = self.directory.join(format!(
            "runtime-{}",
            &hash(meta.archive_sha256.as_bytes())[..16]
        ));
        let executable = runtime.join(meta.binary);
        if fs::read(&executable).is_ok_and(|bytes| hash(&bytes) == meta.sha256) {
            return Ok(executable);
        }
        ensure!(
            hash(&tokio::fs::read(&archive).await?) == meta.archive_sha256,
            "engine archive checksum mismatch"
        );
        fs::create_dir_all(&runtime)?;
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
                .arg(runtime)
                .output()
                .await?
                .status
                .success(),
            "cannot extract engine"
        );
        ensure!(
            hash(&fs::read(&executable)?) == meta.sha256,
            "engine binary checksum mismatch"
        );
        Ok(executable)
    }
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

async fn observe(
    stream: impl AsyncRead + Unpin,
    connected: Arc<AtomicBool>,
    host: bool,
    peer: String,
) {
    let mut lines = BufReader::new(stream).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let line = line.trim_end();
        // Strict allowlist. The upstream debug stream is deliberately not saved.
        if (!host && line.ends_with("DEBUG: connected to server"))
            || (host && line.ends_with(&format!("DEBUG: client \"{peer}\" has connected")))
        {
            connected.store(true, Ordering::Release);
        } else if (!host && line.ends_with("DEBUG: disconnected from server"))
            || (host
                && (line.ends_with(&format!("disconnecting client \"{peer}\""))
                    || line.ends_with(&format!("forced disconnection of client \"{peer}\""))))
        {
            connected.store(false, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_patched_package_can_host() {
        let mut candidate = Offer {
            instance: Uuid::new_v4(),
            certificate: "a".repeat(64),
            can_host: false,
        };
        let receiver = candidate.clone();
        assert!(is_host(&candidate, &receiver, true).is_err());
        candidate.can_host = true;
        assert_eq!(is_host(&candidate, &receiver, true), Ok(true));
        assert_eq!(is_host(&receiver, &candidate, true), Ok(false));
        assert_eq!(is_host(&candidate, &candidate, true), Ok(true));
        assert_eq!(is_host(&candidate, &candidate, false), Ok(false));
        candidate.certificate.insert(0, '\n');
        assert!(is_host(&candidate, &receiver, true).is_err());
    }

    #[tokio::test]
    async fn only_real_connection_events_enable_readiness() {
        use tokio::io::AsyncWriteExt;
        let (reader, mut writer) = tokio::io::duplex(4096);
        let connected = Arc::new(AtomicBool::new(false));
        let watch = tokio::spawn(observe(reader, connected.clone(), false, "peer".into()));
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
                true,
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

    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "requires the patched Windows runtime and an interactive desktop"]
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
                    true,
                    transition,
                )
                .await?;
            client
                .prepare(
                    client_id,
                    server_id,
                    address,
                    server.offer().await?,
                    false,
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
                false,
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
}
