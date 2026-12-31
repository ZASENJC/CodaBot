//! 两台设备互相核对公钥。流程与蓝牙低功耗安全连接的数值比较相同：电脑先交出自己随机数的摘要，
//! 收到手机的随机数后才公开原值，两端据此算出同一个短码，由本人在两边比较并各自确认。
//! 短码不能只由公钥推导。中继在两侧各试几万把密钥就能撞出相同的八位数，先承诺再公开后每次只有一亿分之一的机会。
use super::VaultError;
use crate::desktopAccount::DesktopAccountSnapshot;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::{
    digest::{SHA256, digest},
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};

const version: &str = "coda.device.verify.v1";

fn hash(value: &impl Serialize) -> Result<Vec<u8>, VaultError> {
    // JSON 数组逐项带引号，字段之间不会拼出歧义。
    let bytes = serde_json::to_vec(value).map_err(|_| VaultError::Invalid)?;
    Ok(digest(&SHA256, &bytes).as_ref().to_vec())
}

fn random() -> Result<String, VaultError> {
    let mut bytes = [0u8; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| VaultError::Unavailable)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// 公钥、随机数和摘要都是 32 字节的 base64url 文本。
fn checked(value: &str) -> Result<(), VaultError> {
    if value.len() == 43 && URL_SAFE_NO_PAD.decode(value).is_ok_and(|bytes| bytes.len() == 32) {
        Ok(())
    } else {
        Err(VaultError::Invalid)
    }
}

fn commitment(desktop: &str, phone: &str, nonce: &str) -> Result<String, VaultError> {
    hash(&(version, "commit", desktop, phone, nonce)).map(|hash| URL_SAFE_NO_PAD.encode(hash))
}

/// 核对双方所在的账号和主机。参与推导，不能拿别处的核对结果冒充。
#[derive(Clone, Copy)]
pub struct Place<'a> {
    pub account: &'a DesktopAccountSnapshot,
    pub host: &'a str,
}

struct Parties<'a> {
    phone: &'a str,
    desktop: &'a str,
    phoneNonce: &'a str,
    desktopNonce: &'a str,
}

impl Parties<'_> {
    /// 供两边比较的八位数字，按四位分组。
    fn code(&self, place: Place<'_>) -> Result<String, VaultError> {
        let hash = hash(&(
            version,
            "code",
            &place.account.issuer,
            place.account.tenant.asStr(),
            &place.account.userId,
            place.host,
            self.phone,
            self.desktop,
            self.phoneNonce,
            self.desktopNonce,
        ))?;
        let mut head = [0u8; 8];
        head.copy_from_slice(&hash[..8]);
        let digits = u64::from_be_bytes(head) % 100_000_000;
        Ok(format!("{:04} {:04}", digits / 10_000, digits % 10_000))
    }
}

/// 手机发给电脑的步骤，放在已签名的配对请求里。
#[derive(Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "camelCase", deny_unknown_fields)]
pub enum Step {
    /// 重新开始，电脑每次换新的随机数。
    Start,
    /// 交出手机的随机数。之后重发同一份，用来查询本人是否已在电脑上确认。
    Reveal { commit: String, nonce: String },
    /// 本人在手机上放弃，或两边不一致。
    Cancel { commit: String },
}

/// 电脑的答复。
#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opening: Option<Opening>,
    /// 收到手机的随机数后才公开。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nonce: Option<String>,
    /// 本人已在电脑上确认一致。
    #[serde(default)]
    pub approved: bool,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Opening {
    pub key: String,
    pub commit: String,
}

/// 电脑一侧的一次核对。
pub struct HostCheck {
    opening: Opening,
    nonce: String,
    phone: String,
    revealed: Option<(String, String)>,
}

impl HostCheck {
    pub fn start(desktop: &str, phone: &str) -> Result<Self, VaultError> {
        checked(phone)?;
        let nonce = random()?;
        Ok(Self {
            opening: Opening {
                key: desktop.to_owned(),
                commit: commitment(desktop, phone, &nonce)?,
            },
            nonce,
            phone: phone.to_owned(),
            revealed: None,
        })
    }

    pub fn opening(&self) -> Opening {
        self.opening.clone()
    }

    pub fn matches(&self, commit: &str) -> bool {
        self.opening.commit == commit
    }

    /// 收下手机的随机数并公开自己的。只认第一次收到的，否则对方可以反复更换来凑校验码。
    pub fn reveal(&mut self, place: Place<'_>, nonce: &str) -> Result<String, VaultError> {
        checked(nonce)?;
        match &self.revealed {
            Some((first, _)) if first != nonce => return Err(VaultError::Forbidden),
            Some(_) => {}
            None => {
                let code = Parties {
                    phone: &self.phone,
                    desktop: &self.opening.key,
                    phoneNonce: nonce,
                    desktopNonce: &self.nonce,
                }
                .code(place)?;
                self.revealed = Some((nonce.to_owned(), code));
            }
        }
        Ok(self.nonce.clone())
    }

    /// 双方随机数都已交换后才有。
    pub fn code(&self) -> Option<&str> {
        self.revealed.as_ref().map(|(_, code)| code.as_str())
    }
}

/// 手机一侧的一次核对。
pub struct PhoneCheck {
    opening: Opening,
    nonce: String,
    phone: String,
    code: Option<String>,
}

impl PhoneCheck {
    /// 收到电脑的承诺后才生成随机数。
    pub fn start(phone: &str, opening: Opening) -> Result<Self, VaultError> {
        checked(&opening.key)?;
        checked(&opening.commit)?;
        Ok(Self {
            opening,
            nonce: random()?,
            phone: phone.to_owned(),
            code: None,
        })
    }

    pub fn reveal(&self) -> Step {
        Step::Reveal {
            commit: self.opening.commit.clone(),
            nonce: self.nonce.clone(),
        }
    }

    pub fn cancel(&self) -> Step {
        Step::Cancel {
            commit: self.opening.commit.clone(),
        }
    }

    /// 电脑公开的随机数必须与先前的承诺相符。
    pub fn finish(&mut self, place: Place<'_>, nonce: &str) -> Result<(), VaultError> {
        checked(nonce)?;
        if commitment(&self.opening.key, &self.phone, nonce)? != self.opening.commit {
            return Err(VaultError::Forbidden);
        }
        self.code = Some(
            Parties {
                phone: &self.phone,
                desktop: &self.opening.key,
                phoneNonce: &self.nonce,
                desktopNonce: nonce,
            }
            .code(place)?,
        );
        Ok(())
    }

    pub fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }

    /// 本人确认一致后要记下的电脑公钥。
    pub fn key(&self) -> &str {
        &self.opening.key
    }
}
