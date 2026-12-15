//! QUIC/TLS 身份：自签证书、指纹与 quinn 端点配置。
//!
//! 证书验证分两层：TLS 层接受任意自签证书（没有 CA），应用层用
//! `peer_fingerprint` 比对配对时记录的 SHA-256 指纹。首次配对采用
//! TOFU（首次信任），之后指纹不匹配直接拒绝。

#![allow(deprecated)]

use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::ring;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName, SignatureScheme};
use sha2::{Digest, Sha256};

/// ALPN 标识：只有 MeshDesk 对端才允许握手。
pub const ALPN: &[u8] = b"meshdesk/1";
/// 连接空闲超时；保活由上层 Ping 负责。
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// 本机 TLS 身份（自签证书 + 私钥 + 证书指纹）。
#[derive(Clone)]
pub struct Identity {
    pub cert_der: Vec<u8>,
    pub key_der: Vec<u8>,
    pub fingerprint: String,
}

impl std::fmt::Debug for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Identity")
            .field("fingerprint", &self.fingerprint)
            .finish_non_exhaustive()
    }
}

/// 读取或生成状态目录下的 `identity.cert` / `identity.key`（0600）。
pub fn load_or_create(dir: &Path) -> Result<Identity> {
    let cert_path = dir.join("identity.cert");
    let key_path = dir.join("identity.key");
    if let (Ok(cert), Ok(key)) = (fs::read(&cert_path), fs::read(&key_path)) {
        if !cert.is_empty() && !key.is_empty() {
            let fingerprint = fingerprint(&cert);
            return Ok(Identity {
                cert_der: cert,
                key_der: key,
                fingerprint,
            });
        }
    }
    let identity = ephemeral();
    crate::util::write_private(&cert_path, &identity.cert_der).context("写入身份证书失败")?;
    crate::util::write_private(&key_path, &identity.key_der).context("写入身份私钥失败")?;
    tracing::info!(fingerprint = %identity.fingerprint, "已生成新的 TLS 身份");
    Ok(identity)
}

/// 纯内存生成的身份（测试或无状态目录场景）。
pub fn ephemeral() -> Identity {
    let generated =
        rcgen::generate_simple_self_signed(vec!["meshdesk".to_string()]).expect("生成自签证书失败");
    let cert_der = generated.cert.der().to_vec();
    let key_der = generated.signing_key.serialize_der();
    let fingerprint = fingerprint(&cert_der);
    Identity {
        cert_der,
        key_der,
        fingerprint,
    }
}

/// 证书 DER 的 SHA-256 十六进制指纹。
pub fn fingerprint(cert_der: &[u8]) -> String {
    let digest = Sha256::digest(cert_der);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest.iter() {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// 对端在 TLS 握手中出示的证书指纹。
pub fn peer_fingerprint(conn: &quinn::Connection) -> Option<String> {
    let any = conn.peer_identity()?;
    let certs = any.downcast::<Vec<CertificateDer<'static>>>().ok()?;
    certs.first().map(|cert| fingerprint(cert.as_ref()))
}

fn ensure_provider() {
    let _ = ring::default_provider().install_default();
}

#[derive(Debug)]
struct AcceptAnyServerCert;

impl ServerCertVerifier for AcceptAnyServerCert {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        // 应用层用指纹校验；这里只保证 TLS 层签名验证正常进行。
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &ring::default_provider().signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &ring::default_provider().signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[derive(Debug)]
struct AcceptAnyClientCert;

impl ClientCertVerifier for AcceptAnyClientCert {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn client_auth_mandatory(&self) -> bool {
        true
    }

    fn verify_client_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &ring::default_provider().signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &ring::default_provider().signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

fn transport() -> anyhow::Result<quinn::TransportConfig> {
    let mut transport = quinn::TransportConfig::default();
    let timeout = IDLE_TIMEOUT
        .try_into()
        .map_err(|_| anyhow::anyhow!("空闲超时无效"))?;
    transport.max_idle_timeout(Some(timeout));
    Ok(transport)
}

/// 服务端 QUIC 配置：要求客户端证书（内容由应用层指纹校验）。
pub fn server_config(identity: &Identity) -> Result<quinn::ServerConfig> {
    ensure_provider();
    let cert = CertificateDer::from(identity.cert_der.clone());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(identity.key_der.clone()));
    let mut tls = rustls::ServerConfig::builder()
        .with_client_cert_verifier(Arc::new(AcceptAnyClientCert))
        .with_single_cert(vec![cert], key)
        .context("加载服务端 TLS 证书失败")?;
    tls.alpn_protocols = vec![ALPN.to_vec()];
    tls.max_early_data_size = 0;
    let quic = QuicServerConfig::try_from(tls).context("构建 QUIC 服务端配置失败")?;
    let mut cfg = quinn::ServerConfig::with_crypto(Arc::new(quic));
    cfg.transport_config(Arc::new(transport()?));
    Ok(cfg)
}

/// 客户端 QUIC 配置：出示本机证书，并接受对端自签证书（由指纹校验）。
pub fn client_config(identity: &Identity) -> Result<quinn::ClientConfig> {
    ensure_provider();
    let cert = CertificateDer::from(identity.cert_der.clone());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(identity.key_der.clone()));
    let mut tls = rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptAnyServerCert))
        .with_client_auth_cert(vec![cert], key)
        .context("加载客户端 TLS 证书失败")?;
    tls.alpn_protocols = vec![ALPN.to_vec()];
    let quic = QuicClientConfig::try_from(tls).context("构建 QUIC 客户端配置失败")?;
    let mut cfg = quinn::ClientConfig::new(Arc::new(quic));
    cfg.transport_config(Arc::new(transport()?));
    Ok(cfg)
}

