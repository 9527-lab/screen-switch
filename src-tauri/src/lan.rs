//! Opt-in discovery, mutual pairing, and signed switch coordination. Only a
//! local manual switch or wake sync can issue a DDC write. Pairing is independent of DDC.
mod link;
mod pairing;

use crate::{
    commands::{self, AppState, Side, SwitchKind},
    ddc::{InputProtocol, InputStatus},
    device::DeviceIdentity,
    model::Config,
};
use anyhow::{ensure, Context, Result};
pub(crate) use link::PeerInput;
pub(crate) use link::RevokedBinding;
use link::{Action, LinkMessage, Presence};
pub use pairing::{Issue, Pending};
use pairing::{Message, Room, Step};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri::{AppHandle, Manager};
use tokio::{net::UdpSocket, sync::OnceCell, time::Instant};
use uuid::Uuid;

const SERVICE: &str = "screenswitch-lan-v3";
pub(crate) const PORT: u16 = 48219;
const BROADCAST: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::BROADCAST, PORT);
const MAX_PACKET: usize = 4096;
const TOKEN_TTL: Duration = Duration::from_secs(15);
const TOKEN_ROTATE: Duration = Duration::from_secs(4);
const PEER_TOKEN_TTL: Duration = Duration::from_secs(10);
const GUARD_TTL: Duration = Duration::from_secs(20);
const READY_TIMEOUT: Duration = Duration::from_millis(280);
const WAKE_TIMEOUT: Duration = Duration::from_millis(2400);
const READY_WITH_FIREWALL_TIMEOUT: Duration = Duration::from_millis(1100);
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
pub struct Port {
    pub protocol: InputProtocol,
    pub value: u16,
    pub label: Option<String>,
}

impl Port {
    pub fn from_config(config: &Config) -> Option<Self> {
        if config.display_id.is_empty() {
            return None;
        }
        Some(Self {
            protocol: config.input_protocol(),
            value: config.local_input?,
            label: config.local_input_label.clone(),
        })
    }

    fn valid_label(&self) -> bool {
        self.label.as_ref().map_or(true, |label| {
            label.chars().count() <= 64 && !label.chars().any(char::is_control)
        })
    }

    pub fn for_protocol(&self, protocol: InputProtocol) -> Option<u16> {
        InputStatus::new(self.protocol, self.value).value_for(protocol)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerBinding {
    pub peer: LanDevice,
    #[serde(default)]
    pub pairing_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    initiator: Option<Uuid>,
    // Inputs are not stored here: the live peer reports its own input source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) last_address: Option<SocketAddr>,
}

impl PeerBinding {
    pub(crate) fn same_pairing(&self, other: &Self) -> bool {
        self.pairing_id == other.pairing_id && self.peer.same_identity(&other.peer)
    }

    pub(crate) fn local_is_left(&self, local: Uuid) -> bool {
        match self.initiator {
            Some(id) if id == local => true,
            Some(id) if id == self.peer.id => false,
            // Without a recorded initiator both devices still agree on an
            // order derived from their IDs, without rewriting the pairing.
            _ => local < self.peer.id,
        }
    }

    pub fn new(peer: LanDevice) -> Self {
        Self {
            peer,
            pairing_id: None,
            initiator: None,
            last_address: None,
        }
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
    Link {
        message: LinkMessage,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InputAlert {
    Reconnecting,
    Recovered,
    Disconnected,
    Failed,
    MacPermission,
    Handshake,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Challenge,
    Probe,
    SyncProbe,
    Ready,
    Busy,
    // Ordered before Preview: the replay guard only accepts later phases.
    Waking,
    Preview,
    Cancel,
    Applied,
    Wake,
    WakeReady,
    WakeFailed,
    Synced,
    InputStatus,
    Release,
}

impl Phase {
    fn is_reply(self) -> bool {
        matches!(
            self,
            Self::Challenge | Self::Ready | Self::Busy | Self::WakeReady | Self::WakeFailed
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Notice {
    from: Uuid,
    to: Uuid,
    pub transition: Uuid,
    nonce: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    token: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reply_to: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    issued_token: Option<Uuid>,
    pub phase: Phase,
    pub side: Side,
    pub port: Option<Port>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub share_input: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) deskflow_firewall: Option<crate::permissions::DeskflowFirewallIssue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_alert: Option<InputAlert>,
    /// In a readiness reply: the responder's display is asleep, so the switch
    /// has to wake it first.
    #[serde(default, skip_serializing_if = "is_false")]
    pub display_asleep: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake: Option<crate::wake_manager::PeerWakeState>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl Notice {
    fn signed_bytes(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&(SERVICE, self))?)
    }

    fn verify(&self, local: Uuid, binding: &PeerBinding, signature: &str) -> Result<()> {
        ensure!(
            self.to == local && self.from == binding.peer.id && self.from != self.to,
            "unbound peer"
        );
        ensure!(!self.transition.is_nil(), "invalid transition");
        ensure!(!self.nonce.is_nil(), "invalid nonce");
        ensure!(
            self.token.map_or(true, |id| !id.is_nil()),
            "invalid request token"
        );
        ensure!(
            self.issued_token.map_or(true, |id| !id.is_nil()),
            "invalid issued token"
        );
        if self.phase.is_reply() {
            ensure!(self.token.is_none(), "reply must not carry request token");
            ensure!(
                self.reply_to.is_some_and(|id| !id.is_nil()),
                "missing reply nonce"
            );
            if self.phase == Phase::Challenge {
                ensure!(self.issued_token.is_some(), "missing challenge token");
            }
        } else {
            ensure!(self.reply_to.is_none(), "unexpected reply nonce");
            ensure!(self.issued_token.is_none(), "unexpected issued token");
        }
        ensure!(
            self.port.as_ref().map_or(true, Port::valid_label),
            "invalid input label"
        );
        ensure!(
            self.wake
                .as_ref()
                .map_or(true, crate::wake_manager::PeerWakeState::valid),
            "invalid wake state"
        );
        DeviceIdentity::verify(
            &self.from.to_string(),
            &binding.peer.public_key,
            &self.signed_bytes()?,
            signature,
        )
    }
}

type PairKey = (Uuid, Option<Uuid>);

fn pair_key(binding: &PeerBinding) -> PairKey {
    (binding.peer.id, binding.pairing_id)
}

#[derive(Default)]
struct TokenRing {
    pair: Option<PairKey>,
    issued: VecDeque<(Uuid, Instant)>,
    peer: Option<(Uuid, Instant)>,
}

impl TokenRing {
    fn sync_pair(&mut self, binding: &PeerBinding) {
        let key = pair_key(binding);
        if self.pair != Some(key) {
            self.pair = Some(key);
            self.issued.clear();
            self.peer = None;
        }
    }

    fn prune(&mut self, now: Instant) {
        self.issued
            .retain(|&(_, at)| now.duration_since(at) <= TOKEN_TTL);
        if self
            .peer
            .is_some_and(|(_, at)| now.duration_since(at) > PEER_TOKEN_TTL)
        {
            self.peer = None;
        }
    }

    fn issue(&mut self, binding: &PeerBinding, now: Instant) -> Uuid {
        self.sync_pair(binding);
        self.prune(now);
        if let Some(&(token, issued_at)) = self.issued.back() {
            if now.duration_since(issued_at) < TOKEN_ROTATE {
                return token;
            }
        }
        while self.issued.len() >= 8 {
            self.issued.pop_front();
        }
        let token = Uuid::new_v4();
        self.issued.push_back((token, now));
        token
    }

    fn accept(&mut self, binding: &PeerBinding, token: Option<Uuid>, now: Instant) -> bool {
        let Some(token) = token else {
            return false;
        };
        self.sync_pair(binding);
        self.prune(now);
        self.issued.iter().any(|&(valid, _)| valid == token)
    }

    fn record_peer(&mut self, binding: &PeerBinding, token: Uuid, now: Instant) {
        self.sync_pair(binding);
        self.prune(now);
        self.peer = Some((token, now));
    }

    fn peer(&mut self, binding: &PeerBinding, now: Instant) -> Option<Uuid> {
        self.sync_pair(binding);
        self.prune(now);
        self.peer.map(|(token, _)| token)
    }

    fn clear(&mut self) {
        self.pair = None;
        self.issued.clear();
        self.peer = None;
    }
}

#[derive(Default)]
struct ReplayGuard {
    sender: Option<Uuid>,
    nonces: VecDeque<(Uuid, Instant)>,
    phases: BTreeMap<Uuid, (Instant, Phase)>,
}

impl ReplayGuard {
    fn accept(&mut self, notice: &Notice, now: Instant) -> bool {
        if self.sender != Some(notice.from) {
            self.sender = Some(notice.from);
            self.nonces.clear();
            self.phases.clear();
        }
        while self
            .nonces
            .front()
            .is_some_and(|&(_, at)| now.duration_since(at) > GUARD_TTL)
        {
            self.nonces.pop_front();
        }
        self.phases
            .retain(|_, (at, _)| now.duration_since(*at) <= GUARD_TTL);
        if self.nonces.iter().any(|&(seen, _)| seen == notice.nonce) || self.nonces.len() >= 512 {
            return false;
        }
        if !matches!(notice.phase, Phase::InputStatus | Phase::Release) {
            if self
                .phases
                .get(&notice.transition)
                .is_some_and(|(_, phase)| {
                    matches!(phase, Phase::Cancel | Phase::Applied | Phase::Synced)
                        || notice.phase <= *phase
                })
                || (self.phases.len() >= 256 && !self.phases.contains_key(&notice.transition))
            {
                return false;
            }
            self.phases.insert(notice.transition, (now, notice.phase));
        }
        self.nonces.push_back((notice.nonce, now));
        true
    }

    fn clear(&mut self) {
        self.sender = None;
        self.nonces.clear();
        self.phases.clear();
    }
}

type WakeReplies = BTreeMap<(Uuid, Uuid), (Instant, Phase)>;

struct ExpectedReply<'a> {
    transition: Uuid,
    side: Side,
    phases: &'a [Phase],
    timeout: Duration,
}

pub struct Lan {
    identity: Arc<DeviceIdentity>,
    device: LanDevice,
    listener: OnceCell<Arc<UdpSocket>>,
    input_listener: OnceCell<()>,
    discovery: Mutex<Discovery>,
    presence: Mutex<Presence>,
    room: Mutex<Room>,
    tokens: Arc<Mutex<TokenRing>>,
    replay: Mutex<ReplayGuard>,
    wake_replies: tokio::sync::Mutex<WakeReplies>,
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
            identity: Arc::new(identity),
            device,
            listener: OnceCell::new(),
            input_listener: OnceCell::new(),
            discovery: Mutex::default(),
            presence: Mutex::default(),
            room: Mutex::default(),
            tokens: Arc::default(),
            replay: Mutex::default(),
            wake_replies: Default::default(),
        })
    }

    pub fn local(&self) -> &LanDevice {
        &self.device
    }

    pub async fn sync_link_now(&self, state: &AppState) {
        if let Some(socket) = self.listener.get() {
            self.send_link_updates(socket, state, Instant::now()).await;
        }
    }

    pub(crate) fn sign(&self, bytes: &[u8]) -> String {
        self.identity.sign_hex(bytes)
    }

    pub async fn start_input(&self, app: &AppHandle) -> Result<()> {
        self.input_listener
            .get_or_try_init(|| async {
                let listener = crate::input_control::listener().await?;
                tokio::spawn(crate::input_control::run(app.clone(), listener));
                tracing::info!(target: "screenswitch", event = "input_listener_ready");
                Ok::<_, std::io::Error>(())
            })
            .await?;
        Ok(())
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
                tracing::info!(target: "screenswitch", event = "lan_started");
                Ok(socket)
            })
            .await
            .map(|_| ())
    }

