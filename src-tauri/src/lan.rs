//! Opt-in IPv4 LAN discovery and signed UI notifications. Network packets never
//! execute DDC commands; each host explicitly pins its peer and port mapping.
use crate::{
    commands::{self, AppState, Side},
    ddc::{InputProtocol, InputStatus},
    device::DeviceIdentity,
    model::Config,
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager};
use tokio::{net::UdpSocket, sync::OnceCell, time::Instant};
use uuid::Uuid;

const SERVICE: &str = "screenswitch-lan-v1";
const PORT: u16 = 48219;
const BROADCAST: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::BROADCAST, PORT);
const MAX_PACKET: usize = 1536;
const FRESH_MS: u64 = 15_000;
const READY_TIMEOUT: Duration = Duration::from_millis(280);
const DISCOVERABLE_FOR: Duration = Duration::from_secs(120);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LanDevice {
    pub id: Uuid,
    pub name: String,
    pub public_key: String,
}

impl LanDevice {
    pub fn fingerprint(&self) -> Option<String> {
        let decoded: [u8; 32] = hex::decode(&self.public_key).ok()?.try_into().ok()?;
        let fingerprint = hex::encode(Sha256::digest(decoded));
        Some(fingerprint[..20].to_owned())
    }

    fn valid(&self) -> bool {
        !self.id.is_nil()
            && !self.name.trim().is_empty()
            && self.name.chars().count() <= 64
            && !self.name.chars().any(char::is_control)
            && self.fingerprint().is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ports {
    protocol: InputProtocol,
    local: u16,
    peer: u16,
}

impl Ports {
    fn from_config(config: &Config) -> Option<Self> {
        let local = config.local_input?;
        let peer = config.peer_input?;
        (local != peer).then_some(Self {
            protocol: config.input_protocol(),
            local,
            peer,
        })
    }

    fn reciprocal(&self, other: &Self) -> bool {
        InputStatus::new(other.protocol, other.local).value_for(self.protocol) == Some(self.peer)
            && InputStatus::new(other.protocol, other.peer).value_for(self.protocol)
                == Some(self.local)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerBinding {
    pub peer: LanDevice,
    display_id: String,
    ports: Ports,
}

impl PeerBinding {
    pub fn new(peer: LanDevice, config: &Config) -> Option<Self> {
        Some(Self {
            peer,
            display_id: config.display_id.clone(),
            ports: Ports::from_config(config)?,
        })
    }

    pub fn matches(&self, config: &Config) -> bool {
        self.display_id == config.display_id
            && Ports::from_config(config).as_ref() == Some(&self.ports)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
struct Header {
    service: String,
    #[serde(flatten)]
    packet: Packet,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Packet {
    Discover { nonce: Uuid },
    Device { nonce: Uuid, device: LanDevice },
    Notice { notice: Notice, signature: String },
}

fn packet_bytes(packet: Packet) -> serde_json::Result<Vec<u8>> {
    serde_json::to_vec(&Header {
        service: SERVICE.to_owned(),
        packet,
    })
}

fn read_packet(bytes: &[u8]) -> Option<Packet> {
    if bytes.len() > MAX_PACKET {
        return None;
    }
    let header: Header = serde_json::from_slice(bytes).ok()?;
    (header.service == SERVICE).then_some(header.packet)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Probe,
    Ready,
    Preview,
    Cancel,
    Applied,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Notice {
    from: Uuid,
    to: Uuid,
    pub transition: Uuid,
    sent_ms: u64,
    pub phase: Phase,
    pub side: Side,
    ports: Ports,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

impl Notice {
    fn signed_bytes(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&(SERVICE, self))?)
    }

    fn verify(&self, local: Uuid, binding: &PeerBinding, signature: &str, now: u64) -> Result<()> {
        ensure!(
            self.to == local && self.from == binding.peer.id && self.from != self.to,
            "unbound peer"
        );
        ensure!(self.sent_ms.abs_diff(now) <= FRESH_MS, "expired notice");
        ensure!(
            binding.ports.reciprocal(&self.ports),
            "inconsistent input mapping"
        );
        ensure!(
            !matches!(self.phase, Phase::Preview | Phase::Cancel) || self.side == Side::Local,
            "invalid phase"
        );
        DeviceIdentity::verify(
            &self.from.to_string(),
            &binding.peer.public_key,
            &self.signed_bytes()?,
            signature,
        )
    }
}

#[derive(Default)]
struct ReplayGuard {
    sender: Option<Uuid>,
    latest_ms: u64,
    phases: BTreeMap<Uuid, (u64, Phase)>,
}

impl ReplayGuard {
    fn accept(&mut self, notice: &Notice, now: u64) -> bool {
        if self.sender != Some(notice.from) {
            self.sender = Some(notice.from);
            self.latest_ms = 0;
            self.phases.clear();
        }
        self.phases
            .retain(|_, (time, _)| time.abs_diff(now) <= FRESH_MS);
        if (notice.sent_ms < self.latest_ms && self.latest_ms.abs_diff(now) <= FRESH_MS)
            || self
                .phases
                .get(&notice.transition)
                .is_some_and(|(_, phase)| {
                    matches!(phase, Phase::Cancel | Phase::Applied) || notice.phase <= *phase
                })
            || (self.phases.len() >= 128 && !self.phases.contains_key(&notice.transition))
        {
            return false;
        }
        self.latest_ms = notice.sent_ms;
        self.phases
            .insert(notice.transition, (notice.sent_ms, notice.phase));
        true
    }
}

pub struct Lan {
    identity: DeviceIdentity,
    device: LanDevice,
    listener: OnceCell<()>,
    advertise_until: Mutex<Option<Instant>>,
    scanned: Mutex<(Option<Instant>, BTreeMap<Uuid, LanDevice>)>,
    replay: Mutex<ReplayGuard>,
}

impl Lan {
    pub fn new(identity: DeviceIdentity) -> Result<Self> {
        let name = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .ok();
        #[cfg(unix)]
        let name = name.or_else(|| {
            let result = std::process::Command::new("/bin/hostname").output().ok()?;
            result
                .status
                .success()
                .then(|| String::from_utf8_lossy(&result.stdout).into_owned())
        });
        let name: String = name
            .as_deref()
            .unwrap_or("ScreenSwitch")
            .trim()
            .chars()
            .filter(|ch| !ch.is_control())
            .take(64)
            .collect();
        let device = LanDevice {
            id: Uuid::parse_str(&identity.device_id).context("invalid device identity")?,
            name: if name.is_empty() {
                "ScreenSwitch".into()
            } else {
                name
            },
            public_key: identity.public_key_hex(),
        };
        Ok(Self {
            identity,
            device,
            listener: OnceCell::new(),
            advertise_until: Mutex::new(None),
            scanned: Mutex::new((None, BTreeMap::new())),
            replay: Mutex::default(),
        })
    }

    pub fn local(&self) -> &LanDevice {
        &self.device
    }

    pub async fn start(&self, app: &AppHandle) -> Result<()> {
        self.listener
            .get_or_try_init(|| async {
                let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, PORT))
                    .await
                    .context("无法启用局域网设备监听 / Could not start LAN listener")?;
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    receive(app, socket).await;
                });
                Ok(())
            })
            .await
            .map(|_| ())
    }

    pub async fn scan(&self) -> Result<Vec<LanDevice>> {
        *self.advertise_until.lock().unwrap() = Some(Instant::now() + DISCOVERABLE_FOR);
        let socket = broadcast_socket().await?;
        let nonce = Uuid::new_v4();
        let query = packet_bytes(Packet::Discover { nonce })?;
        socket.send_to(&query, BROADCAST).await?;
        let start = Instant::now();
        let deadline = start + Duration::from_millis(950);
        let mut retry = Some(start + Duration::from_millis(250));
        let mut devices = BTreeMap::new();
        let mut bytes = [0; MAX_PACKET + 1];
        while devices.len() < 64 {
            match tokio::time::timeout_at(retry.unwrap_or(deadline), socket.recv_from(&mut bytes))
                .await
            {
                Ok(Ok((size, _))) => {
                    if let Some(Packet::Device {
                        nonce: reply,
                        device,
                    }) = read_packet(&bytes[..size])
                    {
                        if reply == nonce && device.id != self.device.id && device.valid() {
                            devices.insert(device.id, device);
                        }
                    }
                }
                Ok(Err(error)) => return Err(error.into()),
                Err(_) if retry.take().is_some() => {
                    socket.send_to(&query, BROADCAST).await?;
                }
                Err(_) => break,
            }
        }
        let results = devices.values().cloned().collect();
        *self.scanned.lock().unwrap() = (Some(Instant::now() + DISCOVERABLE_FOR), devices);
        Ok(results)
    }

    pub fn select_peer(&self, id: Uuid, fingerprint: &str) -> Result<LanDevice> {
        let scanned = self.scanned.lock().unwrap();
        ensure!(
            scanned.0.is_some_and(|until| Instant::now() < until),
            "请重新扫描 / Scan for devices again"
        );
        let device = scanned
            .1
            .get(&id)
            .context("找不到该设备 / Device not found")?;
        let entered = fingerprint.trim().to_ascii_lowercase();
        ensure!(
            device.fingerprint().as_deref() == Some(entered.as_str()),
            "对端设备识别码不匹配 / Peer verification code does not match"
        );
        Ok(device.clone())
    }

    fn signed_notice(
        &self,
        binding: &PeerBinding,
        transition: Uuid,
        phase: Phase,
        side: Side,
    ) -> Result<Vec<u8>> {
        let notice = Notice {
            from: self.device.id,
            to: binding.peer.id,
            transition,
            sent_ms: now_ms(),
            phase,
            side,
            ports: binding.ports.clone(),
        };
        let signature = self.identity.sign_hex(&notice.signed_bytes()?);
        Ok(packet_bytes(Packet::Notice { notice, signature })?)
    }

    pub async fn ready_peer(
        &self,
        binding: &PeerBinding,
        transition: Uuid,
        side: Side,
    ) -> Option<SocketAddr> {
        let socket = broadcast_socket().await.ok()?;
        self.await_ready(&socket, BROADCAST.into(), binding, transition, side)
            .await
    }

    async fn await_ready(
        &self,
        socket: &UdpSocket,
        destination: SocketAddr,
        binding: &PeerBinding,
        transition: Uuid,
        side: Side,
    ) -> Option<SocketAddr> {
        let probe = self
            .signed_notice(binding, transition, Phase::Probe, side)
            .ok()?;
        socket.send_to(&probe, destination).await.ok()?;
        let start = Instant::now();
        let deadline = start + READY_TIMEOUT;
        let mut retry = Some(start + Duration::from_millis(90));
        let mut bytes = [0; MAX_PACKET + 1];
        loop {
            match tokio::time::timeout_at(retry.unwrap_or(deadline), socket.recv_from(&mut bytes))
                .await
            {
                Ok(Ok((size, address))) => {
                    if let Some(Packet::Notice { notice, signature }) = read_packet(&bytes[..size])
                    {
                        if notice.phase == Phase::Ready
                            && notice.transition == transition
                            && notice.side == side
                            && notice
                                .verify(self.device.id, binding, &signature, now_ms())
                                .is_ok()
                        {
                            return Some(address);
                        }
                    }
                }
                Err(_) if retry.take().is_some() => {
                    socket.send_to(&probe, destination).await.ok()?;
                }
                _ => return None,
            }
        }
    }

    pub fn accept_ui_notice(&self, notice: &Notice) -> bool {
        let now = now_ms();
        notice.sent_ms.abs_diff(now) <= FRESH_MS && self.replay.lock().unwrap().accept(notice, now)
    }

    pub async fn notify(
        &self,
        binding: &PeerBinding,
        destination: SocketAddr,
        transition: Uuid,
        phase: Phase,
        side: Side,
    ) -> bool {
        let Ok(bytes) = self.signed_notice(binding, transition, phase, side) else {
            return false;
        };
        let Ok(socket) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await else {
            return false;
        };
        if socket.send_to(&bytes, destination).await.is_err() {
            return false;
        }
        // Duplicate the same signed datagram, not the transition. Receivers
        // reject duplicate and out-of-order notices.
        tauri::async_runtime::spawn(async move {
            for _ in 0..2 {
                tokio::time::sleep(Duration::from_millis(65)).await;
                let _ = socket.send_to(&bytes, destination).await;
            }
        });
        true
    }
}

async fn broadcast_socket() -> Result<UdpSocket> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
    socket.set_broadcast(true)?;
    Ok(socket)
}

async fn receive(app: AppHandle, socket: UdpSocket) {
    let mut bytes = [0; MAX_PACKET + 1];
    loop {
        let (size, address) = match socket.recv_from(&mut bytes).await {
            Ok(value) => value,
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let Some(packet) = read_packet(&bytes[..size]) else {
            continue;
        };
        let state = app.state::<AppState>();
        let lan = &state.lan;
        match packet {
            Packet::Discover { nonce } => {
                let discoverable = lan
                    .advertise_until
                    .lock()
                    .unwrap()
                    .is_some_and(|until| Instant::now() < until);
                if discoverable {
                    if let Ok(reply) = packet_bytes(Packet::Device {
                        nonce,
                        device: lan.device.clone(),
                    }) {
                        let _ = socket.send_to(&reply, address).await;
                    }
                }
            }
            Packet::Notice { notice, signature } => {
                let binding = {
                    let store = state.store.lock().await;
                    store
                        .value
                        .peer_binding
                        .clone()
                        .filter(|binding| binding.matches(&store.value.config))
                };
                let Some(binding) = binding else {
                    continue;
                };
                if notice
                    .verify(lan.device.id, &binding, &signature, now_ms())
                    .is_err()
                {
                    continue;
                }
                match notice.phase {
                    // No DDC lock here: both machines may be waiting for a reply.
                    Phase::Probe => {
                        if let Ok(ready) = lan.signed_notice(
                            &binding,
                            notice.transition,
                            Phase::Ready,
                            notice.side,
                        ) {
                            let _ = socket.send_to(&ready, address).await;
                        }
                    }
                    Phase::Ready => {} // Replies go to the probing socket instead.
                    _ => {
                        let app = app.clone();
                        tauri::async_runtime::spawn(async move {
                            commands::receive_lan_notice(
                                &app,
                                &app.state::<AppState>(),
                                binding,
                                notice,
                            )
                            .await;
                        });
                    }
                }
            }
            Packet::Device { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ddc::ProtocolChoice;

    fn device() -> Lan {
        let path = std::env::temp_dir().join(format!("screenswitch-lan-{}.json", Uuid::new_v4()));
        let identity = DeviceIdentity::load_or_create(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        Lan::new(identity).unwrap()
    }

    fn config(display: &str, protocol: ProtocolChoice, local: u16, peer: u16) -> Config {
        Config {
            display_id: display.into(),
            ddc_protocol: protocol,
            local_input: Some(local),
            peer_input: Some(peer),
            ..Config::default()
        }
    }

    fn pair() -> (Lan, Lan, PeerBinding, PeerBinding) {
        let a = device();
        let b = device();
        let left = config("mac-monitor", ProtocolChoice::InputAlt, 208, 144);
        let right = config("win-monitor", ProtocolChoice::Standard, 17, 15);
        let a_binding = PeerBinding::new(b.local().clone(), &left).unwrap();
        let b_binding = PeerBinding::new(a.local().clone(), &right).unwrap();
        (a, b, a_binding, b_binding)
    }

    #[test]
    fn binding_tracks_only_the_saved_display_and_ordered_ports() {
        let (_, _, binding, reciprocal) = pair();
        let mut config = config("mac-monitor", ProtocolChoice::InputAlt, 208, 144);
        assert!(binding.ports.reciprocal(&reciprocal.ports));
        config.local_input_label = Some("Mac".into());
        assert!(binding.matches(&config));
        config.local_input = Some(209);
        assert!(!binding.matches(&config));
        config.local_input = Some(208);
        config.ddc_protocol = ProtocolChoice::Standard;
        assert!(!binding.matches(&config));
        config.ddc_protocol = ProtocolChoice::InputAlt;
        config.display_id = "other-monitor".into();
        assert!(!binding.matches(&config));
    }

    #[test]
    fn custom_ports_match_only_when_same_protocol_has_reversed_codes() {
        let local = Ports {
            protocol: InputProtocol::Standard,
            local: 23,
            peer: 24,
        };
        let reversed = Ports {
            local: 24,
            peer: 23,
            ..local
        };
        let unknown = Ports {
            protocol: InputProtocol::InputAlt,
            ..reversed
        };
        assert!(local.reciprocal(&reversed));
        assert!(!local.reciprocal(&local));
        assert!(!local.reciprocal(&unknown));
    }

    #[test]
    fn notices_must_be_signed_for_the_bound_device_and_mapping() {
        let (a, b, a_binding, b_binding) = pair();
        let transition = Uuid::new_v4();
        let packet = a
            .signed_notice(&a_binding, transition, Phase::Applied, Side::Local)
            .unwrap();
        let Packet::Notice { notice, signature } = read_packet(&packet).unwrap() else {
            panic!("missing notice")
        };
        let now = notice.sent_ms;
        assert!(notice
            .verify(b.local().id, &b_binding, &signature, now)
            .is_ok());
        assert!(notice
            .verify(Uuid::new_v4(), &b_binding, &signature, now)
            .is_err());
        assert!(notice
            .verify(b.local().id, &b_binding, &signature, now + FRESH_MS + 1)
            .is_err());
        let mut wrong_key = b_binding.clone();
        wrong_key.peer.public_key = b.local().public_key.clone();
        assert!(notice
            .verify(b.local().id, &wrong_key, &signature, now)
            .is_err());
        let mut wrong_mapping = b_binding;
        wrong_mapping.ports.peer = 16;
        assert!(notice
            .verify(b.local().id, &wrong_mapping, &signature, now)
            .is_err());
    }

    #[test]
    fn notices_are_deduplicated_and_cannot_reopen_finished_transitions() {
        let (a, b, binding, _) = pair();
        let now = now_ms();
        let preview = Notice {
            from: a.local().id,
            to: b.local().id,
            transition: Uuid::new_v4(),
            sent_ms: now,
            phase: Phase::Preview,
            side: Side::Local,
            ports: binding.ports,
        };
        let applied = Notice {
            phase: Phase::Applied,
            ..preview.clone()
        };
        let next = Notice {
            transition: Uuid::new_v4(),
            ..preview.clone()
        };
        let applied_next = Notice {
            phase: Phase::Applied,
            ..next.clone()
        };
        let mut guard = ReplayGuard::default();
        assert!(guard.accept(&preview, now));
        assert!(!guard.accept(&preview, now));
        assert!(guard.accept(&applied, now));
        assert!(guard.accept(&next, now)); // another switch in the same millisecond
        assert!(!guard.accept(&applied, now));
        assert!(guard.accept(&applied_next, now));
        assert!(!guard.accept(&next, now));
    }

    #[tokio::test]
    async fn handshake_requires_a_reply_for_this_switch_from_the_mapped_peer() {
        let (a, b, a_binding, b_binding) = pair();
        let client = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let server = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let address = server.local_addr().unwrap();
        let transition = Uuid::new_v4();
        let side = Side::Peer;
        let reply = async {
            let mut bytes = [0; MAX_PACKET + 1];
            let (size, from) = server.recv_from(&mut bytes).await.unwrap();
            let Packet::Notice { notice, signature } = read_packet(&bytes[..size]).unwrap() else {
                panic!("missing probe")
            };
            assert_eq!(notice.phase, Phase::Probe);
            assert_eq!(notice.transition, transition);
            notice
                .verify(b.local().id, &b_binding, &signature, now_ms())
                .unwrap();
            let stale = b
                .signed_notice(&b_binding, Uuid::new_v4(), Phase::Ready, side)
                .unwrap();
            server.send_to(&stale, from).await.unwrap();
            let incorrect = PeerBinding {
                ports: Ports {
                    peer: 16,
                    ..b_binding.ports
                },
                ..b_binding.clone()
            };
            let wrong_ports = b
                .signed_notice(&incorrect, transition, Phase::Ready, side)
                .unwrap();
            server.send_to(&wrong_ports, from).await.unwrap();
        };
        let (ready, _) = tokio::join!(
            a.await_ready(&client, address, &a_binding, transition, side),
            reply
        );
        assert_eq!(ready, None);

        let transition = Uuid::new_v4();
        let reply = async {
            let mut bytes = [0; MAX_PACKET + 1];
            loop {
                let (size, from) = server.recv_from(&mut bytes).await.unwrap();
                let Some(Packet::Notice { notice, .. }) = read_packet(&bytes[..size]) else {
                    continue;
                };
                if notice.transition == transition {
                    let bytes = b
                        .signed_notice(&b_binding, transition, Phase::Ready, side)
                        .unwrap();
                    server.send_to(&bytes, from).await.unwrap();
                    break;
                }
            }
        };
        let (ready, _) = tokio::time::timeout(Duration::from_secs(2), async {
            tokio::join!(
                a.await_ready(&client, address, &a_binding, transition, side),
                reply
            )
        })
        .await
        .unwrap();
        assert_eq!(ready, Some(address));
    }
}
