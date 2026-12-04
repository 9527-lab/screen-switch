use crate::{ddc::Profile, lan::PeerBinding, model::Config};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Stored {
    pub version: u32,
    pub config: Config,
    pub profiles: Vec<Profile>,
    pub peer_binding: Option<PeerBinding>,
    pub share_input: bool,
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
            share_input: false,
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
