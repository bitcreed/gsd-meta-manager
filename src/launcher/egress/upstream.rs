//! The inference upstream and its test seam (28.1-01, RESEARCH Pattern 2).
//!
//! Production dials `api.anthropic.com:443` and speaks TLS (rustls with the aws-lc-rs
//! provider and the compiled-in Mozilla roots). A test hands the server
//! [`Upstream::Plain`], a loopback `SocketAddr` of an in-process stub, so the whole
//! request path runs in CI with no network. The seam is a Rust value: it is never
//! read from the environment, so nothing the driver can set re-routes the token.
//!
//! The TLS upstream exists only in the Linux build: the rustls crates are a
//! Linux-only dependency, because only the Linux bwrap posture starts the egress
//! server. Off Linux, [`Connector::new`] refuses [`Upstream::Tls`] with
//! `io::ErrorKind::Unsupported`; a plain upstream still works.

use std::io;
use std::net::SocketAddr;
#[cfg(target_os = "linux")]
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
#[cfg(target_os = "linux")]
use tokio_rustls::TlsConnector;

/// How long dialling the upstream (TCP, and TLS on top of it) may take in total.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// Where inference requests go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Upstream {
    /// TLS to `host:port`; `host` is also the SNI name and the name the
    /// certificate must match.
    Tls { host: String, port: u16 },
    /// Plain TCP to `addr`. The test seam; never built from the environment.
    Plain(SocketAddr),
}

impl Upstream {
    /// The production upstream: `api.anthropic.com:443`.
    pub fn anthropic() -> Self {
        Upstream::Tls {
            host: super::INFERENCE_HOST.to_owned(),
            port: 443,
        }
    }
}

/// A connected upstream byte stream, TLS or plain.
pub trait UpstreamIo: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> UpstreamIo for T {}

/// A boxed [`UpstreamIo`].
pub type UpstreamStream = Box<dyn UpstreamIo>;

/// An [`Upstream`] with its TLS client configuration built once, so each request
/// only pays for the handshake.
pub struct Connector {
    upstream: Upstream,
    #[cfg(target_os = "linux")]
    tls: Option<TlsConnector>,
}

impl Connector {
    /// Prepare to dial `upstream`. Builds the rustls configuration for a TLS
    /// upstream: the aws-lc-rs provider (post-quantum X25519MLKEM768 offered
    /// first), the webpki root set, and ALPN pinned to `http/1.1` (RESEARCH
    /// Pitfall 5: the proxy writes HTTP/1.1, so an `h2` negotiation would be a
    /// protocol error).
    #[cfg(target_os = "linux")]
    pub fn new(upstream: Upstream) -> io::Result<Self> {
        let tls = match &upstream {
            Upstream::Plain(_) => None,
            Upstream::Tls { .. } => Some(TlsConnector::from(Arc::new(tls_client_config()?))),
        };
        Ok(Connector { upstream, tls })
    }

    /// Prepare to dial `upstream`. Off Linux there is no TLS stack, so a
    /// [`Upstream::Tls`] is refused outright (never downgraded or left
    /// unverified). Unreachable at runtime: `decide` never yields
    /// `Posture::BwrapScope` off Linux.
    #[cfg(not(target_os = "linux"))]
    pub fn new(upstream: Upstream) -> io::Result<Self> {
        match upstream {
            Upstream::Plain(_) => Ok(Connector { upstream }),
            Upstream::Tls { .. } => Err(tls_unsupported()),
        }
    }

    /// Dial the upstream within [`CONNECT_TIMEOUT`].
    pub async fn connect(&self) -> io::Result<UpstreamStream> {
        match tokio::time::timeout(CONNECT_TIMEOUT, self.dial()).await {
            Ok(result) => result,
            Err(_) => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "upstream connect timed out",
            )),
        }
    }

    #[cfg(target_os = "linux")]
    async fn dial(&self) -> io::Result<UpstreamStream> {
        match (&self.upstream, &self.tls) {
            (Upstream::Plain(addr), _) => Ok(Box::new(TcpStream::connect(addr).await?)),
            (Upstream::Tls { host, port }, Some(tls)) => {
                let name = rustls::pki_types::ServerName::try_from(host.clone())
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
                let tcp = TcpStream::connect((host.as_str(), *port)).await?;
                Ok(Box::new(tls.connect(name, tcp).await?))
            }
            (Upstream::Tls { .. }, None) => Err(io::Error::other("TLS upstream without a config")),
        }
    }

    #[cfg(not(target_os = "linux"))]
    async fn dial(&self) -> io::Result<UpstreamStream> {
        match &self.upstream {
            Upstream::Plain(addr) => Ok(Box::new(TcpStream::connect(addr).await?)),
            Upstream::Tls { .. } => Err(tls_unsupported()),
        }
    }
}

/// The egress TLS client configuration, built once per [`Connector`].
///
/// The provider is passed explicitly through `builder_with_provider`; no
/// process-global default provider is installed or relied on.
#[cfg(target_os = "linux")]
fn tls_client_config() -> io::Result<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(io::Error::other)?
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(config)
}

#[cfg(not(target_os = "linux"))]
fn tls_unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "the TLS upstream exists only in the Linux build",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_production_upstream_is_the_inference_host_on_443() {
        assert_eq!(
            Upstream::anthropic(),
            Upstream::Tls {
                host: "api.anthropic.com".to_owned(),
                port: 443
            }
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_tls_connector_builds_with_the_aws_lc_rs_provider() {
        Connector::new(Upstream::anthropic()).expect("a rustls config");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_tls_client_prefers_post_quantum_key_exchange() {
        let config = tls_client_config().expect("a rustls config");
        let first = config
            .crypto_provider()
            .kx_groups
            .first()
            .expect("a key-exchange group");
        assert_eq!(first.name(), rustls::NamedGroup::X25519MLKEM768);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_tls_client_keeps_tls12_and_tls13_suites() {
        let config = tls_client_config().expect("a rustls config");
        let versions: Vec<_> = config
            .crypto_provider()
            .cipher_suites
            .iter()
            .map(|suite| suite.version().version)
            .collect();
        assert!(versions.contains(&rustls::ProtocolVersion::TLSv1_2));
        assert!(versions.contains(&rustls::ProtocolVersion::TLSv1_3));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_tls_client_pins_alpn_to_http_1_1() {
        let config = tls_client_config().expect("a rustls config");
        assert_eq!(config.alpn_protocols, vec![b"http/1.1".to_vec()]);
    }
}
