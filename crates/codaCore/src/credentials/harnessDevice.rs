//! 设备签名与电脑批准记录使用互不通用的 Keychain 槽。页面只能得到签名后的请求。
//! 双方核对过公钥后，各自的长期密钥还用来建立[加密通道](super::deviceChannel)。
use super::{Vault, VaultError, deviceChannel::{self, DeviceChannel}, scopeId};
use crate::desktopAccount::DesktopAccountSnapshot;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::{
    rand::SystemRandom,
    signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey},
};
use rustls::sign::CertifiedKey;
use serde::{Deserialize, Serialize};
use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub key: String,
    pub name: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proof {
    pub key: String,
    pub nonce: Uuid,
    pub at: u64,
    pub ticket: String,
    pub body: String,
    signature: String,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Proof {
    fn message(
        &self,
        account: &DesktopAccountSnapshot,
        host: &str,
        operation: &str,
    ) -> Result<Vec<u8>, VaultError> {
        serde_json::to_vec(&(
            "coda.harness.device.v1",
            &account.issuer,
            account.tenant.asStr(),
            &account.userId,
            host,
            operation,
            &self.key,
            self.nonce,
            self.at,
            &self.ticket,
            &self.body,
        ))
        .map_err(|_| VaultError::Invalid)
    }

    pub fn verify(
        &self,
        account: &DesktopAccountSnapshot,
        host: &str,
        operation: &str,
    ) -> Result<(), VaultError> {
        if self.key.len() != 43
            || self.signature.len() != 86
            || self.ticket.len() > 64
            || self.at.abs_diff(now()) > 30
            || self.nonce.is_nil()
        {
            return Err(VaultError::Forbidden);
        }
        let parse = |s: &str| URL_SAFE_NO_PAD.decode(s).map_err(|_| VaultError::Forbidden);
        UnparsedPublicKey::new(&ED25519, parse(&self.key)?)
            .verify(
                &self.message(account, host, operation)?,
                &parse(&self.signature)?,
            )
            .map_err(|_| VaultError::Forbidden)
    }
}

fn scoped(
    profile: &str,
    account: &DesktopAccountSnapshot,
    host: &str,
    purpose: &str,
) -> Result<Vault, VaultError> {
    Ok(Vault {
        scope: scopeId(&[
            "harnessRelay",
            purpose,
            profile,
            &account.issuer,
            account.tenant.asStr(),
            &account.userId,
            host,
        ])?,
    })
}

/// 读取长期密钥，首次使用时生成。
async fn longTerm(vault: &Vault, slot: &str) -> Result<Zeroizing<Vec<u8>>, VaultError> {
    match vault.loadSlotAsync(slot, "ed25519.v1").await {
        Err(VaultError::Missing) => {
            let bytes = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
                .map_err(|_| VaultError::Unavailable)?;
            vault
                .storeSlotAsync(slot, "ed25519.v1", bytes.as_ref().to_vec())
                .await?;
            Ok(Zeroizing::new(bytes.as_ref().to_vec()))
        }
        result => result,
    }
}

pub struct DeviceKey {
    pair: Ed25519KeyPair,
    identity: Arc<CertifiedKey>,
    vault: Vault,
}

impl DeviceKey {
    pub async fn open(
        installation: &str,
        account: &DesktopAccountSnapshot,
        host: &str,
    ) -> Result<Self, VaultError> {
        let vault = scoped(installation, account, host, "sign")?;
        let bytes = longTerm(&vault, "sign").await?;
        Ok(Self {
            pair: Ed25519KeyPair::from_pkcs8(&bytes).map_err(|_| VaultError::Unavailable)?,
            identity: deviceChannel::identity(&bytes)?,
            vault,
        })
    }

    pub fn publicKey(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.pair.public_key())
    }

    /// 本人在手机上核对过的电脑公钥。
    pub async fn trusted(&self) -> Result<Option<String>, VaultError> {
        match self.vault.loadSlotAsync("host", "ed25519.peer.v1").await {
            Ok(bytes) => String::from_utf8(bytes.to_vec())
                .map(Some)
                .map_err(|_| VaultError::Unavailable),
            Err(VaultError::Missing) => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub async fn trust(&self, host: &str) -> Result<(), VaultError> {
        self.vault
            .storeSlotAsync("host", "ed25519.peer.v1", host.as_bytes().to_vec())
            .await
    }

    /// 解除绑定时一并忘掉电脑的公钥。
    pub async fn distrust(&self) -> Result<(), VaultError> {
        match self.vault.removeSlotAsync("host").await {
            Err(VaultError::Missing) => Ok(()),
            result => result,
        }
    }

    /// 向核对过的电脑发起加密会话。
    pub fn channel(&self, host: &str) -> Result<DeviceChannel, VaultError> {
        DeviceChannel::client(&self.identity, host)
    }

    pub fn sign(
        &self,
        account: &DesktopAccountSnapshot,
        host: &str,
        operation: &str,
        ticket: String,
        body: String,
    ) -> Result<Proof, VaultError> {
        let mut proof = Proof {
            key: self.publicKey(),
            nonce: Uuid::new_v4(),
            at: now(),
            ticket,
            body,
            signature: String::new(),
        };
        proof.signature =
            URL_SAFE_NO_PAD.encode(self.pair.sign(&proof.message(account, host, operation)?));
        Ok(proof)
    }
}

/// 电脑的长期密钥，手机据此认定对面确实是这台电脑。
pub struct HostKey {
    public: String,
    identity: Arc<CertifiedKey>,
}

impl HostKey {
    pub fn publicKey(&self) -> &str {
        &self.public
    }

    /// 应答核对过的手机发起的加密会话。
    pub fn channel(&self, device: &str) -> Result<DeviceChannel, VaultError> {
        DeviceChannel::server(&self.identity, device)
    }
}

pub struct Grants(Vault);

impl Grants {
    pub fn open(
        profile: &str,
        account: &DesktopAccountSnapshot,
        host: &str,
    ) -> Result<Self, VaultError> {
        scoped(profile, account, host, "trust").map(Self)
    }

    /// 使用同一台设备的公钥，批准记录和签名动作与 Harness 隔离。
    pub fn forBot(profile: &str, account: &DesktopAccountSnapshot, host: &str) -> Result<Self, VaultError> {
        scoped(profile, account, host, "botTrust").map(Self)
    }

    pub async fn hostKey(&self) -> Result<HostKey, VaultError> {
        let bytes = longTerm(&self.0, "host").await?;
        let pair = Ed25519KeyPair::from_pkcs8(&bytes).map_err(|_| VaultError::Unavailable)?;
        Ok(HostKey {
            public: URL_SAFE_NO_PAD.encode(pair.public_key()),
            identity: deviceChannel::identity(&bytes)?,
        })
    }

    /// 已互相核对过公钥的设备。与批准名单分开保存，旧版读取批准名单不受影响。
    pub async fn verified(&self) -> Result<Vec<String>, VaultError> {
        match self.0.loadSlotAsync("verified", "devices.v1").await {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| VaultError::Unavailable),
            Err(VaultError::Missing) => Ok(vec![]),
            Err(e) => Err(e),
        }
    }

    pub async fn saveVerified(&self, devices: &[String]) -> Result<(), VaultError> {
        let data = serde_json::to_vec(devices).map_err(|_| VaultError::Invalid)?;
        self.0.storeSlotAsync("verified", "devices.v1", data).await
    }

    pub async fn list(&self) -> Result<Vec<Grant>, VaultError> {
        match self.0.loadSlotAsync("devices", "grants.v1").await {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| VaultError::Unavailable),
            Err(VaultError::Missing) => Ok(vec![]),
            Err(e) => Err(e),
        }
    }

    pub async fn save(&self, grants: &[Grant]) -> Result<(), VaultError> {
        let data = serde_json::to_vec(grants).map_err(|_| VaultError::Invalid)?;
        self.0.storeSlotAsync("devices", "grants.v1", data).await
    }
}
