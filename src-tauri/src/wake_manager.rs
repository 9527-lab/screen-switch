//! Wake-on-LAN capability detection, wake-profile caching, Magic Packet dispatch,
//! and verified post-wake recovery for paired ScreenSwitch devices.

use crate::{
    commands::Side,
    lan::{Lan, Notice, PeerBinding},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::net::UdpSocket;
use uuid::Uuid;

const MAX_ADAPTERS: usize = 4;
const CAPABILITY_CACHE_TTL: Duration = Duration::from_secs(60);
const STATE_FRESH_MS: u64 = 86_400_000;
const POST_RETRY_RECOVERY_WINDOW: Duration = Duration::from_secs(12);
const POLL_STEP: Duration = Duration::from_millis(400);
const WOL_PORTS: [u16; 2] = [9, 7];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NicKind {
    Ethernet,
    Wifi,
    Other,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WolSupport {
    Supported,
    Conditional,
    Unsupported,
    #[default]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PeerPowerState {
    Online,
    Sleeping,
    Hibernating,
    PoweredOff,
    Disconnected,
    #[default]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WakeTargetNic {
    pub mac: String,
    pub kind: NicKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broadcast_v4: Option<Ipv4Addr>,
    #[serde(default)]
    pub active: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PeerWakeProfile {
    pub platform: String,
    pub support: WolSupport,
    pub adapters: Vec<WakeTargetNic>,
    pub updated_ms: u64,
}

impl PeerWakeProfile {
    pub fn valid(&self) -> bool {
        self.platform.chars().count() <= 32
            && !self.platform.chars().any(char::is_control)
            && self.adapters.len() <= 8
            && self
                .adapters
                .iter()
                .all(|adapter| parse_mac(&adapter.mac).is_some())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WolSettings {
    pub allow_wifi_wowlan: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_broadcast: Option<String>,
    pub retry_count: u8,
    pub retry_interval_ms: u64,
}

impl Default for WolSettings {
    fn default() -> Self {
        Self {
            allow_wifi_wowlan: false,
            custom_broadcast: None,
            retry_count: 3,
            retry_interval_ms: 1200,
        }
    }
}

impl WolSettings {
    pub fn normalized(&self) -> Self {
        let custom_broadcast = self
            .custom_broadcast
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .and_then(|value| value.parse::<Ipv4Addr>().ok())
            .map(|ip| ip.to_string());
        Self {
            allow_wifi_wowlan: self.allow_wifi_wowlan,
            custom_broadcast,
            retry_count: self.retry_count.clamp(1, 6),
            retry_interval_ms: self.retry_interval_ms.clamp(500, 5000),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WolCheckStatus {
    Ok,
    Warn,
    Manual,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WolCheckItem {
    pub id: String,
    pub status: WolCheckStatus,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalWolCapability {
    pub platform: String,
    pub support: WolSupport,
    pub adapters: Vec<WakeTargetNic>,
    pub checks: Vec<WolCheckItem>,
}

impl LocalWolCapability {
    pub fn to_profile(&self) -> PeerWakeProfile {
        PeerWakeProfile {
            platform: self.platform.clone(),
            support: self.support,
            adapters: self.adapters.clone(),
            updated_ms: now_ms(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WolStatusSnapshot {
    pub settings: WolSettings,
    pub local: LocalWolCapability,
}

static CAPABILITY_CACHE: Mutex<Option<(Instant, bool, LocalWolCapability)>> = Mutex::new(None);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn parse_mac(value: &str) -> Option<[u8; 6]> {
    let trimmed = value.trim();
    let separator = if trimmed.contains(':') {
        ':'
    } else if trimmed.contains('-') {
        '-'
    } else {
        return None;
    };
    let mut bytes = [0u8; 6];
    let mut parts = trimmed.split(separator);
    for slot in &mut bytes {
        let part = parts.next()?;
        if part.len() != 2 {
            return None;
        }
        *slot = u8::from_str_radix(part, 16).ok()?;
    }
    if parts.next().is_some() {
        return None;
    }
    // Reject zero, broadcast, and multicast-bit MAC addresses.
    if bytes == [0; 6] || bytes == [0xff; 6] || (bytes[0] & 0x01) != 0 {
        return None;
    }
    Some(bytes)
}

pub fn format_mac(bytes: [u8; 6]) -> String {
    format!(
        "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5]
    )
}

pub fn redact_mac(mac: &str) -> String {
    let Some(bytes) = parse_mac(mac) else {
        return "**:**:**:**:**:**".into();
    };
    format!(
        "{:02X}:{:02X}:**:**:**:{:02X}",
        bytes[0], bytes[1], bytes[5]
    )
}

pub fn build_magic_packet(mac: [u8; 6]) -> [u8; 102] {
    let mut packet = [0xffu8; 102];
    for chunk in packet[6..].chunks_exact_mut(6) {
        chunk.copy_from_slice(&mac);
    }
    packet
}

pub fn select_wake_adapters(
    profile: &PeerWakeProfile,
    allow_wifi_wowlan: bool,
) -> Vec<WakeTargetNic> {
    let mut filtered: Vec<WakeTargetNic> = profile
        .adapters
        .iter()
        .filter(|adapter| parse_mac(&adapter.mac).is_some())
        .filter(|adapter| adapter.kind != NicKind::Wifi || allow_wifi_wowlan)
        .cloned()
        .collect();
    filtered.sort_by_key(|adapter| (adapter.kind, !adapter.active));
    filtered
}

pub fn merge_wake_profile(
    existing: Option<&PeerWakeProfile>,
    mut incoming: PeerWakeProfile,
) -> PeerWakeProfile {
    let valid_incoming: Vec<WakeTargetNic> = incoming
        .adapters
        .into_iter()
        .filter_map(|mut adapter| {
            let bytes = parse_mac(&adapter.mac)?;
            adapter.mac = format_mac(bytes);
            Some(adapter)
        })
        .collect();
    if valid_incoming.is_empty() {
        if let Some(prev) = existing {
            incoming.adapters = prev.adapters.clone();
            if incoming.support == WolSupport::Unknown {
                incoming.support = prev.support;
            }
            return incoming;
        }
    }
    let mut merged = valid_incoming;
    if let Some(prev) = existing {
        for old in &prev.adapters {
            if merged.len() >= MAX_ADAPTERS {
                break;
            }
            let Some(old_bytes) = parse_mac(&old.mac) else {
                continue;
            };
            let normalized_mac = format_mac(old_bytes);
            if old.kind == NicKind::Ethernet && !merged.iter().any(|cur| cur.mac == normalized_mac)
            {
                let mut preserved = old.clone();
                preserved.mac = normalized_mac;
                preserved.active = false;
                merged.push(preserved);
            }
        }
    }
    merged.sort_by_key(|adapter| (adapter.kind, !adapter.active));
    merged.truncate(MAX_ADAPTERS);
    incoming.adapters = merged;
    incoming
}

pub fn broadcast_destinations(
    custom_broadcast: Option<&str>,
    nic_broadcast: Option<Ipv4Addr>,
    local_broadcasts: &[Ipv4Addr],
) -> Vec<SocketAddr> {
    let mut ips = BTreeSet::new();
    if let Some(custom) = custom_broadcast
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .and_then(|value| value.parse::<Ipv4Addr>().ok())
    {
        ips.insert(custom);
    }
    if let Some(broadcast) = nic_broadcast {
        ips.insert(broadcast);
    }
    for &ip in local_broadcasts {
        ips.insert(ip);
    }
    ips.insert(Ipv4Addr::BROADCAST);

    let mut destinations = Vec::with_capacity(ips.len() * WOL_PORTS.len());
    for ip in ips {
        for port in WOL_PORTS {
            destinations.push(SocketAddr::V4(SocketAddrV4::new(ip, port)));
        }
    }
    destinations
}

pub fn classify_peer_state(
    online: bool,
    reported: Option<PeerPowerState>,
    reported_ms: Option<u64>,
    recent_link_loss: bool,
    now_ms_value: u64,
) -> PeerPowerState {
    if online {
        return PeerPowerState::Online;
    }
    if let Some(state) = reported {
        if matches!(
            state,
            PeerPowerState::Sleeping | PeerPowerState::Hibernating | PeerPowerState::PoweredOff
        ) && reported_ms.is_some_and(|at| now_ms_value.saturating_sub(at) <= STATE_FRESH_MS)
        {
            return state;
        }
    }
    if recent_link_loss {
        return PeerPowerState::Disconnected;
    }
    PeerPowerState::Unknown
}

fn is_virtual_interface_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("lo")
        || lower.starts_with("utun")
        || lower.starts_with("awdl")
        || lower.starts_with("llw")
        || lower.starts_with("bridge")
        || lower.starts_with("gif")
        || lower.starts_with("stf")
        || lower.starts_with("anpi")
        || lower.starts_with("ap")
        || lower.starts_with("veth")
        || lower.contains("vethernet")
        || lower.contains("hyper-v")
        || lower.contains("vmware")
        || lower.contains("virtualbox")
        || lower.contains("tailscale")
        || lower.contains("wireguard")
        || lower.contains("wintun")
        || lower.contains("tap-windows")
}

fn local_v4_broadcast_ips() -> Vec<Ipv4Addr> {
    let mut ips = BTreeSet::new();
    for iface in if_addrs::get_if_addrs().unwrap_or_default() {
        if let if_addrs::IfAddr::V4(v4) = iface.addr {
            if let Some(broadcast) = v4.broadcast.filter(|b| !v4.ip.is_loopback() && *b != v4.ip) {
                ips.insert(broadcast);
            }
        }
    }
    ips.into_iter().collect()
}

pub fn refresh_local_capability(allow_wifi_wowlan: bool) -> LocalWolCapability {
    let cap = platform::inspect(allow_wifi_wowlan);
    let mut cache = CAPABILITY_CACHE.lock().unwrap();
    *cache = Some((Instant::now(), allow_wifi_wowlan, cap.clone()));
    cap
}

pub fn cached_local_capability(allow_wifi_wowlan: bool) -> LocalWolCapability {
    if let Some((at, cached_wifi, cap)) = CAPABILITY_CACHE.lock().unwrap().as_ref() {
        if *cached_wifi == allow_wifi_wowlan && at.elapsed() < CAPABILITY_CACHE_TTL {
            return cap.clone();
        }
    }
    refresh_local_capability(allow_wifi_wowlan)
}

pub fn cached_local_wake_profile(allow_wifi_wowlan: bool) -> PeerWakeProfile {
    cached_local_capability(allow_wifi_wowlan).to_profile()
}

pub fn peer_has_wake_targets(binding: &PeerBinding, allow_wifi_wowlan: bool) -> bool {
    binding
        .wake_profile
        .as_ref()
        .or(binding.peer.wake_profile.as_ref())
        .is_some_and(|profile| !select_wake_adapters(profile, allow_wifi_wowlan).is_empty())
}

pub async fn wake_peer(
    lan: &Lan,
    binding: &PeerBinding,
    transition: Uuid,
    side: Side,
    share_input: bool,
    settings: &WolSettings,
) -> Option<(SocketAddr, Notice)> {
    let settings = settings.normalized();
    if !binding.wol_enabled {
        tracing::info!(
            target: "screenswitch",
            event = "wol_wake_skipped",
            %transition,
            peer_id = %binding.peer.id,
            reason = "disabled"
        );
        return None;
    }
    let Some(profile) = binding
        .wake_profile
        .as_ref()
        .or(binding.peer.wake_profile.as_ref())
    else {
        tracing::warn!(
            target: "screenswitch",
            event = "wol_wake_skipped",
            %transition,
            peer_id = %binding.peer.id,
            reason = "missing_wake_profile"
        );
        return None;
    };
    let targets = select_wake_adapters(profile, settings.allow_wifi_wowlan);
    if targets.is_empty() {
        tracing::warn!(
            target: "screenswitch",
            event = "wol_wake_skipped",
            %transition,
            peer_id = %binding.peer.id,
            reason = "no_eligible_mac"
        );
        return None;
    }

    let redacted_targets: Vec<String> = targets.iter().map(|t| redact_mac(&t.mac)).collect();
    tracing::info!(
        target: "screenswitch",
        event = "wol_wake_started",
        %transition,
        peer_id = %binding.peer.id,
        power_state = ?binding.peer_power_state,
        targets = ?redacted_targets,
        retry_count = settings.retry_count,
        retry_interval_ms = settings.retry_interval_ms
    );

    let Ok(socket) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await else {
        tracing::warn!(
            target: "screenswitch",
            event = "wol_wake_failed",
            %transition,
            peer_id = %binding.peer.id,
            reason = "udp_bind_failed"
        );
        return None;
    };
    if let Err(error) = socket.set_broadcast(true) {
        tracing::warn!(
            target: "screenswitch",
            event = "wol_wake_failed",
            %transition,
            peer_id = %binding.peer.id,
            reason = "set_broadcast_failed",
            %error
        );
        return None;
    }

    let local_broadcasts = tokio::task::spawn_blocking(local_v4_broadcast_ips)
        .await
        .unwrap_or_default();
    let started = Instant::now();

    for attempt in 1..=settings.retry_count {
        for adapter in &targets {
            let Some(mac_bytes) = parse_mac(&adapter.mac) else {
                continue;
            };
            let packet = build_magic_packet(mac_bytes);
            let destinations = broadcast_destinations(
                settings.custom_broadcast.as_deref(),
                adapter.broadcast_v4,
                &local_broadcasts,
            );
            let mut sent_ok = 0usize;
            for dest in &destinations {
                if socket.send_to(&packet, dest).await.is_ok() {
                    sent_ok += 1;
                }
            }
            tracing::info!(
                target: "screenswitch",
                event = "wol_packet_sent",
                %transition,
                peer_id = %binding.peer.id,
                attempt,
                mac = %redact_mac(&adapter.mac),
                kind = ?adapter.kind,
                dest_count = destinations.len(),
                sent_ok
            );
        }

        let wait_window = if attempt < settings.retry_count {
            Duration::from_millis(settings.retry_interval_ms)
        } else {
            Duration::from_millis(settings.retry_interval_ms).max(POST_RETRY_RECOVERY_WINDOW)
        };
        let deadline = Instant::now() + wait_window;
        loop {
            if let Some(ready) = lan.ready_peer(binding, transition, side, share_input).await {
                tracing::info!(
                    target: "screenswitch",
                    event = "wol_peer_recovered",
                    %transition,
                    peer_id = %binding.peer.id,
                    attempts = attempt,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    peer_addr = %ready.0,
                    deskflow_firewall = ?ready.1.deskflow_firewall
                );
                return Some(ready);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            tokio::time::sleep(remaining.min(POLL_STEP)).await;
        }
    }

    tracing::warn!(
        target: "screenswitch",
        event = "wol_wake_failed",
        %transition,
        peer_id = %binding.peer.id,
        attempts = settings.retry_count,
        elapsed_ms = started.elapsed().as_millis() as u64,
        reason = "peer_did_not_respond"
    );
    None
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use std::collections::HashMap;
    use std::ffi::CStr;
    use std::process::Command;

    pub(super) fn inspect(allow_wifi_wowlan: bool) -> LocalWolCapability {
        let port_kinds = hardware_port_kinds();
        let ifaces = macos_interfaces(&port_kinds);
        let womp = pmset_womp();

        let has_ethernet = ifaces.iter().any(|n| n.kind == NicKind::Ethernet);
        let has_wifi = ifaces.iter().any(|n| n.kind == NicKind::Wifi);

        let mut checks = Vec::new();
        checks.push(WolCheckItem {
            id: "ethernetAdapter".into(),
            status: if has_ethernet {
                WolCheckStatus::Ok
            } else {
                WolCheckStatus::Warn
            },
        });
        if has_wifi {
            checks.push(WolCheckItem {
                id: "wifiAdapter".into(),
                status: if allow_wifi_wowlan {
                    WolCheckStatus::Warn
                } else {
                    WolCheckStatus::Ok
                },
            });
        }
        checks.push(WolCheckItem {
            id: "osWakeSetting".into(),
            status: match womp {
                Some(true) => WolCheckStatus::Ok,
                Some(false) => WolCheckStatus::Warn,
                None => WolCheckStatus::Manual,
            },
        });
        checks.push(WolCheckItem {
            id: "biosPcieWake".into(),
            status: WolCheckStatus::Manual,
        });

        let support = if has_ethernet && womp == Some(true) {
            WolSupport::Supported
        } else if has_ethernet || (allow_wifi_wowlan && has_wifi) {
            WolSupport::Conditional
        } else {
            WolSupport::Unsupported
        };

        LocalWolCapability {
            platform: crate::model::platform().to_owned(),
            support,
            adapters: ifaces,
            checks,
        }
    }

    fn hardware_port_kinds() -> HashMap<String, NicKind> {
        let mut map = HashMap::new();
        let Ok(output) = Command::new("/usr/sbin/networksetup")
            .arg("-listallhardwareports")
            .output()
        else {
            return map;
        };
        if !output.status.success() {
            return map;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let mut current_kind = NicKind::Other;
        for line in text.lines() {
            let line = line.trim();
            if let Some(port) = line.strip_prefix("Hardware Port:") {
                let lower = port.to_ascii_lowercase();
                current_kind = if lower.contains("wi-fi") || lower.contains("airport") {
                    NicKind::Wifi
                } else if lower.contains("ethernet")
                    || lower.contains("lan")
                    || lower.contains("usb 10/100")
                    || lower.contains("thunderbolt ethernet")
                {
                    NicKind::Ethernet
                } else {
                    NicKind::Other
                };
            } else if let Some(dev) = line.strip_prefix("Device:") {
                let dev = dev.trim().to_owned();
                if !dev.is_empty() {
                    map.insert(dev, current_kind);
                }
            }
        }
        map
    }

    fn pmset_womp() -> Option<bool> {
        let output = Command::new("/usr/bin/pmset").arg("-g").output().ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            if parts.next() == Some("womp") {
                if let Some(value) = parts.next() {
                    return match value {
                        "1" => Some(true),
                        "0" => Some(false),
                        _ => None,
                    };
                }
            }
        }
        None
    }

    fn macos_interfaces(port_kinds: &HashMap<String, NicKind>) -> Vec<WakeTargetNic> {
        let mut mac_map: HashMap<String, String> = HashMap::new();
        let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
        if unsafe { libc::getifaddrs(&mut head) } == 0 && !head.is_null() {
            let mut cursor = head;
            while !cursor.is_null() {
                let ifa = unsafe { &*cursor };
                if !ifa.ifa_name.is_null() && !ifa.ifa_addr.is_null() {
                    let name = unsafe { CStr::from_ptr(ifa.ifa_name) }
                        .to_string_lossy()
                        .into_owned();
                    if !is_virtual_interface_name(&name)
                        && unsafe { (*ifa.ifa_addr).sa_family as i32 } == libc::AF_LINK
                    {
                        let dl = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_dl) };
                        let nlen = dl.sdl_nlen as usize;
                        let alen = dl.sdl_alen as usize;
                        let sdl_len = dl.sdl_len as usize;
                        let header = std::mem::offset_of!(libc::sockaddr_dl, sdl_data);
                        if alen == 6 && sdl_len >= header + nlen + alen {
                            let data_ptr =
                                unsafe { (std::ptr::addr_of!(dl.sdl_data) as *const u8).add(nlen) };
                            let slice = unsafe { std::slice::from_raw_parts(data_ptr, 6) };
                            let bytes: [u8; 6] = slice.try_into().unwrap_or([0; 6]);
                            let mac_str = format_mac(bytes);
                            if parse_mac(&mac_str).is_some() {
                                mac_map.entry(name).or_insert(mac_str);
                            }
                        }
                    }
                }
                cursor = ifa.ifa_next;
            }
            unsafe { libc::freeifaddrs(head) };
        }

        let mut ip_map: HashMap<String, Ipv4Addr> = HashMap::new();
        for iface in if_addrs::get_if_addrs().unwrap_or_default() {
            if let if_addrs::IfAddr::V4(v4) = iface.addr {
                if !v4.ip.is_loopback() {
                    if let Some(broadcast) = v4.broadcast.filter(|b| *b != v4.ip) {
                        ip_map.entry(iface.name).or_insert(broadcast);
                    }
                }
            }
        }

        let mut list: Vec<WakeTargetNic> = mac_map
            .into_iter()
            .filter_map(|(name, mac)| {
                let kind = port_kinds.get(&name).copied().unwrap_or(NicKind::Other);
                if kind == NicKind::Other {
                    return None;
                }
                Some(WakeTargetNic {
                    mac,
                    kind,
                    broadcast_v4: ip_map.get(&name).copied(),
                    active: ip_map.contains_key(&name),
                })
            })
            .collect();
        list.sort_by_key(|adapter| (adapter.kind, !adapter.active));
        list.truncate(MAX_ADAPTERS);
        list
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::collections::HashSet;
    use std::ffi::CStr;
    use windows_sys::Win32::Foundation::{
        ERROR_BUFFER_OVERFLOW, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS,
    };
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GAA_FLAG_INCLUDE_PREFIX, IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211,
        IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE,
        KEY_READ, REG_DWORD, REG_SZ,
    };

    struct AdapterMeta {
        nic: WakeTargetNic,
        guid: String,
    }

    struct RegKey(HKEY);
    impl Drop for RegKey {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { RegCloseKey(self.0) };
            }
        }
    }

    pub(super) fn inspect(allow_wifi_wowlan: bool) -> LocalWolCapability {
        let metas = windows_adapters();
        let has_ethernet = metas.iter().any(|m| m.nic.kind == NicKind::Ethernet);
        let has_wifi = metas.iter().any(|m| m.nic.kind == NicKind::Wifi);
        let guids: HashSet<String> = metas.iter().map(|m| m.guid.to_ascii_lowercase()).collect();

        let (magic_enabled, pnp_enabled) = inspect_nic_registry(&guids);
        let fast_startup = inspect_fast_startup();

        let mut checks = Vec::new();
        checks.push(WolCheckItem {
            id: "ethernetAdapter".into(),
            status: if has_ethernet {
                WolCheckStatus::Ok
            } else {
                WolCheckStatus::Warn
            },
        });
        if has_wifi {
            checks.push(WolCheckItem {
                id: "wifiAdapter".into(),
                status: if allow_wifi_wowlan {
                    WolCheckStatus::Warn
                } else {
                    WolCheckStatus::Ok
                },
            });
        }
        checks.push(WolCheckItem {
            id: "nicDriverWake".into(),
            status: match (magic_enabled, pnp_enabled) {
                (Some(true), Some(true)) => WolCheckStatus::Ok,
                (Some(false), _) | (_, Some(false)) => WolCheckStatus::Warn,
                _ => WolCheckStatus::Manual,
            },
        });
        checks.push(WolCheckItem {
            id: "fastStartup".into(),
            status: match fast_startup {
                Some(false) => WolCheckStatus::Ok,
                Some(true) => WolCheckStatus::Warn,
                None => WolCheckStatus::Manual,
            },
        });
        checks.push(WolCheckItem {
            id: "biosPcieWake".into(),
            status: WolCheckStatus::Manual,
        });

        let has_driver_block = magic_enabled == Some(false) || pnp_enabled == Some(false);
        let support = if has_ethernet && !has_driver_block && fast_startup != Some(true) {
            WolSupport::Supported
        } else if has_ethernet || (allow_wifi_wowlan && has_wifi) {
            WolSupport::Conditional
        } else {
            WolSupport::Unsupported
        };

        let mut adapters: Vec<WakeTargetNic> = metas.into_iter().map(|m| m.nic).collect();
        adapters.sort_by_key(|adapter| (adapter.kind, !adapter.active));
        adapters.truncate(MAX_ADAPTERS);

        LocalWolCapability {
            platform: crate::model::platform().to_owned(),
            support,
            adapters,
            checks,
        }
    }

    fn utf16_ptr_to_string(ptr: *const u16) -> String {
        if ptr.is_null() {
            return String::new();
        }
        let mut len = 0usize;
        unsafe {
            while *ptr.add(len) != 0 {
                len += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
        }
    }

    fn windows_adapters() -> Vec<AdapterMeta> {
        let mut size = 16_384u32;
        let mut buffer = vec![0u8; size as usize];
        let mut result = unsafe {
            GetAdaptersAddresses(
                AF_INET as u32,
                GAA_FLAG_INCLUDE_PREFIX,
                std::ptr::null(),
                buffer.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH,
                &mut size,
            )
        };
        if result == ERROR_BUFFER_OVERFLOW && size > 0 {
            buffer.resize(size as usize, 0);
            result = unsafe {
                GetAdaptersAddresses(
                    AF_INET as u32,
                    GAA_FLAG_INCLUDE_PREFIX,
                    std::ptr::null(),
                    buffer.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH,
                    &mut size,
                )
            };
        }
        if result != ERROR_SUCCESS {
            return Vec::new();
        }

        let mut list = Vec::new();
        let mut cursor = buffer.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !cursor.is_null() {
            let adapter = unsafe { &*cursor };
            cursor = adapter.Next;
            if adapter.PhysicalAddressLength != 6 {
                continue;
            }
            let kind = match adapter.IfType {
                IF_TYPE_ETHERNET_CSMACD | 117 => NicKind::Ethernet,
                IF_TYPE_IEEE80211 => NicKind::Wifi,
                _ => continue,
            };
            let desc = utf16_ptr_to_string(adapter.Description);
            let friendly = utf16_ptr_to_string(adapter.FriendlyName);
            if is_virtual_interface_name(&desc) || is_virtual_interface_name(&friendly) {
                continue;
            }
            let bytes: [u8; 6] = adapter.PhysicalAddress[..6].try_into().unwrap_or([0; 6]);
            let mac = format_mac(bytes);
            if parse_mac(&mac).is_none() {
                continue;
            }
            let guid = if adapter.AdapterName.is_null() {
                String::new()
            } else {
                unsafe { CStr::from_ptr(adapter.AdapterName as *const i8) }
                    .to_string_lossy()
                    .into_owned()
            };
            let mut broadcast_v4 = None;
            let mut unicast = adapter.FirstUnicastAddress;
            while !unicast.is_null() {
                let u = unsafe { &*unicast };
                unicast = u.Next;
                if !u.Address.lpSockaddr.is_null()
                    && unsafe { (*u.Address.lpSockaddr).sa_family == AF_INET }
                    && (1..=31).contains(&u.OnLinkPrefixLength)
                {
                    let sin = unsafe { &*(u.Address.lpSockaddr as *const SOCKADDR_IN) };
                    let addr_bits = u32::from_be(unsafe { sin.sin_addr.S_un.S_addr });
                    let mask = !0u32 << (32 - u.OnLinkPrefixLength as u32);
                    let ip = Ipv4Addr::from(addr_bits);
                    if !ip.is_loopback() && !ip.is_link_local() {
                        broadcast_v4 = Some(Ipv4Addr::from(addr_bits | !mask));
                        break;
                    }
                }
            }
            list.push(AdapterMeta {
                nic: WakeTargetNic {
                    mac,
                    kind,
                    broadcast_v4,
                    active: adapter.OperStatus == IfOperStatusUp,
                },
                guid,
            });
        }
        list
    }

    fn wide_null(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn reg_open(parent: HKEY, subkey: &str) -> Option<RegKey> {
        let subkey_w = wide_null(subkey);
        let mut handle: HKEY = std::ptr::null_mut();
        let rc = unsafe { RegOpenKeyExW(parent, subkey_w.as_ptr(), 0, KEY_READ, &mut handle) };
        (rc == ERROR_SUCCESS && !handle.is_null()).then_some(RegKey(handle))
    }

    fn reg_query_string(key: HKEY, name: &str) -> Option<String> {
        let name_w = wide_null(name);
        let mut ty = 0u32;
        let mut bytes = [0u8; 512];
        let mut len = bytes.len() as u32;
        let rc = unsafe {
            RegQueryValueExW(
                key,
                name_w.as_ptr(),
                std::ptr::null(),
                &mut ty,
                bytes.as_mut_ptr(),
                &mut len,
            )
        };
        if rc != ERROR_SUCCESS || ty != REG_SZ || len < 2 {
            return None;
        }
        let u16_len = (len as usize) / 2;
        let words: Vec<u16> = bytes[..u16_len * 2]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&w| w != 0)
            .collect();
        Some(String::from_utf16_lossy(&words))
    }

    fn reg_query_dword(key: HKEY, name: &str) -> Option<u32> {
        let name_w = wide_null(name);
        let mut ty = 0u32;
        let mut val = 0u32;
        let mut len = 4u32;
        let rc = unsafe {
            RegQueryValueExW(
                key,
                name_w.as_ptr(),
                std::ptr::null(),
                &mut ty,
                (&mut val as *mut u32) as *mut u8,
                &mut len,
            )
        };
        (rc == ERROR_SUCCESS && ty == REG_DWORD && len == 4).then_some(val)
    }

    fn inspect_nic_registry(guids: &HashSet<String>) -> (Option<bool>, Option<bool>) {
        if guids.is_empty() {
            return (None, None);
        }
        let Some(class_key) = reg_open(
            HKEY_LOCAL_MACHINE,
            r"SYSTEM\CurrentControlSet\Control\Class\{4d36e972-e325-11ce-bfc1-08002be10318}",
        ) else {
            return (None, None);
        };
        let mut any_magic_ok = None;
        let mut any_pnp_ok = None;
        let mut index = 0u32;
        loop {
            let mut subkey_buf = [0u16; 128];
            let mut subkey_len = subkey_buf.len() as u32;
            let rc = unsafe {
                RegEnumKeyExW(
                    class_key.0,
                    index,
                    subkey_buf.as_mut_ptr(),
                    &mut subkey_len,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if rc == ERROR_NO_MORE_ITEMS {
                break;
            }
            index += 1;
            if rc != ERROR_SUCCESS {
                continue;
            }
            let subname = String::from_utf16_lossy(&subkey_buf[..subkey_len as usize]);
            let Some(subkey) = reg_open(class_key.0, &subname) else {
                continue;
            };
            let Some(instance_id) = reg_query_string(subkey.0, "NetCfgInstanceId") else {
                continue;
            };
            if !guids.contains(&instance_id.to_ascii_lowercase()) {
                continue;
            }
            if let Some(magic) = reg_query_string(subkey.0, "*WakeOnMagicPacket")
                .and_then(|s| s.trim().parse::<u32>().ok())
                .or_else(|| reg_query_dword(subkey.0, "*WakeOnMagicPacket"))
            {
                any_magic_ok = Some(any_magic_ok.unwrap_or(false) || magic == 1);
            }
            if let Some(pnp) = reg_query_dword(subkey.0, "PnPCapabilities") {
                // Bit 0x100 suppresses wake on device; 0x18 means power-manage without disabling wake.
                let disabled = (pnp & 0x100) != 0 || ((pnp & 0x10) != 0 && (pnp & 0x08) == 0);
                any_pnp_ok = Some(any_pnp_ok.unwrap_or(false) || !disabled);
            }
        }
        (any_magic_ok, any_pnp_ok)
    }

    fn inspect_fast_startup() -> Option<bool> {
        let key = reg_open(
            HKEY_LOCAL_MACHINE,
            r"SYSTEM\CurrentControlSet\Control\Session Manager\Power",
        )?;
        reg_query_dword(key.0, "HiberbootEnabled").map(|v| v != 0)
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod platform {
    use super::*;

    pub(super) fn inspect(_allow_wifi_wowlan: bool) -> LocalWolCapability {
        LocalWolCapability {
            platform: crate::model::platform().to_owned(),
            support: WolSupport::Unknown,
            adapters: Vec::new(),
            checks: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_redact_mac_validates_unicast_hardware_addresses() {
        assert_eq!(
            parse_mac("aa-bb-cc-dd-ee-ff"),
            Some([0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff])
        );
        assert_eq!(parse_mac("00:00:00:00:00:00"), None);
        assert_eq!(parse_mac("FF:FF:FF:FF:FF:FF"), None);
        assert_eq!(parse_mac("01:00:5e:00:00:01"), None);
        assert_eq!(redact_mac("AA:BB:CC:DD:EE:FF"), "AA:BB:**:**:**:FF");
        assert_eq!(redact_mac("invalid"), "**:**:**:**:**:**");
    }

    #[test]
    fn magic_packet_has_sync_header_and_sixteen_mac_copies() {
        let mac = [0x10, 0x22, 0x33, 0x44, 0x55, 0x66];
        let packet = build_magic_packet(mac);
        assert_eq!(&packet[..6], &[0xff; 6]);
        for chunk in packet[6..].chunks_exact(6) {
            assert_eq!(chunk, &mac);
        }
    }

    #[test]
    fn adapter_selection_prefers_ethernet_and_gates_wifi_on_setting() {
        let profile = PeerWakeProfile {
            platform: "windows".into(),
            support: WolSupport::Supported,
            adapters: vec![
                WakeTargetNic {
                    mac: "12:34:56:78:9A:BC".into(),
                    kind: NicKind::Wifi,
                    broadcast_v4: Some(Ipv4Addr::new(192, 168, 1, 255)),
                    active: true,
                },
                WakeTargetNic {
                    mac: "02:11:22:33:44:55".into(),
                    kind: NicKind::Ethernet,
                    broadcast_v4: None,
                    active: false,
                },
                WakeTargetNic {
                    mac: "04:11:22:33:44:55".into(),
                    kind: NicKind::Ethernet,
                    broadcast_v4: Some(Ipv4Addr::new(192, 168, 1, 255)),
                    active: true,
                },
            ],
            updated_ms: 1,
        };
        let wired_only = select_wake_adapters(&profile, false);
        assert_eq!(wired_only.len(), 2);
        assert_eq!(wired_only[0].mac, "04:11:22:33:44:55");
        assert_eq!(wired_only[1].mac, "02:11:22:33:44:55");

        let with_wifi = select_wake_adapters(&profile, true);
        assert_eq!(with_wifi.len(), 3);
        assert_eq!(with_wifi[2].kind, NicKind::Wifi);
    }

    #[test]
    fn merge_wake_profile_preserves_last_valid_mac_when_update_is_empty() {
        let existing = PeerWakeProfile {
            platform: "windows".into(),
            support: WolSupport::Supported,
            adapters: vec![WakeTargetNic {
                mac: "02:AA:BB:CC:DD:EE".into(),
                kind: NicKind::Ethernet,
                broadcast_v4: Some(Ipv4Addr::new(192, 168, 10, 255)),
                active: true,
            }],
            updated_ms: 100,
        };
        let merged = merge_wake_profile(
            Some(&existing),
            PeerWakeProfile {
                platform: "windows".into(),
                support: WolSupport::Unknown,
                adapters: Vec::new(),
                updated_ms: 200,
            },
        );
        assert_eq!(merged.adapters.len(), 1);
        assert_eq!(merged.adapters[0].mac, "02:AA:BB:CC:DD:EE");
        assert_eq!(merged.support, WolSupport::Supported);
    }

    #[test]
    fn wol_settings_clamp_retries_and_validate_custom_broadcast() {
        let normalized = WolSettings {
            allow_wifi_wowlan: true,
            custom_broadcast: Some(" 192.168.50.255 ".into()),
            retry_count: 20,
            retry_interval_ms: 100,
        }
        .normalized();
        assert_eq!(normalized.retry_count, 6);
        assert_eq!(normalized.retry_interval_ms, 500);
        assert_eq!(
            normalized.custom_broadcast.as_deref(),
            Some("192.168.50.255")
        );

        let invalid_broadcast = WolSettings {
            custom_broadcast: Some("not-an-ip".into()),
            retry_count: 0,
            retry_interval_ms: 99_000,
            ..WolSettings::default()
        }
        .normalized();
        assert_eq!(invalid_broadcast.retry_count, 1);
        assert_eq!(invalid_broadcast.retry_interval_ms, 5000);
        assert_eq!(invalid_broadcast.custom_broadcast, None);
    }

    #[test]
    fn classify_peer_state_distinguishes_sleep_poweroff_disconnect_and_unknown() {
        assert_eq!(
            classify_peer_state(true, Some(PeerPowerState::Sleeping), Some(100), true, 200),
            PeerPowerState::Online
        );
        assert_eq!(
            classify_peer_state(false, Some(PeerPowerState::Sleeping), Some(100), true, 200),
            PeerPowerState::Sleeping
        );
        assert_eq!(
            classify_peer_state(
                false,
                Some(PeerPowerState::PoweredOff),
                Some(100),
                false,
                200
            ),
            PeerPowerState::PoweredOff
        );
        assert_eq!(
            classify_peer_state(false, None, None, true, 200),
            PeerPowerState::Disconnected
        );
        assert_eq!(
            classify_peer_state(
                false,
                Some(PeerPowerState::Sleeping),
                Some(1),
                false,
                1 + STATE_FRESH_MS + 1
            ),
            PeerPowerState::Unknown
        );
    }
}
