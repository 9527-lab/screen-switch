//! Opt-in IPv4 LAN discovery and signed UI notifications. Network packets never
//! execute DDC commands; each host explicitly pins its peer and port mapping.
mod pairing;

use crate::{
    commands::{self, AppState, Side},
    ddc::{InputProtocol, InputStatus},
    device::DeviceIdentity,
    model::Config,
};
use anyhow::{ensure, Context, Result};
pub use pairing::{Issue, Pending};
use pairing::{Message, Room, Step};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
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
const DISCOVERABLE_FOR: Duration = Duration::from_secs(5);
const BEACON_INTERVAL: Duration = Duration::from_secs(2);
const DEVICE_TTL: Duration = Duration::from_secs(8);
const TICK_INTERVAL: Duration = Duration::from_millis(400);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LanDevice {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub platform: String,
    pub public_key: String,
}

impl LanDevice {
    fn same_identity(&self, other: &Self) -> bool {
        self.id == other.id && self.public_key == other.public_key
    }

    fn valid(&self) -> bool {
        !self.id.is_nil()
            && !self.name.trim().is_empty()
            && self.name.chars().count() <= 64
            && !self.name.chars().any(char::is_control)
            && self.public_key.len() == 64
            && self.public_key.bytes().all(|byte| byte.is_ascii_hexdigit())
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_address: Option<SocketAddr>,
}

impl PeerBinding {
    pub fn new(peer: LanDevice, config: &Config) -> Option<Self> {
        Some(Self {
            peer,
            display_id: config.display_id.clone(),
            ports: Ports::from_config(config)?,
            last_address: None,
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
    Discover {
        nonce: Uuid,
        #[serde(default)]
        device: Option<LanDevice>,
    },
    Device {
        nonce: Uuid,
        device: LanDevice,
    },
    Notice {
        notice: Notice,
        signature: String,
    },
    Pair {
        message: Message,
        signature: String,
    },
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
    listener: OnceCell<std::sync::Arc<UdpSocket>>,
    discovery: Mutex<Discovery>,
    room: Mutex<Room>,
    replay: Mutex<ReplayGuard>,
}

fn account_name(keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        std::env::var(key)
            .ok()
            .filter(|name| !name.trim().is_empty())
    })
}

impl Lan {
    pub fn new(identity: DeviceIdentity) -> Result<Self> {
        #[cfg(windows)]
        let name = account_name(&["USERNAME", "COMPUTERNAME"]);
        #[cfg(not(windows))]
        let name = account_name(&["USER", "LOGNAME"])
            .or_else(|| {
                let result = std::process::Command::new("/usr/bin/id")
                    .arg("-un")
                    .output()
                    .ok()?;
                result
                    .status
                    .success()
                    .then(|| String::from_utf8_lossy(&result.stdout).into_owned())
            })
            .or_else(|| account_name(&["HOSTNAME"]));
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
            platform: crate::model::platform().to_owned(),
            public_key: identity.public_key_hex(),
        };
        Ok(Self {
            identity,
            device,
            listener: OnceCell::new(),
            discovery: Mutex::default(),
            room: Mutex::default(),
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
                socket.set_broadcast(true)?;
                let socket = std::sync::Arc::new(socket);
                let app = app.clone();
                let receiver = socket.clone();
                tauri::async_runtime::spawn(async move {
                    receive(app, receiver).await;
                });
                Ok(socket)
            })
            .await
            .map(|_| ())
    }

    pub fn panel(&self, visible: bool, binding: Option<&PeerBinding>) -> Panel {
        let now = Instant::now();
        let mut discovery = self.discovery.lock().unwrap();
        if visible {
            discovery.advertise_until = Some(now + DISCOVERABLE_FOR);
        }
        discovery.prune(now);
        let mut room = self.room.lock().unwrap();
        room.expire(now);
        Panel {
            devices: discovery
                .peers
                .values()
                .filter(|peer| !binding.is_some_and(|binding| binding.peer.id == peer.device.id))
                .map(|peer| peer.device.clone())
                .collect(),
            pending: room.pending(),
            issue: room.issue,
        }
    }

