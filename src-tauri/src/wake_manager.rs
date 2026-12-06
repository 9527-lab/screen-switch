//! Wake-on-LAN capability detection, synced peer wake state,
//! Magic Packet dispatch, and verified post-wake recovery for Windows and macOS.

use crate::{
    commands::Side,
    lan::{Lan, Notice, PeerBinding},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    time::{Duration, Instant},
};
use tokio::net::UdpSocket;
use uuid::Uuid;

const MAX_ADAPTERS: usize = 4;
const WOL_RETRY_COUNT: u8 = 4;
const WOL_RETRY_INTERVAL: Duration = Duration::from_millis(1200);
const POST_RETRY_RECOVERY_WINDOW: Duration = Duration::from_secs(14);
const POLL_STEP: Duration = Duration::from_millis(400);
const WOL_PORTS: [u16; 2] = [9, 7];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WakeTargetNic {
    pub mac: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broadcast_v4: Option<Ipv4Addr>,
}

/// Synced capability and user toggle from the peer. Defaults to `enabled: false`
/// until the remote device publishes a signed enabled state.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PeerWakeState {
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub adapters: Vec<WakeTargetNic>,
}

impl PeerWakeState {
    pub fn valid(&self) -> bool {
        self.adapters.len() <= 8
            && self
                .adapters
                .iter()
                .all(|adapter| parse_mac(&adapter.mac).is_some())
    }
}

#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WolStatus {
    pub enabled: bool,
    pub network_ready: bool,
    pub nic_wake_disabled: bool,
    pub fast_startup_on: bool,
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

pub fn merge_peer_wake_state(
    existing: Option<&PeerWakeState>,
    incoming: PeerWakeState,
) -> PeerWakeState {
    let mut adapters: Vec<WakeTargetNic> = Vec::with_capacity(MAX_ADAPTERS);
    for mut adapter in incoming.adapters {
        if adapters.len() >= MAX_ADAPTERS {
            break;
        }
        let Some(bytes) = parse_mac(&adapter.mac) else {
            continue;
        };
        adapter.mac = format_mac(bytes);
        if !adapters.iter().any(|item| item.mac == adapter.mac) {
            adapters.push(adapter);
        }
    }
    if adapters.is_empty() {
        if let Some(prev) = existing {
            for old in &prev.adapters {
                if adapters.len() >= MAX_ADAPTERS {
                    break;
                }
                if let Some(bytes) = parse_mac(&old.mac) {
                    let mac = format_mac(bytes);
                    if !adapters.iter().any(|item| item.mac == mac) {
                        adapters.push(WakeTargetNic {
                            mac,
                            broadcast_v4: old.broadcast_v4,
                        });
                    }
                }
            }
        }
    }
    PeerWakeState {
        enabled: incoming.enabled && !adapters.is_empty(),
        adapters,
    }
}

