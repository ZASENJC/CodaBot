//! 两台已互相核对公钥的设备之间的加密通道。TLS 1.3 双向认证，每次会话使用临时密钥，不做会话恢复。
//! 这里只处理内存里的字节，由调用方放进已有的接力请求。中继只能看到密文和长度。
use super::VaultError;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rustls::{
    CertificateError, ClientConfig, ClientConnection, Connection, DigitallySignedStruct,
    DistinguishedName, Error, ServerConfig, ServerConnection, SignatureScheme,
    client::{
        AlwaysResolvesClientRawPublicKeys, Resumption,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    crypto::{
        CryptoProvider,
        ring::{default_provider, sign::any_eddsa_type},
        verify_tls13_signature_with_raw_key,
    },
    pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, SubjectPublicKeyInfoDer, UnixTime},
    server::{
        AlwaysResolvesServerRawPublicKeys,
        danger::{ClientCertVerified, ClientCertVerifier},
    },
    sign::CertifiedKey,
    version::TLS13,
};
use std::{
    io::{Read, Write},
    sync::Arc,
};

/// 单次收入的正文上限。最大的一条是生活索引，原件分块传送。
const plainLimit: usize = 64 * 1024 * 1024;

/// RFC 8410 规定的 Ed25519 公钥信息前缀，其后是 32 字节公钥。
const keyPrefix: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];

fn publicInfo(key: &str) -> Result<Vec<u8>, VaultError> {
    let raw = URL_SAFE_NO_PAD.decode(key).map_err(|_| VaultError::Invalid)?;
    if raw.len() != 32 {
        return Err(VaultError::Invalid);
    }
    Ok([&keyPrefix[..], &raw].concat())
}

pub(super) fn identity(pkcs8: &[u8]) -> Result<Arc<CertifiedKey>, VaultError> {
    let key = any_eddsa_type(&PrivatePkcs8KeyDer::from(pkcs8.to_vec()))
        .map_err(|_| VaultError::Unavailable)?;
    let public = key.public_key().ok_or(VaultError::Unavailable)?.to_vec();
    Ok(Arc::new(CertifiedKey::new(vec![public.into()], key)))
}

/// 只接受事先核对过的那一把公钥，不涉及证书链。
#[derive(Debug)]
struct Pinned {
    peer: Vec<u8>,
    provider: Arc<CryptoProvider>,
}

impl Pinned {
    fn matches(&self, key: &CertificateDer<'_>) -> Result<(), Error> {
        if key.as_ref() == self.peer {
            Ok(())
        } else {
            Err(CertificateError::ApplicationVerificationFailure.into())
        }
    }

    fn signed(
        &self,
        message: &[u8],
        key: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature_with_raw_key(
            message,
            &SubjectPublicKeyInfoDer::from(key.as_ref()),
            signature,
            &self.provider.signature_verification_algorithms,
        )
    }
}

fn outdated() -> Error {
    Error::General("only TLS 1.3 is supported".into())
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        key: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        self.matches(key).map(|()| ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(outdated())
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        key: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.signed(message, key, signature)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }
    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

impl ClientCertVerifier for Pinned {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(
        &self,
        key: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        self.matches(key).map(|()| ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(outdated())
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        key: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.signed(message, key, signature)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }
    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

/// 一次会话。收发须严格交替，任一步失败后整条作废，由调用方重新握手。
pub struct DeviceChannel(Connection);

impl DeviceChannel {
    fn verifier(peer: &str) -> Result<(Arc<Pinned>, Arc<CryptoProvider>), VaultError> {
        let provider = Arc::new(default_provider());
        let pinned = Pinned {
            peer: publicInfo(peer)?,
            provider: Arc::clone(&provider),
        };
        Ok((Arc::new(pinned), provider))
    }

    /// 发起方。`peer` 是已核对的对端公钥。
    pub(super) fn client(key: &Arc<CertifiedKey>, peer: &str) -> Result<Self, VaultError> {
        let (verifier, provider) = Self::verifier(peer)?;
        let mut config = ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&TLS13])
            .map_err(|_| VaultError::Unavailable)?
            .dangerous()
            .with_custom_certificate_verifier(verifier)
            .with_client_cert_resolver(Arc::new(AlwaysResolvesClientRawPublicKeys::new(
                Arc::clone(key),
            )));
        config.resumption = Resumption::disabled();
        config.enable_sni = false;
        // 对端由公钥认定，名称只满足接口要求，不会发出。
        let name = ServerName::try_from("coda.invalid").map_err(|_| VaultError::Invalid)?;
        let connection =
            ClientConnection::new(Arc::new(config), name).map_err(|_| VaultError::Unavailable)?;
        Ok(Self::new(connection.into()))
    }

    /// 应答方。
    pub(super) fn server(key: &Arc<CertifiedKey>, peer: &str) -> Result<Self, VaultError> {
        let (verifier, provider) = Self::verifier(peer)?;
        let mut config = ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&TLS13])
            .map_err(|_| VaultError::Unavailable)?
            .with_client_cert_verifier(verifier)
            .with_cert_resolver(Arc::new(AlwaysResolvesServerRawPublicKeys::new(
                Arc::clone(key),
            )));
        config.send_tls13_tickets = 0;
        let connection =
            ServerConnection::new(Arc::new(config)).map_err(|_| VaultError::Unavailable)?;
        Ok(Self::new(connection.into()))
    }

    fn new(mut connection: Connection) -> Self {
        connection.set_buffer_limit(None);
        Self(connection)
    }

    /// 双方都已验明身份，可以收发正文。
    pub fn ready(&self) -> bool {
        !self.0.is_handshaking()
    }

    /// 取出待发送的字节。
    pub fn flush(&mut self) -> Result<Vec<u8>, VaultError> {
        let mut bytes = Vec::new();
        while self.0.wants_write() {
            self.0
                .write_tls(&mut bytes)
                .map_err(|_| VaultError::Unavailable)?;
        }
        Ok(bytes)
    }

    pub fn seal(&mut self, message: &[u8]) -> Result<Vec<u8>, VaultError> {
        if !self.ready() {
            return Err(VaultError::Forbidden);
        }
        self.0
            .writer()
            .write_all(message)
            .map_err(|_| VaultError::Unavailable)?;
        self.flush()
    }

    /// 收入对端字节并返回其中的正文。身份不符、内容被改或顺序错乱都会报错。
    pub fn open(&mut self, mut bytes: &[u8]) -> Result<Vec<u8>, VaultError> {
        let mut plain = Vec::new();
        while !bytes.is_empty() {
            let read = self
                .0
                .read_tls(&mut bytes)
                .map_err(|_| VaultError::Forbidden)?;
            let state = self
                .0
                .process_new_packets()
                .map_err(|_| VaultError::Forbidden)?;
            let size = state.plaintext_bytes_to_read();
            if read == 0 || plain.len() + size > plainLimit {
                return Err(VaultError::Forbidden);
            }
            let start = plain.len();
            plain.resize(start + size, 0);
            self.0
                .reader()
                .read_exact(&mut plain[start..])
                .map_err(|_| VaultError::Forbidden)?;
        }
        Ok(plain)
    }
}