    pub fn peer_services(
        &self,
        binding: &PeerBinding,
    ) -> Option<(SocketAddr, crate::store::SharingSettings)> {
        self.presence
            .lock()
            .unwrap()
            .services(binding, Instant::now())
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
            peer_presence: binding.map(|binding| PeerPresence {
                peer_id: binding.peer.id,
                pairing_id: binding.pairing_id,
                online: self.presence.lock().unwrap().online(binding, now),
            }),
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

    pub(crate) fn last_known_binding(&self, mut binding: PeerBinding) -> PeerBinding {
        if let Some(address) = self.presence.lock().unwrap().address(&binding) {
            binding.last_address = Some(address);
        }
        binding
    }

    pub(crate) fn pending_binding(
        &self,
        peer: Uuid,
        pairing_id: Option<Uuid>,
    ) -> Option<PeerBinding> {
        self.room.lock().unwrap().matching_binding(peer, pairing_id)
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn peer_input(&self, binding: &PeerBinding) -> Option<PeerInput> {
        self.presence.lock().unwrap().input(binding)
    }

    pub(crate) fn is_peer_online(&self, binding: &PeerBinding) -> bool {
        self.presence
            .lock()
            .unwrap()
            .online(binding, Instant::now())
    }

    fn link_packet(&self, binding: &PeerBinding, action: Action, nonce: Uuid) -> Packet {
        self.sign_link(LinkMessage::new(self, binding, action, nonce))
    }

    fn link_pong(
        &self,
        binding: &PeerBinding,
        nonce: Uuid,
        settings: crate::store::SharingSettings,
        revisions: Option<crate::store::SharingRevisions>,
        port: Option<Port>,
        wake: crate::wake_manager::PeerWakeState,
    ) -> Packet {
        let mut message = LinkMessage::new(self, binding, Action::Pong, nonce);
        message.settings = Some(settings);
        message.revisions = revisions;
        message.input = Some(PeerInput { port });
        message.wake = Some(wake);
        message.notice_token = Some(self.issue_token(binding, Instant::now()));
        self.sign_link(message)
    }

    fn sign_link(&self, message: LinkMessage) -> Packet {
        let signature = message.sign(self);
        Packet::Link { message, signature }
    }

    async fn send_link_updates(&self, socket: &UdpSocket, state: &AppState, now: Instant) {
        if crate::system_wake::system_asleep() {
            return;
        }
        let (binding, outbox) = {
            let store = state.store.lock().await;
            (
                store.value.peer_binding.clone(),
                store
                    .value
                    .revoked_bindings
                    .iter()
                    .filter(|entry| entry.awaiting_ack)
                    .map(|entry| entry.binding.clone())
                    .collect::<Vec<_>>(),
            )
        };
        if binding.is_none() && outbox.is_empty() {
            return;
        }
        let broadcasts = tokio::task::spawn_blocking(broadcast_addresses)
            .await
            .unwrap_or_else(|_| vec![BROADCAST.into()]);
        for (binding, action) in binding
            .into_iter()
            .map(|b| (b, Action::Ping))
            .chain(outbox.into_iter().map(|b| (b, Action::Revoke)))
        {
            let nonce = if action == Action::Ping {
                self.presence.lock().unwrap().probe(&binding, now)
            } else {
                Uuid::nil()
            };
            let binding = self.last_known_binding(binding);
            let discovered = self
                .discovery
                .lock()
                .unwrap()
                .peers
                .get(&binding.peer.id)
                .filter(|entry| {
                    binding.peer.same_identity(&entry.device)
                        && now.duration_since(entry.seen) < DEVICE_TTL
                })
                .map(|entry| entry.address);
            let destinations = binding
                .last_address
                .into_iter()
                .chain(discovered)
                .chain(broadcasts.iter().copied())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>();
            if let Ok(bytes) = packet_bytes(self.link_packet(&binding, action, nonce)) {
                send_probe(socket, &bytes, &destinations).await;
            }
        }
    }

    pub fn begin(&self, id: Uuid) -> Result<()> {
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
            .begin(self.local().id, peer.device.clone(), peer.address, now)
    }

    pub fn confirm(&self, id: Uuid) -> Result<()> {
        self.room.lock().unwrap().confirm(id, Instant::now())
    }

    pub async fn cancel(&self, id: Option<Uuid>) {
        if id.is_none() {
            self.tokens.lock().unwrap().clear();
            self.replay.lock().unwrap().clear();
            self.wake_replies.lock().await.clear();
        }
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
        if store.value.peer_binding.is_some() {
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

    fn issue_token(&self, binding: &PeerBinding, now: Instant) -> Uuid {
        self.tokens.lock().unwrap().issue(binding, now)
    }

    fn accept_token(&self, binding: &PeerBinding, token: Option<Uuid>, now: Instant) -> bool {
        self.tokens.lock().unwrap().accept(binding, token, now)
    }

    fn record_peer_token(&self, binding: &PeerBinding, token: Uuid, now: Instant) {
        self.tokens.lock().unwrap().record_peer(binding, token, now);
    }

    fn peer_token(&self, binding: &PeerBinding, now: Instant) -> Option<Uuid> {
        self.tokens.lock().unwrap().peer(binding, now)
    }

    #[allow(clippy::too_many_arguments)]
    fn build_request_notice(
        &self,
        binding: &PeerBinding,
        transition: Uuid,
        phase: Phase,
        side: Side,
        port: Option<Port>,
        share_input: bool,
        input_alert: Option<InputAlert>,
        wake: Option<crate::wake_manager::PeerWakeState>,
    ) -> Notice {
        Notice {
            from: self.device.id,
            to: binding.peer.id,
            transition,
            nonce: Uuid::new_v4(),
            token: self.peer_token(binding, Instant::now()),
            reply_to: None,
            issued_token: None,
            phase,
            side,
            port,
            share_input,
            deskflow_firewall: None,
            input_alert,
            display_asleep: false,
            wake,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn signed_reply_notice(
        &self,
        binding: &PeerBinding,
        transition: Uuid,
        phase: Phase,
        side: Side,
        request_nonce: Uuid,
        port: Option<Port>,
        share_input: bool,
        deskflow_firewall: Option<crate::permissions::DeskflowFirewallIssue>,
    ) -> Result<Vec<u8>> {
        let notice = Notice {
            from: self.device.id,
            to: binding.peer.id,
            transition,
            nonce: Uuid::new_v4(),
            token: None,
            reply_to: Some(request_nonce),
            issued_token: Some(self.issue_token(binding, Instant::now())),
            phase,
            side,
            port,
            share_input,
            deskflow_firewall,
            input_alert: None,
            display_asleep: phase == Phase::Ready
                && (crate::system_wake::display_asleep() || crate::system_wake::system_asleep()),
            wake: None,
        };
        sign_notice_packet(&self.identity, notice)
    }

    pub async fn ready_peer(
        &self,
        binding: &PeerBinding,
        transition: Uuid,
        side: Side,
        share_input: bool,
    ) -> Option<(SocketAddr, Notice)> {
        let socket = broadcast_socket().await.ok()?;
        let destinations = self.notice_destinations(binding).await;
        self.await_ready(
            &socket,
            &destinations,
            binding,
            transition,
            side,
            share_input,
        )
        .await
    }

    pub(crate) async fn request_wake_sync(
        &self,
        binding: &PeerBinding,
        transition: Uuid,
    ) -> Option<(SocketAddr, bool)> {
        let socket = broadcast_socket().await.ok()?;
        let destinations = self.notice_destinations(binding).await;
        let probe = self.build_request_notice(
            binding,
            transition,
            Phase::SyncProbe,
            Side::Local,
            None,
            false,
            None,
            None,
        );
        self.exchange_notice(
            &socket,
            &destinations,
            binding,
            probe,
            ExpectedReply {
                transition,
                side: Side::Local,
                phases: &[Phase::Ready, Phase::Busy],
                timeout: READY_TIMEOUT,
            },
        )
        .await
        .map(|(addr, notice)| (addr, notice.phase == Phase::Ready))
    }

    async fn notice_destinations(&self, binding: &PeerBinding) -> Vec<SocketAddr> {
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
        let known = self.presence.lock().unwrap().address(binding);
        let mut destinations = Vec::new();
        for address in known
            .into_iter()
            .chain(direct)
            .chain(binding.last_address)
            .chain(broadcasts)
        {
            if !destinations.contains(&address) {
                destinations.push(address);
            }
        }
        destinations
    }

    async fn await_ready(
        &self,
        socket: &UdpSocket,
        destinations: &[SocketAddr],
        binding: &PeerBinding,
        transition: Uuid,
        side: Side,
        share_input: bool,
    ) -> Option<(SocketAddr, Notice)> {
        let probe = self.build_request_notice(
            binding,
            transition,
            Phase::Probe,
            side,
            None,
            share_input,
            None,
            None,
        );
        let timeout = if share_input && side == Side::Local {
            READY_WITH_FIREWALL_TIMEOUT
        } else {
            READY_TIMEOUT
        };
        self.exchange_notice(
            socket,
            destinations,
            binding,
            probe,
            ExpectedReply {
                transition,
                side,
                phases: &[Phase::Ready, Phase::Busy],
                timeout,
            },
        )
        .await
    }

    pub(crate) async fn wake_peer(
        &self,
        binding: &PeerBinding,
        address: SocketAddr,
        transition: Uuid,
        port: Port,
    ) -> Option<bool> {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await.ok()?;
        let request = self.build_request_notice(
            binding,
            transition,
            Phase::Wake,
            Side::Peer,
            Some(port),
            false,
            None,
            None,
        );
        self.exchange_notice(
            &socket,
            &[address],
            binding,
            request,
            ExpectedReply {
                transition,
                side: Side::Peer,
                phases: &[Phase::WakeReady, Phase::WakeFailed],
                timeout: WAKE_TIMEOUT,
            },
        )
        .await
        .map(|(_, reply)| reply.phase == Phase::WakeReady)
    }

    async fn exchange_notice(
        &self,
        socket: &UdpSocket,
        destinations: &[SocketAddr],
        binding: &PeerBinding,
        mut draft: Notice,
        expected: ExpectedReply<'_>,
    ) -> Option<(SocketAddr, Notice)> {
        draft.nonce = Uuid::new_v4();
        draft.token = self.peer_token(binding, Instant::now());
        let mut active_nonce = draft.nonce;
        let mut request = sign_notice_packet(&self.identity, draft.clone()).ok()?;
        let mut targets = destinations.to_vec();
        if !send_probe(socket, &request, &targets).await {
            return None;
        }
        let mut challenged = false;
        let mut start = Instant::now();
        let mut deadline = start + expected.timeout;
        let mut retry = Some(start + Duration::from_millis(90));
        let mut bytes = [0; MAX_PACKET + 1];
        loop {
            let next_wait = retry.map_or(deadline, |at| at.min(deadline));
            match tokio::time::timeout_at(next_wait, socket.recv_from(&mut bytes)).await {
                Ok(Ok((size, address))) => {
                    if let Some(Packet::Notice { notice, signature }) = read_packet(&bytes[..size])
                    {
                        if (expected.phases.contains(&notice.phase)
                            || (!challenged && notice.phase == Phase::Challenge))
                            && notice.transition == expected.transition
                            && notice.side == expected.side
                            && notice.reply_to == Some(active_nonce)
                            && notice.verify(self.device.id, binding, &signature).is_ok()
                        {
                            if let Some(token) = notice.issued_token {
                                self.record_peer_token(binding, token, Instant::now());
                            }
                            if notice.phase == Phase::Challenge {
                                challenged = true;
                                draft.token = notice.issued_token;
                                draft.nonce = Uuid::new_v4();
                                active_nonce = draft.nonce;
                                request = sign_notice_packet(&self.identity, draft.clone()).ok()?;
                                targets = vec![address];
                                if !send_probe(socket, &request, &targets).await {
                                    return None;
                                }
                                start = Instant::now();
                                deadline = start + expected.timeout;
                                retry = Some(start + Duration::from_millis(90));
                                continue;
                            }
                            return Some((address, notice));
                        }
                    }
                }
                Ok(Err(_)) => {
                    tokio::time::sleep_until(next_wait).await;
                    if let Some(at) = retry {
                        if Instant::now() >= at && at < deadline {
                            retry = None;
                            if !send_probe(socket, &request, &targets).await {
                                return None;
                            }
                            continue;
                        }
                    }
                    if Instant::now() >= deadline {
                        return None;
                    }
                }
                Err(_) if retry.take().is_some_and(|at| at < deadline) => {
                    if !send_probe(socket, &request, &targets).await {
                        return None;
                    }
                }
                _ => return None,
            }
        }
    }

    /// Called only for a verified wake request. Resend its result if UDP
    /// retries, without letting the same signed packet wake the display twice.
    async fn wake_reply(
        &self,
        notice: &Notice,
        now: Instant,
        prepare: impl std::future::Future<Output = bool>,
    ) -> Option<Phase> {
        let mut replies = self.wake_replies.lock().await;
        replies.retain(|_, (sent, _)| now.duration_since(*sent) <= GUARD_TTL);
        let key = (notice.from, notice.transition);
        if let Some((_, phase)) = replies.get(&key) {
            return Some(*phase);
        }
        if replies.len() >= 128 {
            return None;
        }
        let phase = if prepare.await {
            Phase::WakeReady
        } else {
            Phase::WakeFailed
        };
        replies.insert(key, (now, phase));
        Some(phase)
    }

    pub fn accept_ui_notice(&self, notice: &Notice) -> bool {
        self.replay.lock().unwrap().accept(notice, Instant::now())
    }

    pub async fn notify(
        &self,
        binding: &PeerBinding,
        destination: SocketAddr,
        transition: Uuid,
        phase: Phase,
        side: Side,
        port: Option<Port>,
    ) -> bool {
        self.notify_with_input(binding, destination, transition, phase, side, port, false)
            .await
    }

    pub async fn notify_with_input(
        &self,
        binding: &PeerBinding,
        destination: SocketAddr,
        transition: Uuid,
        phase: Phase,
        side: Side,
        port: Option<Port>,
        share_input: bool,
    ) -> bool {
        let draft = self.build_request_notice(
            binding,
            transition,
            phase,
            side,
            port,
            share_input,
            None,
            None,
        );
        let Ok(bytes) = sign_notice_packet(&self.identity, draft.clone()) else {
            return false;
        };
        let Ok(socket) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await else {
            return false;
        };
        if socket.send_to(&bytes, destination).await.is_err() {
            return false;
        }
        let identity = Arc::clone(&self.identity);
        let tokens = Arc::clone(&self.tokens);
        let local_id = self.device.id;
        let binding = binding.clone();
        tauri::async_runtime::spawn(finish_reliable_notice(
            socket,
            identity,
            tokens,
            local_id,
            binding,
            vec![destination],
            draft,
            bytes,
            Duration::from_millis(65),
            2,
        ));
        true
    }

    pub fn peer_address(&self, binding: &PeerBinding) -> Option<SocketAddr> {
        self.presence
            .lock()
            .unwrap()
            .address(binding)
            .or(binding.last_address)
    }

    pub async fn notify_input_alert(
        &self,
        binding: &PeerBinding,
        destination: SocketAddr,
        alert: InputAlert,
    ) -> bool {
        let draft = self.build_request_notice(
            binding,
            Uuid::new_v4(),
            Phase::InputStatus,
            Side::Peer,
            None,
            false,
            Some(alert),
            None,
        );
        let Ok(bytes) = sign_notice_packet(&self.identity, draft.clone()) else {
            return false;
        };
        let Ok(socket) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await else {
            return false;
        };
        if socket.send_to(&bytes, destination).await.is_err() {
            return false;
        }
        let identity = Arc::clone(&self.identity);
        let tokens = Arc::clone(&self.tokens);
        let local_id = self.device.id;
        let binding = binding.clone();
        tauri::async_runtime::spawn(finish_reliable_notice(
            socket,
            identity,
            tokens,
            local_id,
            binding,
            vec![destination],
            draft,
            bytes,
            Duration::from_millis(75),
            2,
        ));
        true
    }

    pub async fn notify_session_release(
        &self,
        binding: &PeerBinding,
        destination: SocketAddr,
        transition: Uuid,
    ) {
        self.notify(
            binding,
            destination,
            transition,
            Phase::Release,
            Side::Local,
            None,
        )
        .await;
    }

    pub async fn notify_sleep_release(
        &self,
        binding: &PeerBinding,
        transition: Uuid,
        wake: Option<crate::wake_manager::PeerWakeState>,
    ) {
        let draft = self.build_request_notice(
            binding,
            transition,
            Phase::Release,
            Side::Local,
            None,
            false,
            None,
            wake,
        );
        let Ok(bytes) = sign_notice_packet(&self.identity, draft.clone()) else {
            return;
        };
        let Ok(socket) = broadcast_socket().await else {
            return;
        };
        let destinations = self.notice_destinations(binding).await;
        send_probe(&socket, &bytes, &destinations).await;
        finish_reliable_notice(
            socket,
            Arc::clone(&self.identity),
            Arc::clone(&self.tokens),
            self.device.id,
            binding.clone(),
            destinations,
            draft,
            bytes,
            Duration::from_millis(65),
            1,
        )
        .await;
    }
}

fn sign_notice_packet(identity: &DeviceIdentity, notice: Notice) -> Result<Vec<u8>> {
    let signature = identity.sign_hex(&notice.signed_bytes()?);
    Ok(packet_bytes(Packet::Notice { notice, signature })?)
}

#[allow(clippy::too_many_arguments)]
async fn finish_reliable_notice(
    socket: UdpSocket,
    identity: Arc<DeviceIdentity>,
    tokens: Arc<Mutex<TokenRing>>,
    local_id: Uuid,
    binding: PeerBinding,
    mut targets: Vec<SocketAddr>,
    mut draft: Notice,
    mut bytes: Vec<u8>,
    interval: Duration,
    mut remaining: u8,
) {
    let mut challenged = false;
    let mut buf = [0; MAX_PACKET + 1];
    while remaining > 0 {
        let deadline = Instant::now() + interval;
        loop {
            match tokio::time::timeout_at(deadline, socket.recv_from(&mut buf)).await {
                Ok(Ok((size, from))) => {
                    let Some(Packet::Notice { notice, signature }) = read_packet(&buf[..size])
                    else {
                        continue;
                    };
                    if !challenged
                        && notice.phase == Phase::Challenge
                        && notice.transition == draft.transition
                        && notice.side == draft.side
                        && notice.reply_to == Some(draft.nonce)
                        && notice.verify(local_id, &binding, &signature).is_ok()
                    {
                        if let Some(token) = notice.issued_token {
                            tokens
                                .lock()
                                .unwrap()
                                .record_peer(&binding, token, Instant::now());
                        }
                        challenged = true;
                        draft.nonce = Uuid::new_v4();
                        draft.token = notice.issued_token;
                        let Ok(upgraded) = sign_notice_packet(&identity, draft.clone()) else {
                            return;
                        };
                        bytes = upgraded;
                        targets = vec![from];
                        let _ = send_probe(&socket, &bytes, &targets).await;
                        remaining = 1;
                        break;
                    }
                }
                Ok(Err(_)) => {
                    tokio::time::sleep_until(deadline).await;
                    let _ = send_probe(&socket, &bytes, &targets).await;
                    remaining -= 1;
                    break;
                }
                Err(_) => {
                    let _ = send_probe(&socket, &bytes, &targets).await;
                    remaining -= 1;
                    break;
                }
            }
        }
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
    peer_presence: Option<PeerPresence>,
    devices: Vec<LanDevice>,
    pending: Option<Pending>,
    issue: Option<Issue>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PeerPresence {
    peer_id: Uuid,
    pairing_id: Option<Uuid>,
    online: bool,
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
    let mut next_link = Instant::now();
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
                if now >= next_link {
                    next_link = now + BEACON_INTERVAL;
                    lan.send_link_updates(&socket, &state, now).await;
                    let should_stop = {
                        let store = state.store.lock().await;
                        !store.value.sharing.input
                            || store.value.peer_binding.is_none()
                            || store
                                .value
                                .peer_binding
                                .as_ref()
                                .and_then(|binding| lan.peer_services(binding))
                                .is_some_and(|(_, peer)| !peer.input)
                    };
                    if should_stop && state.sharing.stop_if_idle(&state.ddc_access).await {
                        crate::shortcut::set_host_yielded(&app, &state, false).await;
                    }
                }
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
                    if store.value.revoked_bindings.iter().any(|entry| {
                        entry.binding.pairing_id == Some(id)
                            && entry.binding.peer.same_identity(&message.from)
                    }) {
                        continue;
                    }
                    lan.room.lock().unwrap().receive(
                        message,
                        address,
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
            Packet::Link { message, signature } => {
                if message.to != lan.device.id {
                    continue;
                }
                let binding = {
                    let store = state.store.lock().await;
                    let active = store
                        .value
                        .peer_binding
                        .as_ref()
                        .filter(|b| message.addresses(b));
                    let revoked = store
                        .value
                        .revoked_bindings
                        .iter()
                        .find(|entry| message.addresses(&entry.binding));
                    match message.action {
                        Action::Ping | Action::Pong => active.cloned(),
                        Action::Revoke => active
                            .cloned()
                            .or_else(|| revoked.map(|entry| entry.binding.clone()))
                            .or_else(|| lan.pending_binding(message.from, message.pairing_id)),
                        Action::Revoked => revoked
                            .filter(|entry| entry.awaiting_ack)
                            .map(|entry| entry.binding.clone()),
                    }
                };
                let Some(binding) = binding else {
                    continue;
                };
                if message.verify(lan.device.id, &binding, &signature).is_err() {
                    continue;
                }
                match message.action {
                    Action::Ping => {
                        if crate::system_wake::system_asleep() {
                            continue;
                        }
                        let (settings, revisions, port, wake) = {
                            let store = state.store.lock().await;
                            // Do not send configuration to a revoked or superseded pairing.
                            if !store
                                .value
                                .peer_binding
                                .as_ref()
                                .is_some_and(|b| b.same_pairing(&binding))
                            {
                                continue;
                            }
                            (
                                store.value.sharing,
                                store.value.sharing_revisions,
                                Port::from_config(&store.value.config),
                                crate::wake_manager::local_peer_wake_state(&store.value),
                            )
                        };
                        send_packet(
                            &socket,
                            lan.link_pong(
                                &binding,
                                message.nonce,
                                settings,
                                revisions.authored_by(lan.device.id),
                                port,
                                wake,
                            ),
                            address,
                        )
                        .await
                    }
                    Action::Pong => {
                        let Some(input) = message.input else {
                            continue;
                        };
                        let incoming_wake = message.wake;
                        let notice_token = message.notice_token;
                        let changed = {
                            let mut store = state.store.lock().await;
                            if !store
                                .value
                                .peer_binding
                                .as_ref()
                                .is_some_and(|b| b.same_pairing(&binding))
                            {
                                continue;
                            }
                            let now = Instant::now();
                            let Some(changed) = lan.presence.lock().unwrap().pong(
                                &binding,
                                message.nonce,
                                address,
                                now,
                                message.settings,
                                input.clone(),
                            ) else {
                                continue;
                            };
                            if let Some(token) = notice_token {
                                lan.record_peer_token(&binding, token, now);
                            }
                            if let Err(error) = store.cache_verified_peer_input(&binding, input) {
                                tracing::warn!(target: "screenswitch", event = "lan_peer_input_cache_save_failed", %error);
                            }
                            if let Some(wake) = incoming_wake {
                                if let Err(error) = store.cache_verified_peer_wake(&binding, wake) {
                                    tracing::warn!(target: "screenswitch", event = "lan_peer_wake_cache_save_failed", %error);
                                }
                            }
                            if let Some(stored_binding) = store.value.peer_binding.as_mut() {
                                if stored_binding.last_address != Some(address) {
                                    stored_binding.last_address = Some(address);
                                    let _ = store.save();
                                }
                            }
                            changed
                        };
                        if changed {
                            tracing::debug!(target: "screenswitch", event = "lan_peer_snapshot_changed");
                            #[cfg(target_os = "macos")]
                            crate::tray::invalidate_peer_input(&app);
                        }
                        if let (Some(values), Some(revisions)) =
                            (message.settings, message.revisions)
                        {
                            let app = app.clone();
                            tauri::async_runtime::spawn(async move {
                                commands::sync_peer_sharing(
                                    &app,
                                    &app.state::<AppState>(),
                                    &binding,
                                    values,
                                    revisions,
                                )
                                .await;
                            });
                        }
                    }
                    Action::Revoke => {
                        let app = app.clone();
                        let socket = socket.clone();
                        tauri::async_runtime::spawn(async move {
                            let state = app.state::<AppState>();
                            if commands::apply_peer_unbind(&app, &state, &binding).await {
                                send_packet(
                                    &socket,
                                    state
                                        .lan
                                        .link_packet(&binding, Action::Revoked, Uuid::nil()),
                                    address,
                                )
                                .await;
                            }
                        });
                    }
                    Action::Revoked => commands::acknowledge_unbind(&state, &binding).await,
                }
            }
            Packet::Notice { notice, signature } => {
                if notice.to != lan.device.id {
                    continue;
                }
                let (binding, port, share_input) = {
                    let store = state.store.lock().await;
                    (
                        store.value.peer_binding.clone(),
                        Port::from_config(&store.value.config),
                        store.value.sharing.input,
                    )
                };
                let Some(binding) = binding else {
                    continue;
                };
                if let Err(error) = notice.verify(lan.device.id, &binding, &signature) {
                    tracing::warn!(target: "screenswitch", event = "lan_notice_rejected", phase = ?notice.phase, reason = %error);
                    continue;
                }
                if notice.phase.is_reply() {
                    continue;
                }
                if !lan.accept_token(&binding, notice.token, Instant::now()) {
                    if let Ok(challenge) = lan.signed_reply_notice(
                        &binding,
                        notice.transition,
                        Phase::Challenge,
                        notice.side,
                        notice.nonce,
                        None,
                        false,
                        None,
                    ) {
                        let _ = socket.send_to(&challenge, address).await;
                    }
                    continue;
                }
                match notice.phase {
                    // No DDC lock here: both machines may be waiting for a reply.
                    Phase::Probe => {
                        if should_ignore_while_asleep(
                            notice.phase,
                            notice.side,
                            crate::system_wake::system_asleep(),
                        ) {
                            continue;
                        }
                        if port.is_some()
                            && !accept_claim(&state, &binding, &notice, SwitchKind::Manual)
                        {
                            if let Ok(reply) = lan.signed_reply_notice(
                                &binding,
                                notice.transition,
                                Phase::Busy,
                                notice.side,
                                notice.nonce,
                                None,
                                false,
                                None,
                            ) {
                                let _ = socket.send_to(&reply, address).await;
                            }
                            continue;
                        }
                        tracing::info!(target: "screenswitch", event = "signed_probe_received", transition = %notice.transition, configured = port.is_some());
                        // Only check the firewall when both sides share input.
                        // On Side::Local the responder is the one that will
                        // host Deskflow.
                        #[cfg(windows)]
                        let deskflow_firewall = if notice.share_input
                            && share_input
                            && notice.side == Side::Local
                            && port.is_some()
                        {
                            crate::permissions::deskflow_firewall_issue(&state).await
                        } else {
                            None
                        };
                        #[cfg(not(windows))]
                        let deskflow_firewall = None;
                        if let Ok(ready) = lan.signed_reply_notice(
                            &binding,
                            notice.transition,
                            Phase::Ready,
                            notice.side,
                            notice.nonce,
                            port,
                            share_input,
                            deskflow_firewall,
                        ) {
                            let _ = socket.send_to(&ready, address).await;
                        }
                    }
                    Phase::SyncProbe if notice.side == Side::Local => {
                        if should_ignore_while_asleep(
                            notice.phase,
                            notice.side,
                            crate::system_wake::system_asleep(),
                        ) {
                            continue;
                        }
                        let phase = if accept_claim(&state, &binding, &notice, SwitchKind::Wake) {
                            Phase::Ready
                        } else {
                            Phase::Busy
                        };
                        if let Ok(reply) = lan.signed_reply_notice(
                            &binding,
                            notice.transition,
                            phase,
                            Side::Local,
                            notice.nonce,
                            None,
                            false,
                            None,
                        ) {
                            let _ = socket.send_to(&reply, address).await;
                        }
                    }
                    Phase::SyncProbe => {}
                    Phase::Wake if notice.side == Side::Peer => {
                        let app = app.clone();
                        let socket = socket.clone();
                        tauri::async_runtime::spawn(async move {
                            let state = app.state::<AppState>();
                            let prepare = async {
                                let store = state.store.lock().await;
                                if store.value.peer_binding.as_ref() != Some(&binding)
                                    || notice.port.is_none()
                                    || Port::from_config(&store.value.config) != notice.port
                                {
                                    return false;
                                }
                                drop(store);
                                match crate::display_wake::prepare().await {
                                    Ok(()) => {
                                        tracing::info!(target: "screenswitch", event = "display_wake_prepared_for_peer", transition = %notice.transition);
                                        true
                                    }
                                    Err(_) => {
                                        tracing::warn!(target: "screenswitch", event = "display_wake_failed",
                                            transition = %notice.transition, peer = true);
                                        false
                                    }
                                }
                            };
                            if let Some(phase) =
                                state.lan.wake_reply(&notice, Instant::now(), prepare).await
                            {
                                if let Ok(reply) = state.lan.signed_reply_notice(
                                    &binding,
                                    notice.transition,
                                    phase,
                                    notice.side,
                                    notice.nonce,
                                    None,
                                    false,
                                    None,
                                ) {
                                    let _ = socket.send_to(&reply, address).await;
                                }
                                if phase == Phase::WakeReady {
                                    state.lan.sync_link_now(&state).await;
                                }
                            }
                        });
                    }
                    // Replies go to the requesting socket instead.
                    Phase::Challenge
                    | Phase::Ready
                    | Phase::Wake
                    | Phase::WakeReady
                    | Phase::WakeFailed
                    | Phase::Busy => {}
                    Phase::Waking
                    | Phase::Preview
                    | Phase::Cancel
                    | Phase::Applied
                    | Phase::Synced
                    | Phase::InputStatus
                    | Phase::Release => {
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

fn should_ignore_while_asleep(phase: Phase, side: Side, system_asleep: bool) -> bool {
    if !system_asleep {
        return false;
    }
    match phase {
        // A Wake-on-LAN Magic Packet wakes macOS into DarkWake without firing
        // NSWorkspaceDidWakeNotification, so `system_asleep` stays true until
        // `Phase::Wake` promotes the machine to a full user wake. Allow probes
        // targeting this machine (`Side::Peer`) while ignoring away-switches.
        Phase::Probe => side == Side::Local,
        Phase::SyncProbe => true,
        _ => false,
    }
}

fn accept_claim(
    state: &AppState,
    binding: &PeerBinding,
    notice: &Notice,
    kind: SwitchKind,
) -> bool {
    let now = Instant::now().into_std();
    let id = notice.transition;
    if !state.wake_sync.has_peer(id, now) && !state.lan.accept_ui_notice(notice) {
        return false;
    }
    state
        .wake_sync
        .reserve_peer(id, now, kind, binding.peer.id < state.lan.local().id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device() -> Lan {
        let path = std::env::temp_dir().join(format!("screenswitch-lan-{}.json", Uuid::new_v4()));
        let identity = DeviceIdentity::load_or_create(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        Lan::new(identity).unwrap()
    }

    pub(super) fn pair() -> (Lan, Lan, PeerBinding, PeerBinding) {
        let a = device();
        let b = device();
        let a_binding = PeerBinding::new(b.local().clone());
        let b_binding = PeerBinding::new(a.local().clone());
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
                to.room
                    .lock()
                    .unwrap()
                    .receive(message, from_address, true, bound, now)
            })
            .collect()
    }

    #[test]
    fn pairing_without_sources_requires_only_the_receiver_to_accept() {
        let (a, b, _, _) = pair();
        let a_addr = SocketAddr::from(([10, 1, 0, 1], PORT));
        let b_addr = SocketAddr::from(([10, 1, 0, 2], PORT));
        let now = Instant::now();
        a.room
            .lock()
            .unwrap()
            .begin(a.local().id, b.local().clone(), b_addr, now)
            .unwrap();
        assert!(a
            .room
            .lock()
            .unwrap()
            .begin(a.local().id, b.local().clone(), b_addr, now)
            .is_err());
        assert!(deliver_pairs(&a, &b, a_addr, b_addr, false, now).is_empty());
        assert!(deliver_pairs(&a, &b, a_addr, b_addr, false, now).is_empty());
        deliver_pairs(&b, &a, b_addr, a_addr, false, now);
        let attempt = a.room.lock().unwrap().outgoing(a.local())[0].0.clone();
        let mut bad_reveal = attempt.clone();
        bad_reveal.step = Step::Reveal {
            salt: Uuid::new_v4(),
        };
        b.room
            .lock()
            .unwrap()
            .receive(bad_reveal, a_addr, true, false, now);
        assert!(!b.room.lock().unwrap().pending().unwrap().can_accept);
        // Confirm may arrive before Reveal (UDP reordering); neither side
        // saves until the retry and explicit acceptance on the receiver.
        assert!(a.confirm(attempt.session).is_err());
        b.room.lock().unwrap().receive(
            Message::new(
                attempt.session,
                a.local().clone(),
                b.local().id,
                Step::Confirm { saved: false },
            ),
            a_addr,
            true,
            false,
            now,
        );
        deliver_pairs(&a, &b, a_addr, b_addr, false, now);
        assert!(!a.room.lock().unwrap().pending().unwrap().incoming);
        assert!(b.room.lock().unwrap().pending().unwrap().can_accept);
        assert!(!a.room.lock().unwrap().ready_to_save());
        assert!(!b.room.lock().unwrap().ready_to_save());
        b.confirm(attempt.session).unwrap();
        deliver_pairs(&b, &a, b_addr, a_addr, false, now);

        let directory = std::env::temp_dir().join(format!("screenswitch-pair-{}", Uuid::new_v4()));
        for (node, peer, name) in [(&a, &b, "left"), (&b, &a, "right")] {
            let mut store = crate::store::Store::load(directory.join(name)).unwrap();
            assert!(Port::from_config(&store.value.config).is_none());
            assert!(node.persist_pairing(&mut store));
            assert!(!node.persist_pairing(&mut store));
            let mut disk = crate::store::Store::load(directory.join(name)).unwrap();
            let saved = disk.value.peer_binding.as_ref().unwrap();
            assert!(saved.peer.same_identity(peer.local()));
            assert_eq!(saved.initiator, Some(a.local().id));
            assert_eq!(
                saved.local_is_left(node.local().id),
                node.local().id == a.local().id
            );
            let verified = disk.value.peer_binding.clone();
            disk.value.config.display_id = "monitor".into();
            disk.value.config.local_input = Some(15);
            disk.value.config.validate().unwrap();
            disk.save().unwrap();
            let updated = crate::store::Store::load(directory.join(name)).unwrap();
            assert_eq!(updated.value.peer_binding, verified);
            assert_eq!(Port::from_config(&updated.value.config).unwrap().value, 15);
            assert!(node.room.lock().unwrap().pending().is_none());
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn legacy_pairings_agree_on_overlay_order_without_rebinding() {
        let (a, b, ab, ba) = pair();
        assert!(ab.initiator.is_none() && ba.initiator.is_none());
        assert_ne!(
            ab.local_is_left(a.local().id),
            ba.local_is_left(b.local().id)
        );
    }

    #[test]
    fn pairing_declines_existing_bindings() {
        let (a, b, _, _) = pair();
        let a_addr = SocketAddr::from(([10, 1, 0, 1], PORT));
        let b_addr = SocketAddr::from(([10, 1, 0, 2], PORT));
        let now = Instant::now();
        a.room
            .lock()
            .unwrap()
            .begin(a.local().id, b.local().clone(), b_addr, now)
            .unwrap();
        let replies = deliver_pairs(&a, &b, a_addr, b_addr, true, now);
        assert!(matches!(
            replies.as_slice(),
            [Step::Reject {
                reason: Issue::Bound
            }]
        ));
        assert!(b.room.lock().unwrap().pending().is_none());
    }

    #[test]
    fn old_binding_keeps_the_verified_identity_not_the_duplicated_mapping() {
        let (_, _, binding, _) = pair();
        let mut old = serde_json::to_value(&binding).unwrap();
        old["displayId"] = serde_json::json!("monitor");
        old["ports"] = serde_json::json!({"protocol":"standard", "local":17, "peer":15});
        assert_eq!(serde_json::from_value::<PeerBinding>(old).unwrap(), binding);
    }

    #[test]
    fn notices_authenticate_the_bound_device_and_advertised_port() {
        let (a, b, a_binding, b_binding) = pair();
        let transition = Uuid::new_v4();
        let draft = a.build_request_notice(
            &a_binding,
            transition,
            Phase::Applied,
            Side::Local,
            None,
            false,
            None,
            None,
        );
        let packet = sign_notice_packet(&a.identity, draft).unwrap();
        let Packet::Notice { notice, signature } = read_packet(&packet).unwrap() else {
            panic!("missing notice")
        };
        assert!(notice.verify(b.local().id, &b_binding, &signature).is_ok());
        assert!(notice
            .verify(Uuid::new_v4(), &b_binding, &signature)
            .is_err());
        let mut wrong_key = b_binding.clone();
        wrong_key.peer.public_key = b.local().public_key.clone();
        assert!(notice.verify(b.local().id, &wrong_key, &signature).is_err());
        let mut sleep_status_tampered = notice.clone();
        sleep_status_tampered.display_asleep = !notice.display_asleep;
        assert!(sleep_status_tampered
            .verify(b.local().id, &b_binding, &signature)
            .is_err());
        let mut tampered = notice;
        tampered.port = Some(Port {
            protocol: InputProtocol::Standard,
            value: 17,
            label: None,
        });
        assert!(tampered
            .verify(b.local().id, &b_binding, &signature)
            .is_err());
    }

    #[test]
    fn notices_are_deduplicated_and_cannot_reopen_finished_transitions() {
        let (a, b, _, _) = pair();
        let now = Instant::now();
        let preview = Notice {
            from: a.local().id,
            to: b.local().id,
            transition: Uuid::new_v4(),
            nonce: Uuid::new_v4(),
            token: None,
            reply_to: None,
            issued_token: None,
            phase: Phase::Preview,
            share_input: false,
            deskflow_firewall: None,
            input_alert: None,
            display_asleep: false,
            wake: None,
            side: Side::Local,
            port: None,
        };
        let applied = Notice {
            nonce: Uuid::new_v4(),
            phase: Phase::Applied,
            ..preview.clone()
        };
        let next = Notice {
            transition: Uuid::new_v4(),
            nonce: Uuid::new_v4(),
            ..preview.clone()
        };
        let applied_next = Notice {
            nonce: Uuid::new_v4(),
            phase: Phase::Applied,
            ..next.clone()
        };
        let waking = Notice {
            nonce: Uuid::new_v4(),
            phase: Phase::Waking,
            ..preview.clone()
        };
        let cancel_next = Notice {
            nonce: Uuid::new_v4(),
            phase: Phase::Cancel,
            ..next.clone()
        };
        let release_after_applied = Notice {
            nonce: Uuid::new_v4(),
            phase: Phase::Release,
            ..applied.clone()
        };
        let mut cancelled = ReplayGuard::default();
        assert!(cancelled.accept(&cancel_next, now));
        assert!(!cancelled.accept(&applied_next, now));
        let mut guard = ReplayGuard::default();
        assert!(guard.accept(&waking, now));
        assert!(guard.accept(&preview, now));
        assert!(!guard.accept(&waking, now));
        assert!(!guard.accept(&preview, now));
        assert!(guard.accept(&applied, now));
        assert!(guard.accept(&release_after_applied, now));
        assert!(!guard.accept(&release_after_applied, now));
        assert!(guard.accept(&next, now)); // another switch in the same instant
        assert!(!guard.accept(&applied, now));
        assert!(guard.accept(&applied_next, now));
        assert!(!guard.accept(&next, now));
    }

    #[test]
    fn receiver_tokens_rotate_expire_and_scope_to_active_pairing() {
        let (_, _, mut a_binding, _) = pair();
        let mut ring = TokenRing::default();
        let start = Instant::now();
        let first = ring.issue(&a_binding, start);
        assert_eq!(
            ring.issue(&a_binding, start + Duration::from_secs(1)),
            first
        );
        let second = ring.issue(&a_binding, start + TOKEN_ROTATE);
        assert_ne!(second, first);
        assert!(ring.accept(&a_binding, Some(first), start + TOKEN_TTL));
        assert!(ring.accept(&a_binding, Some(second), start + TOKEN_TTL));
        assert!(!ring.accept(
            &a_binding,
            Some(first),
            start + TOKEN_TTL + Duration::from_millis(1)
        ));
        assert!(!ring.accept(&a_binding, None, start + TOKEN_TTL));
        assert!(!ring.accept(&a_binding, Some(Uuid::new_v4()), start + TOKEN_TTL));
        a_binding.pairing_id = Some(Uuid::new_v4());
        assert!(!ring.accept(&a_binding, Some(second), start + TOKEN_TTL));
    }

    #[tokio::test]
    async fn readiness_authenticates_the_windows_hosts_firewall_status() {
        use crate::permissions::DeskflowFirewallIssue as Firewall;
        let (a, b, a_binding, b_binding) = pair();
        let transition = Uuid::new_v4();
        let req_nonce = Uuid::new_v4();
        let packet = b
            .signed_reply_notice(
                &b_binding,
                transition,
                Phase::Ready,
                Side::Local,
                req_nonce,
                None,
                true,
                Some(Firewall::AuthorizationRequired),
            )
            .unwrap();
        let Packet::Notice {
            mut notice,
            signature,
        } = read_packet(&packet).unwrap()
        else {
            panic!("missing readiness response");
        };
        assert_eq!(notice.reply_to, Some(req_nonce));
        assert!(notice.issued_token.is_some());
        assert_eq!(
            notice.deskflow_firewall,
            Some(Firewall::AuthorizationRequired)
        );
        notice.verify(a.local().id, &a_binding, &signature).unwrap();
        notice.deskflow_firewall = None;
        assert!(notice.verify(a.local().id, &a_binding, &signature).is_err());
    }

    #[tokio::test]
    async fn wake_requires_a_signed_reply_for_the_matching_switch() {
        let (a, b, a_binding, b_binding) = pair();
        let transition = Uuid::new_v4();
        let port = Port {
            protocol: InputProtocol::Standard,
            value: 17,
            label: None,
        };
        let server = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let address = server.local_addr().unwrap();
        let reply = async {
            let mut bytes = [0; MAX_PACKET + 1];
            let (size, from) = server.recv_from(&mut bytes).await.unwrap();
            let Some(Packet::Notice { notice, signature }) = read_packet(&bytes[..size]) else {
                panic!("missing wake request");
            };
            notice.verify(b.local().id, &b_binding, &signature).unwrap();
            assert_eq!(notice.port, Some(port.clone()));
            assert_eq!(notice.phase, Phase::Wake);
            for (id, phase, side) in [
                (transition, Phase::Ready, Side::Peer),
                (Uuid::new_v4(), Phase::WakeReady, Side::Peer),
                (transition, Phase::WakeReady, Side::Local),
            ] {
                let invalid = b
                    .signed_reply_notice(
                        &b_binding,
                        id,
                        phase,
                        side,
                        notice.nonce,
                        None,
                        false,
                        None,
                    )
                    .unwrap();
                server.send_to(&invalid, from).await.unwrap();
            }
            let response = b
                .signed_reply_notice(
                    &b_binding,
                    transition,
                    Phase::WakeReady,
                    Side::Peer,
                    notice.nonce,
                    None,
                    false,
                    None,
                )
                .unwrap();
            let Some(Packet::Notice {
                notice: wake_ready, ..
            }) = read_packet(&response)
            else {
                panic!("missing wake response");
            };
            let unsigned = packet_bytes(Packet::Notice {
                notice: wake_ready,
                signature: "00".repeat(64),
            })
            .unwrap();
            server.send_to(&unsigned, from).await.unwrap();
            let refused = b
                .signed_reply_notice(
                    &b_binding,
                    transition,
                    Phase::WakeFailed,
                    Side::Peer,
                    notice.nonce,
                    None,
                    false,
                    None,
                )
                .unwrap();
            server.send_to(&refused, from).await.unwrap();
        };
        let (accepted, _) = tokio::time::timeout(Duration::from_secs(3), async {
            tokio::join!(
                a.wake_peer(&a_binding, address, transition, port.clone()),
                reply
            )
        })
        .await
        .unwrap();
        assert_eq!(accepted, Some(false));
    }

    #[tokio::test]
    async fn duplicate_wake_requests_resend_the_reply_without_waking_again() {
        let (a, b, a_binding, _) = pair();
        let request = a.build_request_notice(
            &a_binding,
            Uuid::new_v4(),
            Phase::Wake,
            Side::Peer,
            None,
            false,
            None,
            None,
        );
        let packet = sign_notice_packet(&a.identity, request).unwrap();
        let Some(Packet::Notice { notice, .. }) = read_packet(&packet) else {
            panic!("missing wake request");
        };
        let now = Instant::now();
        assert_eq!(
            b.wake_reply(&notice, now, async { true }).await,
            Some(Phase::WakeReady)
        );
        assert_eq!(
            b.wake_reply(&notice, now, async { panic!("duplicate wake") })
                .await,
            Some(Phase::WakeReady)
        );
        assert_eq!(
            b.wake_reply(&notice, now + GUARD_TTL + Duration::from_millis(1), async {
                false
            })
            .await,
            Some(Phase::WakeFailed)
        );
    }

    #[tokio::test]
    async fn handshake_authenticates_a_live_peer_even_without_a_source() {
        let (a, b, a_binding, b_binding) = pair();
        let stranger = device();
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
            notice.verify(b.local().id, &b_binding, &signature).unwrap();
            let stale = b
                .signed_reply_notice(
                    &b_binding,
                    Uuid::new_v4(),
                    Phase::Ready,
                    side,
                    notice.nonce,
                    None,
                    false,
                    None,
                )
                .unwrap();
            server.send_to(&stale, from).await.unwrap();
            let untrusted = stranger
                .signed_reply_notice(
                    &b_binding,
                    transition,
                    Phase::Ready,
                    side,
                    notice.nonce,
                    None,
                    false,
                    None,
                )
                .unwrap();
            server.send_to(&untrusted, from).await.unwrap();
        };
        let (ready, _) = tokio::join!(
            a.await_ready(&client, &destinations, &a_binding, transition, side, false),
            reply
        );
        assert!(ready.is_none());

        let transition = Uuid::new_v4();
        let reply = async {
            let mut bytes = [0; MAX_PACKET + 1];
            loop {
                let (size, from) = server.recv_from(&mut bytes).await.unwrap();
                let Some(Packet::Notice { notice, signature }) = read_packet(&bytes[..size]) else {
                    continue;
                };
                if notice.transition == transition
                    && notice.verify(b.local().id, &b_binding, &signature).is_ok()
                {
                    if !b.accept_token(&b_binding, notice.token, Instant::now()) {
                        let challenge = b
                            .signed_reply_notice(
                                &b_binding,
                                transition,
                                Phase::Challenge,
                                side,
                                notice.nonce,
                                None,
                                false,
                                None,
                            )
                            .unwrap();
                        server.send_to(&challenge, from).await.unwrap();
                        continue;
                    }
                    let bytes = b
                        .signed_reply_notice(
                            &b_binding,
                            transition,
                            Phase::Ready,
                            side,
                            notice.nonce,
                            None,
                            false,
                            None,
                        )
                        .unwrap();
                    server.send_to(&bytes, from).await.unwrap();
                    break;
                }
            }
        };
        let (ready, _) = tokio::time::timeout(Duration::from_secs(2), async {
            tokio::join!(
                a.await_ready(&client, &destinations, &a_binding, transition, side, true),
                reply
            )
        })
        .await
        .unwrap();
        let (sender, notice) = ready.unwrap();
        assert_eq!(sender, address);
        assert!(notice.port.is_none());
        assert!(a.peer_token(&a_binding, Instant::now()).is_some());
    }

    #[test]
    fn dark_wake_allows_incoming_switch_probe_while_blocking_away_probes() {
        assert!(!should_ignore_while_asleep(Phase::Probe, Side::Peer, false));
        assert!(!should_ignore_while_asleep(
            Phase::Probe,
            Side::Local,
            false
        ));
        assert!(!should_ignore_while_asleep(Phase::Probe, Side::Peer, true));
        assert!(should_ignore_while_asleep(Phase::Probe, Side::Local, true));
        assert!(should_ignore_while_asleep(
            Phase::SyncProbe,
            Side::Local,
            true
        ));
    }
}