pub fn broadcast_destinations(
    nic_broadcast: Option<Ipv4Addr>,
    local_broadcasts: &[Ipv4Addr],
) -> Vec<SocketAddr> {
    let mut ips = BTreeSet::new();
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

pub fn local_peer_wake_state(stored: &crate::store::Stored) -> PeerWakeState {
    #[cfg(any(windows, target_os = "macos"))]
    {
        if !stored.wol_enabled {
            return PeerWakeState::default();
        }
        let mut adapters = platform::cached_local_adapters();
        if adapters.is_empty() {
            adapters = stored.local_wake_adapters.clone();
        }
        PeerWakeState {
            enabled: !adapters.is_empty(),
            adapters,
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = stored;
        PeerWakeState::default()
    }
}

pub fn peer_can_wol(binding: &PeerBinding, wake: &PeerWakeState) -> bool {
    matches!(binding.peer.platform.as_str(), "win32" | "darwin")
        && wake.enabled
        && !wake.adapters.is_empty()
}

pub async fn wake_peer(
    lan: &Lan,
    binding: &PeerBinding,
    transition: Uuid,
    side: Side,
    share_input: bool,
    wake: &PeerWakeState,
) -> Option<(SocketAddr, Notice)> {
    if !peer_can_wol(binding, wake) {
        tracing::info!(
            target: "screenswitch",
            event = "wol_wake_skipped",
            %transition,
            peer_id = %binding.peer.id,
            enabled = wake.enabled,
            adapters = wake.adapters.len()
        );
        return None;
    }

    let redacted_targets: Vec<String> = wake.adapters.iter().map(|t| redact_mac(&t.mac)).collect();
    tracing::info!(
        target: "screenswitch",
        event = "wol_wake_started",
        %transition,
        peer_id = %binding.peer.id,
        targets = ?redacted_targets,
        retry_count = WOL_RETRY_COUNT,
        retry_interval_ms = WOL_RETRY_INTERVAL.as_millis() as u64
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

    for attempt in 1..=WOL_RETRY_COUNT {
        for adapter in &wake.adapters {
            let Some(mac_bytes) = parse_mac(&adapter.mac) else {
                continue;
            };
            let packet = build_magic_packet(mac_bytes);
            let destinations = broadcast_destinations(adapter.broadcast_v4, &local_broadcasts);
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
                dest_count = destinations.len(),
                sent_ok
            );
        }

        let wait_window = if attempt < WOL_RETRY_COUNT {
            WOL_RETRY_INTERVAL
        } else {
            POST_RETRY_RECOVERY_WINDOW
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
        attempts = WOL_RETRY_COUNT,
        elapsed_ms = started.elapsed().as_millis() as u64,
        reason = "peer_did_not_respond"
    );
    None
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) use platform::{inspect_wol_status, refresh_local_adapters};

#[cfg(windows)]
mod platform {
    use super::*;
    use std::collections::HashSet;
    use std::ffi::CStr;
    use std::sync::Mutex;
    use windows_sys::Win32::Foundation::{
        ERROR_BUFFER_OVERFLOW, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS,
    };
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GAA_FLAG_INCLUDE_PREFIX, IF_TYPE_ETHERNET_CSMACD,
        IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE,
        KEY_READ, REG_DWORD, REG_SZ,
    };

    const CACHE_TTL: Duration = Duration::from_secs(60);
    static ADAPTER_CACHE: Mutex<Option<(Instant, Vec<WakeTargetNic>)>> = Mutex::new(None);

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

    fn is_virtual_adapter_name(name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        lower.contains("vethernet")
            || lower.contains("hyper-v")
            || lower.contains("vmware")
            || lower.contains("virtualbox")
            || lower.contains("tailscale")
            || lower.contains("wireguard")
            || lower.contains("wintun")
            || lower.contains("tap-windows")
            || lower.contains("loopback")
    }

    pub(crate) fn refresh_local_adapters() -> Vec<WakeTargetNic> {
        let adapters: Vec<WakeTargetNic> = windows_ethernet_adapters()
            .into_iter()
            .map(|m| m.nic)
            .take(MAX_ADAPTERS)
            .collect();
        *ADAPTER_CACHE.lock().unwrap() = Some((Instant::now(), adapters.clone()));
        adapters
    }

    pub(crate) fn cached_local_adapters() -> Vec<WakeTargetNic> {
        if let Some((at, adapters)) = ADAPTER_CACHE.lock().unwrap().as_ref() {
            if at.elapsed() < CACHE_TTL {
                return adapters.clone();
            }
        }
        refresh_local_adapters()
    }

    pub(crate) fn inspect_wol_status(enabled: bool) -> WolStatus {
        let metas = windows_ethernet_adapters();
        let network_ready = !metas.is_empty();
        let guids: HashSet<String> = metas
            .into_iter()
            .map(|m| m.guid.to_ascii_lowercase())
            .collect();
        let (magic_enabled, pnp_enabled) = inspect_nic_registry(&guids);
        let fast_startup_on = inspect_fast_startup().unwrap_or(false);
        let nic_wake_disabled = magic_enabled == Some(false) || pnp_enabled == Some(false);
        WolStatus {
            enabled,
            network_ready,
            nic_wake_disabled,
            fast_startup_on,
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

    fn windows_ethernet_adapters() -> Vec<AdapterMeta> {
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
            if !matches!(adapter.IfType, IF_TYPE_ETHERNET_CSMACD | 117) {
                continue;
            }
            let desc = utf16_ptr_to_string(adapter.Description);
            let friendly = utf16_ptr_to_string(adapter.FriendlyName);
            if is_virtual_adapter_name(&desc) || is_virtual_adapter_name(&friendly) {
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
                nic: WakeTargetNic { mac, broadcast_v4 },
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

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use std::collections::HashMap;
    use std::ffi::CStr;
    use std::sync::Mutex;

    const CACHE_TTL: Duration = Duration::from_secs(60);
    const IFT_ETHER: u8 = 0x06;
    static ADAPTER_CACHE: Mutex<Option<(Instant, Vec<WakeTargetNic>)>> = Mutex::new(None);

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(super) struct MacHardwarePort {
        pub device: String,
        pub mac: String,
        pub is_wifi: bool,
        pub is_ethernet: bool,
    }

    pub(crate) fn refresh_local_adapters() -> Vec<WakeTargetNic> {
        let adapters = collect_macos_adapters();
        *ADAPTER_CACHE.lock().unwrap() = Some((Instant::now(), adapters.clone()));
        adapters
    }

    pub(crate) fn cached_local_adapters() -> Vec<WakeTargetNic> {
        if let Some((at, adapters)) = ADAPTER_CACHE.lock().unwrap().as_ref() {
            if at.elapsed() < CACHE_TTL {
                return adapters.clone();
            }
        }
        refresh_local_adapters()
    }

    pub(crate) fn inspect_wol_status(enabled: bool) -> WolStatus {
        let adapters = refresh_local_adapters();
        WolStatus {
            enabled,
            network_ready: !adapters.is_empty(),
            nic_wake_disabled: false,
            fast_startup_on: false,
        }
    }

    pub(super) fn is_physical_en_device(name: &str) -> bool {
        name.strip_prefix("en")
            .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|ch| ch.is_ascii_digit()))
    }

    pub(super) fn parse_hardware_ports(output: &str) -> Vec<MacHardwarePort> {
        let mut ports = Vec::new();
        let mut port_name: Option<String> = None;
        let mut device: Option<String> = None;
        let mut mac: Option<String> = None;

        let flush = |ports: &mut Vec<MacHardwarePort>,
                     port_name: &mut Option<String>,
                     device: &mut Option<String>,
                     mac: &mut Option<String>| {
            let (Some(name), Some(dev), Some(addr)) = (port_name.take(), device.take(), mac.take())
            else {
                return;
            };
            if !is_physical_en_device(&dev) {
                return;
            }
            let Some(bytes) = parse_mac(&addr) else {
                return;
            };
            let lower = name.to_ascii_lowercase();
            let is_wifi = lower.contains("wi-fi") || lower.contains("airport");
            let is_ethernet = !is_wifi
                && (lower.contains("ethernet") || lower.contains("lan") || lower.contains("usb"));
            ports.push(MacHardwarePort {
                device: dev,
                mac: format_mac(bytes),
                is_wifi,
                is_ethernet,
            });
        };

        for raw_line in output.lines() {
            let line = raw_line.trim();
            if line.is_empty() {
                flush(&mut ports, &mut port_name, &mut device, &mut mac);
                continue;
            }
            if let Some(value) = line.strip_prefix("Hardware Port:") {
                flush(&mut ports, &mut port_name, &mut device, &mut mac);
                port_name = Some(value.trim().to_string());
            } else if let Some(value) = line.strip_prefix("Device:") {
                device = Some(value.trim().to_string());
            } else if let Some(value) = line.strip_prefix("Ethernet Address:") {
                mac = Some(value.trim().to_string());
            }
        }
        flush(&mut ports, &mut port_name, &mut device, &mut mac);
        ports
    }

    fn collect_hardware_ports() -> Vec<MacHardwarePort> {
        let Ok(output) = std::process::Command::new("/usr/sbin/networksetup")
            .arg("-listallhardwareports")
            .output()
        else {
            return Vec::new();
        };
        if !output.status.success() {
            return Vec::new();
        }
        parse_hardware_ports(&String::from_utf8_lossy(&output.stdout))
    }

    fn collect_ifaddrs_en() -> (HashMap<String, String>, HashMap<String, Option<Ipv4Addr>>) {
        let mut link_macs = HashMap::new();
        let mut active_v4 = HashMap::new();
        let mut addrs: *mut libc::ifaddrs = std::ptr::null_mut();
        if unsafe { libc::getifaddrs(&mut addrs) } != 0 || addrs.is_null() {
            return (link_macs, active_v4);
        }

        let required_flags = (libc::IFF_UP | libc::IFF_RUNNING) as u32;
        let mut cursor = addrs;
        while !cursor.is_null() {
            let ifa = unsafe { &*cursor };
            cursor = ifa.ifa_next;
            if ifa.ifa_name.is_null()
                || ifa.ifa_addr.is_null()
                || (ifa.ifa_flags & required_flags) != required_flags
            {
                continue;
            }
            let Ok(name) = unsafe { CStr::from_ptr(ifa.ifa_name) }.to_str() else {
                continue;
            };
            if !is_physical_en_device(name) {
                continue;
            }
            let family = unsafe { (*ifa.ifa_addr).sa_family as i32 };
            if family == libc::AF_LINK {
                let sdl = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_dl) };
                let min_len =
                    std::mem::offset_of!(libc::sockaddr_dl, sdl_data) + sdl.sdl_nlen as usize + 6;
                if sdl.sdl_type == IFT_ETHER
                    && sdl.sdl_alen == 6
                    && (sdl.sdl_len as usize) >= min_len
                {
                    let mac_ptr =
                        unsafe { sdl.sdl_data.as_ptr().add(sdl.sdl_nlen as usize) as *const u8 };
                    let bytes: [u8; 6] = unsafe { std::slice::from_raw_parts(mac_ptr, 6) }
                        .try_into()
                        .unwrap_or([0; 6]);
                    let mac = format_mac(bytes);
                    if parse_mac(&mac).is_some() {
                        link_macs.insert(name.to_string(), mac);
                    }
                }
            } else if family == libc::AF_INET {
                let sin = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in) };
                let ip = Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                if ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() {
                    continue;
                }
                let broadcast_v4 = if !ifa.ifa_netmask.is_null()
                    && unsafe { (*ifa.ifa_netmask).sa_family as i32 == libc::AF_INET }
                {
                    let mask_sin = unsafe { &*(ifa.ifa_netmask as *const libc::sockaddr_in) };
                    let mask = u32::from_be(mask_sin.sin_addr.s_addr);
                    let addr_bits = u32::from_be(sin.sin_addr.s_addr);
                    (mask != 0 && mask != u32::MAX).then(|| Ipv4Addr::from(addr_bits | !mask))
                } else {
                    None
                };
                active_v4.entry(name.to_string()).or_insert(broadcast_v4);
            }
        }
        unsafe { libc::freeifaddrs(addrs) };
        (link_macs, active_v4)
    }

    fn push_unique(adapters: &mut Vec<WakeTargetNic>, mac: String, broadcast_v4: Option<Ipv4Addr>) {
        if adapters.len() >= MAX_ADAPTERS || parse_mac(&mac).is_none() {
            return;
        }
        if !adapters.iter().any(|item| item.mac == mac) {
            adapters.push(WakeTargetNic { mac, broadcast_v4 });
        }
    }

    fn collect_macos_adapters() -> Vec<WakeTargetNic> {
        let ports = collect_hardware_ports();
        let port_by_dev: HashMap<&str, &MacHardwarePort> =
            ports.iter().map(|p| (p.device.as_str(), p)).collect();
        let (link_macs, active_v4) = collect_ifaddrs_en();

        let mut active_devs: Vec<(&String, &Option<Ipv4Addr>)> = active_v4.iter().collect();
        // Prioritize wired Ethernet before Wi-Fi and sort by interface name deterministically.
        active_devs.sort_by_key(|(dev, _)| {
            let is_wifi = port_by_dev
                .get(dev.as_str())
                .is_some_and(|port| port.is_wifi);
            (is_wifi, (*dev).clone())
        });

        let mut adapters = Vec::with_capacity(MAX_ADAPTERS);
        for (dev, broadcast_v4) in active_devs {
            if let Some(mac) = link_macs.get(dev) {
                push_unique(&mut adapters, mac.clone(), *broadcast_v4);
            }
            // Also record factory hardware MAC in case macOS Private Wi-Fi Address rotated the link MAC.
            if let Some(port) = port_by_dev.get(dev.as_str()) {
                push_unique(&mut adapters, port.mac.clone(), *broadcast_v4);
            }
        }
        if adapters.is_empty() {
            for port in &ports {
                if port.is_ethernet {
                    push_unique(&mut adapters, port.mac.clone(), None);
                }
            }
        }
        adapters
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn parses_macos_hardware_ports_filtering_thunderbolt_and_bridge() {
            let sample = "\
Hardware Port: Ethernet Adapter (en3)
Device: en3
Ethernet Address: b2:4b:39:d7:44:50

Hardware Port: Thunderbolt Bridge
Device: bridge0
Ethernet Address: 36:19:2c:9c:3e:c0

Hardware Port: Wi-Fi
Device: en0
Ethernet Address: 3c:06:30:2d:cd:17

Hardware Port: Thunderbolt 1
Device: en1
Ethernet Address: 36:19:2c:9c:3e:c0
";
            let parsed = parse_hardware_ports(sample);
            assert_eq!(parsed.len(), 3);
            assert_eq!(parsed[0].device, "en3");
            assert!(parsed[0].is_ethernet);
            assert!(!parsed[0].is_wifi);
            assert_eq!(parsed[0].mac, "B2:4B:39:D7:44:50");
            assert_eq!(parsed[1].device, "en0");
            assert!(parsed[1].is_wifi);
            assert!(!parsed[1].is_ethernet);
            assert_eq!(parsed[2].device, "en1");
            assert!(!parsed[2].is_ethernet);
            assert!(!parsed[2].is_wifi);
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
    fn peer_wake_state_defaults_disabled_and_merges_verified_updates() {
        let default = PeerWakeState::default();
        assert!(!default.enabled);
        assert!(default.adapters.is_empty());

        let synced = merge_peer_wake_state(
            None,
            PeerWakeState {
                enabled: true,
                adapters: vec![WakeTargetNic {
                    mac: "02-11-22-33-44-55".into(),
                    broadcast_v4: Some(Ipv4Addr::new(192, 168, 1, 255)),
                }],
            },
        );
        assert!(synced.enabled);
        assert_eq!(synced.adapters[0].mac, "02:11:22:33:44:55");

        let toggled_off = merge_peer_wake_state(
            Some(&synced),
            PeerWakeState {
                enabled: false,
                adapters: Vec::new(),
            },
        );
        assert!(!toggled_off.enabled);
        assert_eq!(toggled_off.adapters[0].mac, "02:11:22:33:44:55");

        let re_enabled = merge_peer_wake_state(
            Some(&toggled_off),
            PeerWakeState {
                enabled: true,
                adapters: Vec::new(),
            },
        );
        assert!(re_enabled.enabled);
        assert_eq!(re_enabled.adapters[0].mac, "02:11:22:33:44:55");

        let no_mac = merge_peer_wake_state(
            None,
            PeerWakeState {
                enabled: true,
                adapters: Vec::new(),
            },
        );
        assert!(!no_mac.enabled);
    }

    #[test]
    fn supported_peers_with_enabled_mac_can_use_wol() {
        let mac = PeerWakeState {
            enabled: true,
            adapters: vec![WakeTargetNic {
                mac: "02:11:22:33:44:55".into(),
                broadcast_v4: None,
            }],
        };
        let win_binding = PeerBinding::new(crate::lan::LanDevice {
            id: Uuid::new_v4(),
            name: "win".into(),
            platform: "win32".into(),
            public_key: "a".repeat(64),
        });
        let mac_binding = PeerBinding::new(crate::lan::LanDevice {
            id: Uuid::new_v4(),
            name: "mac".into(),
            platform: "darwin".into(),
            public_key: "b".repeat(64),
        });
        let other_binding = PeerBinding::new(crate::lan::LanDevice {
            id: Uuid::new_v4(),
            name: "linux".into(),
            platform: "unsupported".into(),
            public_key: "c".repeat(64),
        });
        assert!(peer_can_wol(&win_binding, &mac));
        assert!(peer_can_wol(&mac_binding, &mac));
        assert!(!peer_can_wol(&other_binding, &mac));
        assert!(!peer_can_wol(&win_binding, &PeerWakeState::default()));
        assert!(!peer_can_wol(&mac_binding, &PeerWakeState::default()));
    }
}