    pub fn begin(&self, id: Uuid, config: &Config) -> Result<()> {
        let now = Instant::now();
        let mut discovery = self.discovery.lock().unwrap();
        discovery.prune(now);
        let peer = discovery
            .peers
            .get(&id)
            .context("设备不在线 / Device is not available")?;
        self.room
            .lock()
            .unwrap()
            .begin(peer.device.clone(), peer.address, config, now)
    }

    pub fn confirm(&self, id: Uuid, config: &Config) -> Result<()> {
        self.room
            .lock()
            .unwrap()
            .confirm(id, config, Instant::now())
    }

    pub async fn cancel(&self, id: Option<Uuid>) {
        let cancelled = self.room.lock().unwrap().cancel(id, Instant::now());
        if let (Some((session, peer, address)), Some(socket)) = (cancelled, self.listener.get()) {
            let message = Message::new(
                session,
                self.device.clone(),
                peer,
                Step::Reject {
                    reason: Issue::Cancelled,
                },
            );
            self.send_pair(socket, message, address).await;
        }
    }

    async fn send_pair(&self, socket: &UdpSocket, message: Message, address: SocketAddr) {
        let signature = message.sign(&self.identity);
        send_packet(socket, Packet::Pair { message, signature }, address).await;
    }

    pub fn persist_pairing(&self, store: &mut crate::store::Store) -> bool {
        let now = Instant::now();
        let mut room = self.room.lock().unwrap();
        room.expire(now);
        let Some(binding) = room.binding_to_save().cloned() else {
            return false;
        };
        if store.value.peer_binding.is_some() || !binding.matches(&store.value.config) {
            room.save_failed();
            return false;
        }
        store.value.peer_binding = Some(binding);
        if store.save().is_err() {
            store.value.peer_binding = None;
            room.save_failed();
            return false;
        }
        room.saved(now);
        true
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
        let direct = self
            .discovery
            .lock()
            .unwrap()
            .peers
            .get(&binding.peer.id)
            .filter(|peer| binding.peer.same_identity(&peer.device))
            .map(|peer| peer.address);
        let broadcasts = tokio::task::spawn_blocking(broadcast_addresses)
            .await
            .unwrap_or_else(|_| vec![BROADCAST.into()]);
        let destinations = direct
            .into_iter()
            .chain(binding.last_address.filter(|saved| Some(*saved) != direct))
            .chain(broadcasts)
            .collect::<Vec<_>>();
        self.await_ready(&socket, &destinations, binding, transition, side)
            .await
    }

