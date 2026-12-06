use crate::{
    commands::Side,
    ddc::Profile,
    lan::{PeerBinding, PeerInput, RevokedBinding},
    model::Config,
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SharingSettings {
    pub input: bool,
    pub clipboard: bool,
    pub diagnostics: bool,
}

impl Default for SharingSettings {
    fn default() -> Self {
        Self {
            input: true,
            clipboard: true,
            diagnostics: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SharingSetting {
    Input,
    Clipboard,
    Diagnostics,
}

impl SharingSetting {
    fn sync_index(self) -> Option<usize> {
        match self {
            Self::Input => Some(0),
            Self::Clipboard => Some(1),
            // A peer must not be able to opt the local device into logging.
            Self::Diagnostics => None,
        }
    }

    fn value(self, settings: &mut SharingSettings) -> &mut bool {
        match self {
            Self::Input => &mut settings.input,
            Self::Clipboard => &mut settings.clipboard,
            Self::Diagnostics => &mut settings.diagnostics,
        }
    }
}

/// A revision is ordered by counter, then author to break concurrent edits.
/// Each switch has its own revision so unrelated changes do not overwrite it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SharingRevisions([Option<(u64, uuid::Uuid)>; 2]);

impl SharingRevisions {
    pub(crate) fn authored_by(self, local: uuid::Uuid) -> Option<Self> {
        let authored = Self(
            self.0
                .map(|revision| revision.filter(|&(_, author)| author == local)),
        );
        (authored != Self::default()).then_some(authored)
    }

    pub(crate) fn merge(
        &mut self,
        settings: &mut SharingSettings,
        peer: uuid::Uuid,
        other: Self,
        mut values: SharingSettings,
    ) {
        for (i, setting) in [SharingSetting::Input, SharingSetting::Clipboard]
            .into_iter()
            .enumerate()
        {
            if other.0[i] > self.0[i]
                && other.0[i].is_some_and(|(n, author)| n != 0 && author == peer)
            {
                self.0[i] = other.0[i];
                *setting.value(settings) = *setting.value(&mut values);
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CachedPeerInput {
    binding: PeerBinding,
    input: PeerInput,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CachedPeerWake {
    binding: PeerBinding,
    wake: crate::wake_manager::PeerWakeState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SwitchRecord {
    pub(crate) side: Side,
    pub(crate) transition: Uuid,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Stored {
    pub version: u32,
    pub config: Config,
    pub display_name: String,
    pub shortcut_enabled: bool,
    #[cfg(target_os = "macos")]
    pub reverse_mouse_scroll: bool,
    #[cfg(target_os = "macos")]
    pub macos_key_map_enabled: bool,
    #[cfg(target_os = "macos")]
    pub macos_key_map: crate::sharing::MacosKeyMap,
    pub profiles: Vec<Profile>,
    pub peer_binding: Option<PeerBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) last_switch: Option<SwitchRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cached_peer_input: Option<CachedPeerInput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cached_peer_wake: Option<CachedPeerWake>,
    pub sharing: SharingSettings,
    pub(crate) sharing_revisions: SharingRevisions,
    pub(crate) revoked_bindings: Vec<RevokedBinding>,
    #[serde(default = "default_locale")]
    pub locale: String,
    #[cfg(windows)]
    pub wol_enabled: bool,
    #[cfg(windows)]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub local_wake_adapters: Vec<crate::wake_manager::WakeTargetNic>,
}

fn default_locale() -> String {
    "zh-CN".into()
}

impl Default for Stored {
    fn default() -> Self {
        Self {
            version: 1,
            config: Config::default(),
            display_name: String::new(),
            shortcut_enabled: true,
            #[cfg(target_os = "macos")]
            reverse_mouse_scroll: true,
            #[cfg(target_os = "macos")]
            macos_key_map_enabled: true,
            #[cfg(target_os = "macos")]
            macos_key_map: crate::sharing::MacosKeyMap::default(),
            profiles: vec![],
            peer_binding: None,
            last_switch: None,
            cached_peer_input: None,
            cached_peer_wake: None,
            sharing: SharingSettings::default(),
            sharing_revisions: SharingRevisions::default(),
            revoked_bindings: vec![],
            locale: default_locale(),
            #[cfg(windows)]
            wol_enabled: true,
            #[cfg(windows)]
            local_wake_adapters: Vec::new(),
        }
    }
}

pub struct Store {
    directory: PathBuf,
    pub value: Stored,
}

impl Store {
    pub fn load(directory: PathBuf) -> Result<Self> {
        fs::create_dir_all(&directory)
            .with_context(|| format!("无法创建配置目录 {}", directory.display()))?;
        let path = directory.join("settings.json");
        let value = if path.is_file() {
            let bytes = fs::read(&path).with_context(|| "无法读取配置文件")?;
            serde_json::from_slice(&bytes).unwrap_or_default()
        } else {
            Stored::default()
        };
        Ok(Self { directory, value })
    }

    pub fn save(&self) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(&self.value).context("无法序列化配置")?;
        atomic_write(&self.directory.join("settings.json"), &bytes)
    }

    /// For display only; never use this snapshot to decide whether a peer is online or ready.
    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn cached_peer_input(&self, binding: &PeerBinding) -> Option<&PeerInput> {
        self.value
            .cached_peer_input
            .as_ref()
            .filter(|cached| cached.binding.same_pairing(binding))
            .map(|cached| &cached.input)
    }

    /// Called only after verifying the signature and consuming a fresh heartbeat challenge.
    pub(crate) fn cache_verified_peer_input(
        &mut self,
        binding: &PeerBinding,
        input: PeerInput,
    ) -> Result<()> {
        if !self
            .value
            .peer_binding
            .as_ref()
            .is_some_and(|current| current.same_pairing(binding))
            || self
                .value
                .cached_peer_input
                .as_ref()
                .is_some_and(|cached| cached.binding.same_pairing(binding) && cached.input == input)
        {
            return Ok(());
        }
        let previous = self.value.cached_peer_input.replace(CachedPeerInput {
            binding: binding.clone(),
            input,
        });
        if let Err(error) = self.save() {
            self.value.cached_peer_input = previous;
            return Err(error);
        }
        Ok(())
    }

    pub(crate) fn peer_wake(&self, binding: &PeerBinding) -> crate::wake_manager::PeerWakeState {
        self.value
            .cached_peer_wake
            .as_ref()
            .filter(|cached| cached.binding.same_pairing(binding))
            .map(|cached| cached.wake.clone())
            .unwrap_or_default()
    }

    /// Called only after verifying the peer signature. Returns `Ok(true)` if the
    /// cached Wake-on-LAN state changed and was saved.
    pub(crate) fn cache_verified_peer_wake(
        &mut self,
        binding: &PeerBinding,
        wake: crate::wake_manager::PeerWakeState,
    ) -> Result<bool> {
        if !self
            .value
            .peer_binding
            .as_ref()
            .is_some_and(|current| current.same_pairing(binding))
        {
            return Ok(false);
        }
        let existing = self
            .value
            .cached_peer_wake
            .as_ref()
            .filter(|cached| cached.binding.same_pairing(binding))
            .map(|cached| &cached.wake);
        let merged = crate::wake_manager::merge_peer_wake_state(existing, wake);
        if existing == Some(&merged) {
            return Ok(false);
        }
        let previous = self.value.cached_peer_wake.replace(CachedPeerWake {
            binding: binding.clone(),
            wake: merged,
        });
        if let Err(error) = self.save() {
            self.value.cached_peer_wake = previous;
            return Err(error);
        }
        Ok(true)
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn set_reverse_mouse_scroll(&mut self, enabled: bool) -> Result<(), String> {
        if !self.value.sharing.input {
            return Err("reverseMouseScrollNeedsSharing".into());
        }
        let previous = std::mem::replace(&mut self.value.reverse_mouse_scroll, enabled);
        if let Err(error) = self.save() {
            self.value.reverse_mouse_scroll = previous;
            return Err(format!("{error:#}"));
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn set_macos_key_map(
        &mut self,
        enabled: bool,
        key_map: crate::sharing::MacosKeyMap,
    ) -> Result<(), String> {
        if !self.value.sharing.input {
            return Err("macosKeyMapNeedsSharing".into());
        }
        let previous = (self.value.macos_key_map_enabled, self.value.macos_key_map);
        self.value.macos_key_map_enabled = enabled;
        self.value.macos_key_map = key_map;
        if let Err(error) = self.save() {
            (self.value.macos_key_map_enabled, self.value.macos_key_map) = previous;
            return Err(format!("{error:#}"));
        }
        Ok(())
    }

    #[cfg(windows)]
    pub(crate) fn set_wol_enabled(&mut self, enabled: bool) -> Result<(), String> {
        let previous = std::mem::replace(&mut self.value.wol_enabled, enabled);
        if let Err(error) = self.save() {
            self.value.wol_enabled = previous;
            return Err(format!("{error:#}"));
        }
        Ok(())
    }

    pub(crate) fn set_sharing(
        &mut self,
        setting: SharingSetting,
        enabled: bool,
        device: uuid::Uuid,
    ) -> Result<()> {
        let prev = (self.value.sharing, self.value.sharing_revisions);
        if let Some(i) = setting
            .sync_index()
            .filter(|_| self.value.peer_binding.is_some())
        {
            let revision = &mut self.value.sharing_revisions.0[i];
            let version = revision.map_or(0, |(version, _)| version);
            *revision = Some((
                version
                    .checked_add(1)
                    .context("sharing revision overflow")?,
                device,
            ));
        }
        *setting.value(&mut self.value.sharing) = enabled;
        if let Err(error) = self.save() {
            (self.value.sharing, self.value.sharing_revisions) = prev;
            return Err(error);
        }
        Ok(())
    }

    pub(crate) fn sync_sharing(
        &mut self,
        binding: &PeerBinding,
        values: SharingSettings,
        revisions: SharingRevisions,
    ) -> Result<bool> {
        if !self
            .value
            .peer_binding
            .as_ref()
            .is_some_and(|current| current.same_pairing(binding))
        {
            return Ok(false);
        }
        let prev = (self.value.sharing, self.value.sharing_revisions);
        self.value.sharing_revisions.merge(
            &mut self.value.sharing,
            binding.peer.id,
            revisions,
            values,
        );
        if self.value.sharing_revisions == prev.1 {
            return Ok(false);
        }
        if let Err(error) = self.save() {
            (self.value.sharing, self.value.sharing_revisions) = prev;
            return Err(error);
        }
        Ok(true)
    }

    pub(crate) fn save_revocation(
        &mut self,
        binding: PeerBinding,
        awaiting_ack: bool,
    ) -> Result<bool> {
        let was_active = self
            .value
            .peer_binding
            .as_ref()
            .is_some_and(|current| current.same_pairing(&binding));
        let previous = self.value.clone();
        if was_active {
            self.value.peer_binding = None;
            self.value.last_switch = None;
            self.value.cached_peer_input = None;
            self.value.cached_peer_wake = None;
            self.value.sharing_revisions = SharingRevisions::default();
        }
        self.value.revoked_bindings.push(RevokedBinding {
            binding,
            awaiting_ack,
        });
        if let Err(error) = self.save() {
            self.value = previous;
            return Err(error);
        }
        Ok(was_active)
    }

    pub(crate) fn confirm_revocation(&mut self, binding: &PeerBinding) -> Result<bool> {
        let Some(index) = self
            .value
            .revoked_bindings
            .iter()
            .position(|entry| entry.awaiting_ack && entry.binding.same_pairing(binding))
        else {
            return Ok(false);
        };
        self.value.revoked_bindings[index].awaiting_ack = false;
        if let Err(error) = self.save() {
            self.value.revoked_bindings[index].awaiting_ack = true;
            return Err(error);
        }
        Ok(true)
    }

    pub fn profile_for(&self, identity: &str) -> Option<&Profile> {
        self.value
            .profiles
            .iter()
            .find(|p| p.identity.eq_ignore_ascii_case(identity))
    }

    pub fn upsert_profile(&mut self, profile: Profile) {
        if let Some(existing) = self
            .value
            .profiles
            .iter_mut()
            .find(|p| p.identity.eq_ignore_ascii_case(&profile.identity))
        {
            *existing = profile;
        } else {
            self.value.profiles.push(profile);
        }
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, bytes).with_context(|| "无法写入配置")?;
    fs::rename(&tmp, path).with_context(|| "无法保存配置")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ddc::InputProtocol,
        lan::{LanDevice, Port},
    };
    use uuid::Uuid;

    struct TestStore(PathBuf);

    impl TestStore {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("screenswitch-sharing-{}", Uuid::new_v4())))
        }

        fn load(&self) -> Store {
            Store::load(self.0.clone()).unwrap()
        }
    }

    impl Drop for TestStore {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn binding(device: Uuid, session: Uuid) -> PeerBinding {
        let mut binding = PeerBinding::new(LanDevice {
            id: device,
            name: "peer".into(),
            platform: "macos".into(),
            public_key: "a".repeat(64),
        });
        binding.pairing_id = Some(session);
        binding
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn reverse_mouse_scroll_defaults_on_and_persists_when_disabled() {
        let old: Stored = serde_json::from_str("{}").unwrap();
        assert!(old.reverse_mouse_scroll);
        let disk = TestStore::new();
        let mut store = disk.load();
        assert!(store.value.reverse_mouse_scroll);
        store.value.sharing.input = false;
        assert_eq!(
            store.set_reverse_mouse_scroll(false),
            Err("reverseMouseScrollNeedsSharing".into())
        );
        assert!(store.value.reverse_mouse_scroll);
        store.value.sharing.input = true;
        store.set_reverse_mouse_scroll(false).unwrap();
        assert!(!disk.load().value.reverse_mouse_scroll);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_key_map_defaults_on_with_windows_mapping_and_persists_edits() {
        use crate::sharing::{MacosDeleteTarget, MacosKeyMap, MacosModifierTarget};

        let existing: Stored =
            serde_json::from_str(r#"{"version":1,"displayName":"My Mac"}"#).unwrap();
        assert!(existing.macos_key_map_enabled);
        assert_eq!(existing.macos_key_map, MacosKeyMap::default());
        assert_eq!(existing.display_name, "My Mac");

        let disk = TestStore::new();
        let mut store = disk.load();
        store.value.sharing.input = false;
        let updated = MacosKeyMap {
            command: MacosModifierTarget::Alt,
            control: MacosModifierTarget::Ctrl,
            option: MacosModifierTarget::Win,
            delete: MacosDeleteTarget::Delete,
        };
        assert_eq!(
            store.set_macos_key_map(false, updated),
            Err("macosKeyMapNeedsSharing".into())
        );
        assert!(store.value.macos_key_map_enabled);
        assert_eq!(store.value.macos_key_map, MacosKeyMap::default());

        store.value.sharing.input = true;
        store.set_macos_key_map(false, updated).unwrap();
        let reloaded = disk.load();
        assert!(!reloaded.value.macos_key_map_enabled);
        assert_eq!(reloaded.value.macos_key_map, updated);
    }

    #[test]
    fn switch_record_is_optional_and_scoped_to_the_pairing() {
        let old: Stored = serde_json::from_str("{}").unwrap();
        assert_eq!(old.last_switch, None);
        let disk = TestStore::new();
        let mut store = disk.load();
        let peer = binding(Uuid::new_v4(), Uuid::new_v4());
        let record = SwitchRecord {
            side: Side::Peer,
            transition: Uuid::new_v4(),
        };
        store.value.peer_binding = Some(peer.clone());
        store.value.last_switch = Some(record);
        store.save().unwrap();
        let mut store = disk.load();
        assert_eq!(store.value.last_switch, Some(record));
        store.save_revocation(peer, true).unwrap();
        assert_eq!(disk.load().value.last_switch, None);
    }

    #[test]
    fn peer_input_survives_reload_and_an_explicit_clear_replaces_it() {
        let disk = TestStore::new();
        let mut store = disk.load();
        let peer = binding(Uuid::new_v4(), Uuid::new_v4());
        assert_eq!(store.cached_peer_input(&peer), None);
        store.value.peer_binding = Some(peer.clone());
        let configured = PeerInput {
            port: Some(Port {
                protocol: InputProtocol::Standard,
                value: 17,
                label: Some("Console".into()),
            }),
        };
        store
            .cache_verified_peer_input(&peer, configured.clone())
            .unwrap();

        let mut reloaded = disk.load();
        assert_eq!(reloaded.cached_peer_input(&peer), Some(&configured));
        let cleared = PeerInput { port: None };
        reloaded
            .cache_verified_peer_input(&peer, cleared.clone())
            .unwrap();
        assert_eq!(disk.load().cached_peer_input(&peer), Some(&cleared));
    }

    #[test]
    fn peer_input_is_invalidated_on_unbind_and_not_reused_on_repairing() {
        let disk = TestStore::new();
        let mut store = disk.load();
        let peer = binding(Uuid::new_v4(), Uuid::new_v4());
        let repaired = binding(peer.peer.id, Uuid::new_v4());
        let mut other_key = peer.clone();
        other_key.peer.public_key = "b".repeat(64);
        store.value.peer_binding = Some(peer.clone());
        let input = PeerInput { port: None };
        store
            .cache_verified_peer_input(&peer, input.clone())
            .unwrap();
        assert_eq!(store.cached_peer_input(&repaired), None);
        assert_eq!(store.cached_peer_input(&other_key), None);
        store.save_revocation(peer.clone(), true).unwrap();
        assert_eq!(disk.load().cached_peer_input(&peer), None);

        store.value.peer_binding = Some(repaired.clone());
        store.save().unwrap();
        store.cache_verified_peer_input(&peer, input).unwrap();
        assert_eq!(disk.load().cached_peer_input(&repaired), None);
    }

    #[test]
    fn legacy_settings_keep_shortcuts_enabled_and_save_a_disabled_preference() {
        let disk = TestStore::new();
        fs::create_dir_all(&disk.0).unwrap();
        fs::write(disk.0.join("settings.json"), r#"{"version":1}"#).unwrap();
        let mut store = disk.load();
        assert!(store.value.shortcut_enabled);
        store.value.shortcut_enabled = false;
        store.save().unwrap();
        assert!(!disk.load().value.shortcut_enabled);
    }

    #[test]
    fn independent_edits_sync_after_restart_without_enabling_remote_diagnostics() {
        let a_disk = TestStore::new();
        let b_disk = TestStore::new();
        let (a_id, b_id, session) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let (a_peer, b_peer) = (binding(b_id, session), binding(a_id, session));
        let (mut a, mut b) = (a_disk.load(), b_disk.load());
        a.value.peer_binding = Some(a_peer.clone());
        b.value.peer_binding = Some(b_peer.clone());
        a.set_sharing(SharingSetting::Input, false, a_id).unwrap();
        a.set_sharing(SharingSetting::Diagnostics, true, a_id)
            .unwrap();
        b.set_sharing(SharingSetting::Clipboard, false, b_id)
            .unwrap();
        let (mut a, mut b) = (a_disk.load(), b_disk.load());
        let a_input = a.value.sharing_revisions.authored_by(a_id).unwrap();
        let b_clipboard = b.value.sharing_revisions.authored_by(b_id).unwrap();
        assert!(a
            .sync_sharing(&a_peer, b.value.sharing, b_clipboard)
            .unwrap());
        assert!(b.sync_sharing(&b_peer, a.value.sharing, a_input).unwrap());
        assert_eq!(a.value.sharing_revisions.authored_by(a_id), Some(a_input));
        assert!(!b.sync_sharing(&b_peer, a.value.sharing, a_input).unwrap());
        assert_eq!(
            b_disk.load().value.sharing,
            SharingSettings {
                input: false,
                clipboard: false,
                diagnostics: false
            }
        );
        assert_eq!(
            a_disk.load().value.sharing,
            SharingSettings {
                input: false,
                clipboard: false,
                diagnostics: true
            }
        );
    }

    #[test]
    fn concurrent_edits_converge_and_stale_pairings_cannot_change_settings() {
        let disk = TestStore::new();
        let (low, high, session) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::new_v4());
        let peer = binding(high, session);
        let mut local = disk.load();
        local.value.peer_binding = Some(peer.clone());
        local
            .set_sharing(SharingSetting::Input, false, low)
            .unwrap();
        let remote = SharingRevisions([Some((1, high)), None]);
        assert!(!local
            .sync_sharing(
                &binding(high, Uuid::new_v4()),
                SharingSettings::default(),
                remote
            )
            .unwrap());
        assert!(!local.value.sharing.input);
        assert!(local
            .sync_sharing(&peer, SharingSettings::default(), remote)
            .unwrap());
        assert!(local.value.sharing.input);
        local
            .set_sharing(SharingSetting::Input, false, low)
            .unwrap();
        assert_eq!(
            local.value.sharing_revisions,
            SharingRevisions([Some((2, low)), None])
        );
    }

    #[test]
    fn peer_wake_state_defaults_disabled_and_tracks_updates_and_unpair() {
        let disk = TestStore::new();
        let mut store = disk.load();
        let pair_a = binding(Uuid::from_u128(1), Uuid::from_u128(10));
        store.value.peer_binding = Some(pair_a.clone());
        assert!(!store.peer_wake(&pair_a).enabled);

        let enabled = crate::wake_manager::PeerWakeState {
            enabled: true,
            adapters: vec![crate::wake_manager::WakeTargetNic {
                mac: "02:AA:BB:CC:DD:EE".into(),
                broadcast_v4: Some(std::net::Ipv4Addr::new(192, 168, 1, 255)),
            }],
        };
        assert!(store.cache_verified_peer_wake(&pair_a, enabled).unwrap());
        assert!(disk.load().peer_wake(&pair_a).enabled);

        let disabled = crate::wake_manager::PeerWakeState {
            enabled: false,
            adapters: Vec::new(),
        };
        assert!(store.cache_verified_peer_wake(&pair_a, disabled).unwrap());
        let cached = disk.load().peer_wake(&pair_a);
        assert!(!cached.enabled);
        assert_eq!(cached.adapters[0].mac, "02:AA:BB:CC:DD:EE");

        store.save_revocation(pair_a.clone(), true).unwrap();
        let pair_b = binding(Uuid::from_u128(1), Uuid::from_u128(20));
        store.value.peer_binding = Some(pair_b.clone());
        assert!(!store.peer_wake(&pair_b).enabled);
    }

    #[cfg(windows)]
    #[test]
    fn windows_wol_defaults_enabled_on_legacy_store() {
        let legacy: Stored = serde_json::from_str("{}").unwrap();
        assert!(legacy.wol_enabled);
        let disk = TestStore::new();
        let mut store = disk.load();
        assert!(store.value.wol_enabled);
        store.set_wol_enabled(false).unwrap();
        assert!(!disk.load().value.wol_enabled);
    }
}
