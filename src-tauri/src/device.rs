//! 稳定设备身份：UUID 作为设备 ID，Ed25519 作为密码学身份。
//!
//! - `device_id` 持久化，不随 IP 变化，不能把 IP 当身份。
//! - Ed25519 密钥对用于局域网内的挑战-签名认证，首次配对后自动信任。
//! - `fingerprint` 是公钥的 SHA256（hex），用于用户在首次配对时肉眼核对。

use anyhow::{bail, Context, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand_core::OsRng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs::OpenOptions, io::Write, path::Path};

const SEED_LEN: usize = 32;

#[derive(Serialize, Deserialize)]
struct IdentityFile {
    device_id: String,
    /// hex 编码的 32 字节签名种子。
    seed: String,
}

/// 本机设备身份。
pub struct DeviceIdentity {
    pub device_id: String,
    signing_key: SigningKey,
}

impl DeviceIdentity {
    /// 从磁盘加载，若不存在则生成并持久化。
    pub fn load_or_create(path: &Path) -> Result<Self> {
        if path.is_file() {
            let bytes = std::fs::read(path).with_context(|| "读取设备身份文件失败")?;
            let file: IdentityFile =
                serde_json::from_slice(&bytes).with_context(|| "解析设备身份文件失败")?;
            let seed = hex::decode(&file.seed).context("解码设备签名种子失败")?;
            let seed: [u8; SEED_LEN] = seed
                .try_into()
                .map_err(|_| anyhow::anyhow!("设备签名种子长度非法"))?;
            let signing_key = SigningKey::from_bytes(&seed);
            Ok(Self {
                device_id: file.device_id,
                signing_key,
            })
        } else {
            let signing_key = SigningKey::generate(&mut OsRng);
            let device_id = uuid::Uuid::new_v4().to_string();
            let file = IdentityFile {
                device_id: device_id.clone(),
                seed: hex::encode(signing_key.to_bytes()),
            };
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)
                    .with_context(|| format!("创建身份目录失败: {}", dir.display()))?;
            }
            let data = serde_json::to_vec_pretty(&file).context("序列化设备身份失败")?;
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            options
                .open(path)
                .and_then(|mut file| file.write_all(&data))
                .context("写入设备身份文件失败")?;
            Ok(Self {
                device_id,
                signing_key,
            })
        }
    }

    pub fn verifying_key(&self) -> VerifyingKey {
        self.signing_key.verifying_key()
    }

    /// 公钥 hex（用于 mDNS TXT 记录 / 配对请求）。
    pub fn public_key_hex(&self) -> String {
        hex::encode(self.verifying_key().to_bytes())
    }

    /// 公钥 SHA256 指纹 hex（用于首次配对肉眼核对）。
    pub fn fingerprint(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(self.verifying_key().to_bytes());
        hex::encode(hasher.finalize())
    }

    /// 对消息签名，返回 hex 编码签名。
    pub fn sign_hex(&self, message: &[u8]) -> String {
        hex::encode(self.signing_key.sign(message).to_bytes())
    }

    /// 验证 `device_id` 对应的公钥对 `message` 的签名。
    pub fn verify(
        device_id: &str,
        public_key_hex: &str,
        message: &[u8],
        signature_hex: &str,
    ) -> Result<()> {
        if device_id.trim().is_empty() {
            bail!("device_id 不能为空");
        }
        let pk_bytes = hex::decode(public_key_hex).context("解码公钥失败")?;
        let pk: [u8; 32] = pk_bytes
            .try_into()
            .map_err(|_| anyhow::anyhow!("公钥长度非法"))?;
        let sig_bytes = hex::decode(signature_hex).context("解码签名失败")?;
        let sig: [u8; 64] = sig_bytes
            .try_into()
            .map_err(|_| anyhow::anyhow!("签名长度非法"))?;
        let verifying_key = VerifyingKey::from_bytes(&pk).context("构造公钥失败")?;
        let signature = Signature::from_bytes(&sig);
        verifying_key
            .verify(message, &signature)
            .context("签名校验失败")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static SEQ: AtomicU32 = AtomicU32::new(0);

    fn temp_path() -> std::path::PathBuf {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        std::env::temp_dir().join(format!(
            "screenswitch-device-test-{}-{n}.json",
            std::process::id()
        ))
    }

    #[test]
    fn identity_persists_across_loads() {
        let path = temp_path();
        let _ = std::fs::remove_file(&path);

        let a = DeviceIdentity::load_or_create(&path).unwrap();
        let b = DeviceIdentity::load_or_create(&path).unwrap();
        assert_eq!(a.device_id, b.device_id);
        assert_eq!(a.public_key_hex(), b.public_key_hex());
        assert_eq!(a.fingerprint(), b.fingerprint());

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn sign_then_verify_roundtrip() {
        let path = temp_path();
        let _ = std::fs::remove_file(&path);

        let id = DeviceIdentity::load_or_create(&path).unwrap();
        let msg = b"challenge-nonce";
        let sig = id.sign_hex(msg);
        DeviceIdentity::verify(&id.device_id, &id.public_key_hex(), msg, &sig).unwrap();
        assert!(
            DeviceIdentity::verify(&id.device_id, &id.public_key_hex(), b"other", &sig).is_err()
        );

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn fingerprint_is_64_hex_chars() {
        let path = temp_path();
        let _ = std::fs::remove_file(&path);
        let id = DeviceIdentity::load_or_create(&path).unwrap();
        assert_eq!(id.fingerprint().len(), 64);
        let _ = std::fs::remove_file(&path);
    }
}
