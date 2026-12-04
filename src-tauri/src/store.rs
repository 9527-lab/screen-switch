use crate::{
    ddc::Profile,
    lan::{PeerBinding, RevokedBinding},
    model::Config,
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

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

#[derive(Clone, Copy, Deserialize)]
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
        let authored = Self(self.0.map(|revision| revision.filter(|&(_, author)| author == local)));
        (authored != Self::default()).then_some(authored)
    }

    pub(crate) fn merge(
        &mut self,
        settings: &mut SharingSettings,
        peer: uuid::Uuid,
        other: Self,
        mut values: SharingSettings,
    ) {
        for (i, setting) in [SharingSetting::Input, SharingSetting::Clipboard].into_iter().enumerate() {
            if other.0[i] > self.0[i] && other.0[i].is_some_and(|(n, author)| n != 0 && author == peer) {
                self.0[i] = other.0[i];
                *setting.value(settings) = *setting.value(&mut values);
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Stored {
    pub version: u32,
    pub config: Config,
    pub profiles: Vec<Profile>,
    pub peer_binding: Option<PeerBinding>,
    pub sharing: SharingSettings,
    // Local permission only; never granted via the synchronized preferences.
    pub clipboard_files: bool,
    pub(crate) sharing_revisions: SharingRevisions,
    pub(crate) revoked_bindings: Vec<RevokedBinding>,
    #[serde(default = "default_locale")]
    pub locale: String,
}

fn default_locale() -> String {
    "zh-CN".into()
}

impl Default for Stored {
    fn default() -> Self {
        Self {
            version: 1,
            config: Config::default(),
            profiles: vec![],
            peer_binding: None,
            sharing: SharingSettings::default(),
            clipboard_files: false,
            sharing_revisions: SharingRevisions::default(),
            revoked_bindings: vec![],
            locale: default_locale(),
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

    pub(crate) fn set_clipboard_files(&mut self, enabled: bool) -> Result<()> {
        anyhow::ensure!(!enabled || (self.value.peer_binding.is_some() && self.value.sharing.clipboard),
            "请先绑定设备并开启剪切板共享 / Pair a device and enable clipboard sharing first");
        let previous = self.value.clipboard_files;
        self.value.clipboard_files = enabled;
        if let Err(error) = self.save() {
            self.value.clipboard_files = previous;
            return Err(error);
        }
        Ok(())
    }

    pub(crate) fn set_sharing(&mut self, setting: SharingSetting, enabled: bool, device: uuid::Uuid) -> Result<()> {
        let prev = (self.value.sharing, self.value.sharing_revisions);
        if let Some(i) = setting.sync_index().filter(|_| self.value.peer_binding.is_some()) {
            let revision = &mut self.value.sharing_revisions.0[i];
            let version = revision.map_or(0, |(version, _)| version);
            *revision = Some((version.checked_add(1).context("sharing revision overflow")?, device));
        }
        *setting.value(&mut self.value.sharing) = enabled;
        if let Err(error) = self.save() {
            (self.value.sharing, self.value.sharing_revisions) = prev;
            return Err(error);
        }
        Ok(())
    }

    pub(crate) fn sync_sharing(&mut self, binding: &PeerBinding, values: SharingSettings, revisions: SharingRevisions) -> Result<bool> {
        if !self.value.peer_binding.as_ref().is_some_and(|current| current.same_pairing(binding)) {
            return Ok(false);
        }
        let prev = (self.value.sharing, self.value.sharing_revisions);
        self.value.sharing_revisions.merge(&mut self.value.sharing, binding.peer.id, revisions, values);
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
            self.value.clipboard_files = false;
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
    use crate::lan::LanDevice;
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
        a.set_sharing(SharingSetting::Diagnostics, true, a_id).unwrap();
        b.set_sharing(SharingSetting::Clipboard, false, b_id).unwrap();
        let (mut a, mut b) = (a_disk.load(), b_disk.load());
        let a_input = a.value.sharing_revisions.authored_by(a_id).unwrap();
        let b_clipboard = b.value.sharing_revisions.authored_by(b_id).unwrap();
        assert!(a.sync_sharing(&a_peer, b.value.sharing, b_clipboard).unwrap());
        assert!(b.sync_sharing(&b_peer, a.value.sharing, a_input).unwrap());
        assert_eq!(a.value.sharing_revisions.authored_by(a_id), Some(a_input));
        assert!(!b.sync_sharing(&b_peer, a.value.sharing, a_input).unwrap());
        assert_eq!(b_disk.load().value.sharing, SharingSettings { input: false, clipboard: false, diagnostics: false });
        assert_eq!(a_disk.load().value.sharing, SharingSettings { input: false, clipboard: false, diagnostics: true });
    }

    #[test]
    fn concurrent_edits_converge_and_stale_pairings_cannot_change_settings() {
        let disk = TestStore::new();
        let (low, high, session) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::new_v4());
        let peer = binding(high, session);
        let mut local = disk.load();
        local.value.peer_binding = Some(peer.clone());
        local.set_sharing(SharingSetting::Input, false, low).unwrap();
        let remote = SharingRevisions([Some((1, high)), None]);
        assert!(!local.sync_sharing(&binding(high, Uuid::new_v4()), SharingSettings::default(), remote).unwrap());
        assert!(!local.value.sharing.input);
        assert!(local.sync_sharing(&peer, SharingSettings::default(), remote).unwrap());
        assert!(local.value.sharing.input);
        local.set_sharing(SharingSetting::Input, false, low).unwrap();
        assert_eq!(local.value.sharing_revisions, SharingRevisions([Some((2, low)), None]));
    }
}