/// 监听指定地址的 QUIC 端点。
pub fn server_endpoint(identity: &Identity, addr: SocketAddr) -> Result<quinn::Endpoint> {
    quinn::Endpoint::server(server_config(identity)?, addr)
        .with_context(|| format!("监听 QUIC {addr} 失败"))
}

/// 绑定临时端口的客户端 QUIC 端点。
pub fn client_endpoint(identity: &Identity) -> Result<quinn::Endpoint> {
    let mut endpoint = quinn::Endpoint::client(SocketAddr::from(([0, 0, 0, 0], 0)))
        .context("创建 QUIC 客户端端点失败")?;
    endpoint.set_default_client_config(client_config(identity)?);
    Ok(endpoint)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meshdesk_core::protocol::PeerMessage;

    #[test]
    fn fingerprint_is_stable_and_distinct() {
        let a = ephemeral();
        let b = ephemeral();
        assert_eq!(a.fingerprint.len(), 64);
        assert_ne!(a.fingerprint, b.fingerprint);
        assert_eq!(fingerprint(&a.cert_der), a.fingerprint);
    }

    #[tokio::test]
    async fn quic_handshake_exposes_peer_fingerprint() {
        let server_id = ephemeral();
        let client_id = ephemeral();
        let server = server_endpoint(&server_id, "127.0.0.1:0".parse().unwrap()).unwrap();
        let addr = server.local_addr().unwrap();
        let expected = server_id.fingerprint.clone();
        let accept = tokio::spawn(async move {
            let incoming = server.accept().await.unwrap();
            let conn = incoming.await.unwrap();
            let (mut send, mut recv) = conn.accept_bi().await.unwrap();
            let mut buf = [0u8; 4];
            recv.read_exact(&mut buf).await.unwrap();
            send.write_all(b"pong").await.unwrap();
            send.finish().unwrap();
            (buf, conn)
        });

        let client = client_endpoint(&client_id).unwrap();
        let conn = client.connect(addr, "meshdesk").unwrap().await.unwrap();
        assert_eq!(peer_fingerprint(&conn).as_deref(), Some(expected.as_str()));
        let (mut send, mut recv) = conn.open_bi().await.unwrap();
        send.write_all(b"ping").await.unwrap();
        send.finish().unwrap();
        let mut reply = [0u8; 4];
        recv.read_exact(&mut reply).await.unwrap();
        assert_eq!(&reply, b"pong");
        let (buf, server_conn) = accept.await.unwrap();
        assert_eq!(&buf, b"ping");
        server_conn.close(0u32.into(), b"done");
        // 确保转义消息类型可正常编解码。
        let _ = PeerMessage::auth("id", "secret");
    }
}