    async fn await_ready(
        &self,
        socket: &UdpSocket,
        destinations: &[SocketAddr],
        binding: &PeerBinding,
        transition: Uuid,
        side: Side,
    ) -> Option<SocketAddr> {
        let probe = self
            .signed_notice(binding, transition, Phase::Probe, side)
            .ok()?;
        if !send_probe(socket, &probe, destinations).await {
            return None;
        }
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
                    if !send_probe(socket, &probe, destinations).await {
                        return None;
                    }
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

async fn send_packet(socket: &UdpSocket, packet: Packet, address: SocketAddr) {
    if let Ok(bytes) = packet_bytes(packet) {
        let _ = socket.send_to(&bytes, address).await;
    }
}

async fn send_probe(socket: &UdpSocket, probe: &[u8], destinations: &[SocketAddr]) -> bool {
    let mut sent = false;
    for address in destinations {
        sent |= socket.send_to(probe, address).await.is_ok();
    }
    sent
}

fn broadcast_addresses() -> Vec<SocketAddr> {
    let mut addresses = BTreeSet::from([BROADCAST]);
    for interface in if_addrs::get_if_addrs().unwrap_or_default() {
        if let if_addrs::IfAddr::V4(ip) = interface.addr {
            if let Some(broadcast) = ip
                .broadcast
                .filter(|broadcast| !ip.ip.is_loopback() && *broadcast != ip.ip)
            {
                addresses.insert(SocketAddrV4::new(broadcast, PORT));
            }
        }
    }
    addresses.into_iter().map(SocketAddr::V4).collect()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Panel {
    devices: Vec<LanDevice>,
    pending: Option<Pending>,
    issue: Option<Issue>,
}

struct Discovered {
    device: LanDevice,
    address: SocketAddr,
    seen: Instant,
}

#[derive(Default)]
struct Discovery {
    advertise_until: Option<Instant>,
    beacon: Option<(Uuid, Instant)>,
    peers: BTreeMap<Uuid, Discovered>,
}

impl Discovery {
    fn visible(&self, now: Instant) -> bool {
        self.advertise_until.is_some_and(|until| now < until)
    }

    fn prune(&mut self, now: Instant) {
        self.peers
            .retain(|_, peer| now.duration_since(peer.seen) < DEVICE_TTL);
    }

    fn remember(
        &mut self,
        device: LanDevice,
        local: &LanDevice,
        address: SocketAddr,
        now: Instant,
    ) {
        if device.id == local.id || !device.valid() {
            return;
        }
        self.prune(now);
        if let Some(old) = self.peers.get(&device.id) {
            if !old.device.same_identity(&device) {
                return;
            }
        } else if self.peers.len() >= 64 {
            return;
        }
        self.peers.insert(
            device.id,
            Discovered {
                device,
                address,
                seen: now,
            },
        );
    }

    fn beacon(&mut self, local: &LanDevice, now: Instant) -> Option<Packet> {
        if !self.visible(now)
            || self
                .beacon
                .is_some_and(|(_, sent)| now.duration_since(sent) < BEACON_INTERVAL)
        {
            return None;
        }
        let nonce = Uuid::new_v4();
        self.beacon = Some((nonce, now));
        Some(Packet::Discover {
            nonce,
            device: Some(local.clone()),
        })
    }

    fn receive(
        &mut self,
        local: &LanDevice,
        packet: Packet,
        address: SocketAddr,
        now: Instant,
    ) -> Option<Packet> {
        if !self.visible(now) {
            return None;
        }
        match packet {
            Packet::Discover { nonce, device } => {
                // A broadcast from either computer lets both sides discover one
                // another. Directed replies also work when one direction of
                // broadcast is lost. Only new-protocol peers are shown.
                let device = device?;
                if device.id == local.id || !device.valid() {
                    return None;
                }
                self.remember(device, local, address, now);
                Some(Packet::Device {
                    nonce,
                    device: local.clone(),
                })
            }
            Packet::Device { nonce, device } => {
                if self.beacon.is_some_and(|(id, sent)| {
                    nonce == id && now.duration_since(sent) <= BEACON_INTERVAL
                }) {
                    self.remember(device, local, address, now);
                }
                None
            }
            _ => None,
        }
    }
}

async fn receive(app: AppHandle, socket: std::sync::Arc<UdpSocket>) {
    let state = app.state::<AppState>();
    let lan = &state.lan;
    let mut interval = tokio::time::interval(TICK_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut bytes = [0; MAX_PACKET + 1];
    loop {
        let (size, address) = tokio::select! {
            _ = interval.tick() => {
                let now = Instant::now();
                let beacon = lan.discovery.lock().unwrap().beacon(lan.local(), now);
                if let Some(beacon) = beacon {
                    let addresses = tokio::task::spawn_blocking(broadcast_addresses).await.unwrap_or_default();
                    if let Ok(bytes) = packet_bytes(beacon) {
                        send_probe(&socket, &bytes, &addresses).await;
                    }
                }
                let (save, frames) = {
                    let mut room = lan.room.lock().unwrap();
                    room.expire(now);
                    (room.ready_to_save(), room.outgoing(lan.local()))
                };
                if save { commands::finish_pairing(&app, &state).await; }
                for (message, address) in frames { lan.send_pair(&socket, message, address).await; }
                continue;
            }
            result = socket.recv_from(&mut bytes) => match result {
                Ok(value) => value,
                Err(_) => {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            }
        };
        let Some(packet) = read_packet(&bytes[..size]) else {
            continue;
        };
        match packet {
            discovery @ (Packet::Discover { .. } | Packet::Device { .. }) => {
                let reply = lan.discovery.lock().unwrap().receive(
                    lan.local(),
                    discovery,
                    address,
                    Instant::now(),
                );
                if let Some(reply) = reply {
                    send_packet(&socket, reply, address).await;
                }
            }
            Packet::Pair { message, signature } => {
                let now = Instant::now();
                let pending_inbound = lan.discovery.lock().unwrap().visible(now);
                if !lan
                    .room
                    .lock()
                    .unwrap()
                    .interested(&message, pending_inbound)
                    || message.verify(lan.device.id, &signature).is_err()
                {
                    continue;
                }
                let id = message.session;
                let peer = message.from.id;
                let reply = {
                    let store = state.store.lock().await;
                    lan.room.lock().unwrap().receive(
                        lan.local(),
                        message,
                        address,
                        &store.value.config,
                        pending_inbound,
                        store.value.peer_binding.is_some(),
                        now,
                    )
                };
                if let Some(reply) = reply {
                    lan.send_pair(
                        &socket,
                        Message::new(id, lan.device.clone(), peer, reply),
                        address,
                    )
                    .await;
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
    fn a_single_broadcast_and_unicast_reply_discover_both_sides_without_duplicates() {
        let a = device();
        let b = device();
        let now = Instant::now();
        let a_addr = SocketAddr::from(([10, 1, 0, 1], PORT));
        let b_addr = SocketAddr::from(([10, 1, 0, 2], PORT));
        let mut left = Discovery {
            advertise_until: Some(now + DISCOVERABLE_FOR),
            ..Discovery::default()
        };
        let mut right = Discovery {
            advertise_until: Some(now + DISCOVERABLE_FOR),
            ..Discovery::default()
        };
        let packet = left.beacon(a.local(), now).unwrap();
        for _ in 0..3 {
            let reply = right
                .receive(b.local(), packet.clone(), a_addr, now)
                .unwrap();
            left.receive(a.local(), reply, b_addr, now);
        }
        assert_eq!(left.peers.len(), 1);
        assert_eq!(right.peers.len(), 1);
        assert_eq!(left.peers[&b.local().id].address, b_addr);
        assert_eq!(right.peers[&a.local().id].address, a_addr);
        assert!(right
            .receive(b.local(), packet, a_addr, now + DISCOVERABLE_FOR)
            .is_none());
        right.prune(now + DEVICE_TTL);
        assert!(right.peers.is_empty());
    }

    fn deliver_pairs(
        from: &Lan,
        to: &Lan,
        from_address: SocketAddr,
        to_address: SocketAddr,
        config: &Config,
        bound: bool,
        now: Instant,
    ) -> Vec<Step> {
        from.room
            .lock()
            .unwrap()
            .outgoing(from.local())
            .into_iter()
            .filter_map(|(message, address)| {
                assert_eq!(to_address, address);
                let bytes = packet_bytes(Packet::Pair {
                    signature: message.sign(&from.identity),
                    message,
                })
                .unwrap();
                let Some(Packet::Pair { message, signature }) = read_packet(&bytes) else {
                    panic!("missing pair packet");
                };
                assert!(message.verify(to.local().id, &signature).is_ok());
                assert!(message.verify(from.local().id, &signature).is_err());
                to.room.lock().unwrap().receive(
                    to.local(),
                    message,
                    from_address,
                    config,
                    true,
                    bound,
                    now,
                )
            })
            .collect()
    }

    #[test]
    fn pairing_from_one_side_shows_the_same_code_and_saves_on_both_only_after_confirmation() {
        let (a, b, _, _) = pair();
        let a_addr = SocketAddr::from(([10, 1, 0, 1], PORT));
        let b_addr = SocketAddr::from(([10, 1, 0, 2], PORT));
        let left = config("mac-monitor", ProtocolChoice::InputAlt, 208, 144);
        let right = config("win-monitor", ProtocolChoice::Standard, 17, 15);
        let now = Instant::now();
        a.room
            .lock()
            .unwrap()
            .begin(b.local().clone(), b_addr, &left, now)
            .unwrap();
        assert!(a
            .room
            .lock()
            .unwrap()
            .begin(b.local().clone(), b_addr, &left, now)
            .is_err());
        assert!(deliver_pairs(&a, &b, a_addr, b_addr, &right, false, now).is_empty());
        assert!(deliver_pairs(&a, &b, a_addr, b_addr, &right, false, now).is_empty());
        deliver_pairs(&b, &a, b_addr, a_addr, &left, false, now);
        let attempt = a.room.lock().unwrap().outgoing(a.local())[0].0.clone();
        let mut bad_reveal = attempt.clone();
        bad_reveal.step = Step::Reveal {
            salt: Uuid::new_v4(),
        };
        b.room
            .lock()
            .unwrap()
            .receive(b.local(), bad_reveal, a_addr, &right, true, false, now);
        assert!(b.room.lock().unwrap().pending().unwrap().code.is_none());
        // Confirm may arrive before Reveal (UDP reordering); neither side
        // saves until the retry and an explicit confirmation on each side.
        a.confirm(attempt.session, &left).unwrap();
        b.room.lock().unwrap().receive(
            b.local(),
            Message::new(
                attempt.session,
                a.local().clone(),
                b.local().id,
                Step::Confirm { saved: false },
            ),
            a_addr,
            &right,
            true,
            false,
            now,
        );
        deliver_pairs(&a, &b, a_addr, b_addr, &right, false, now);
        let code = a.room.lock().unwrap().pending().unwrap().code.unwrap();
        assert_eq!(code.len(), 4);
        assert!(code.bytes().all(|b| b.is_ascii_digit()));
        assert_eq!(b.room.lock().unwrap().pending().unwrap().code, Some(code));
        assert!(!a.room.lock().unwrap().ready_to_save());
        assert!(!b.room.lock().unwrap().ready_to_save());
        b.confirm(attempt.session, &right).unwrap();
        deliver_pairs(&b, &a, b_addr, a_addr, &left, false, now);

        let directory = std::env::temp_dir().join(format!("screenswitch-pair-{}", Uuid::new_v4()));
        for (node, peer, config, name) in [(&a, &b, left, "left"), (&b, &a, right, "right")] {
            let mut store = crate::store::Store::load(directory.join(name)).unwrap();
            store.value.config = config;
            assert!(node.persist_pairing(&mut store));
            assert!(!node.persist_pairing(&mut store));
            let disk = crate::store::Store::load(directory.join(name)).unwrap();
            assert!(disk
                .value
                .peer_binding
                .unwrap()
                .peer
                .same_identity(peer.local()));
            assert!(node.room.lock().unwrap().pending().is_none());
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn pairing_declines_existing_bindings_and_inconsistent_ports() {
        let (a, b, _, _) = pair();
        let a_addr = SocketAddr::from(([10, 1, 0, 1], PORT));
        let b_addr = SocketAddr::from(([10, 1, 0, 2], PORT));
        let left = config("mac-monitor", ProtocolChoice::InputAlt, 208, 144);
        let right = config("win-monitor", ProtocolChoice::Standard, 18, 15);
        let now = Instant::now();
        a.room
            .lock()
            .unwrap()
            .begin(b.local().clone(), b_addr, &left, now)
            .unwrap();
        for (bound, issue) in [(true, Issue::Bound), (false, Issue::Ports)] {
            let replies = deliver_pairs(&a, &b, a_addr, b_addr, &right, bound, now);
            assert!(matches!(replies.as_slice(), [Step::Reject { reason }] if *reason == issue));
            assert!(b.room.lock().unwrap().pending().is_none());
        }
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
        let destinations = [address];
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
            a.await_ready(&client, &destinations, &a_binding, transition, side),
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
                a.await_ready(&client, &destinations, &a_binding, transition, side),
                reply
            )
        })
        .await
        .unwrap();
        assert_eq!(ready, Some(address));
    }
}
