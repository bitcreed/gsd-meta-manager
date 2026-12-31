//! The inference upstream and its test seam. The seam is a Rust value, never read from the
//! environment, so the driver cannot re-route the token. TLS is Linux-only, like the server's
//! sandbox.

use std::io;
use std::net::SocketAddr;
#[cfg(target_os = "linux")]
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
#[cfg(target_os = "linux")]
use tokio_rustls::TlsConnector;

/// Covers name lookup, TCP and TLS together.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// Room for the first packet and two retries; three dead addresses leave half of
/// [`CONNECT_TIMEOUT`].
pub(crate) const DIAL_TIMEOUT: Duration = Duration::from_secs(5);

/// Never resolves a name, so a caller that vetted the addresses knows where it connects. `NotFound`
/// when there is none.
pub(crate) async fn dial_first(
    addrs: impl IntoIterator<Item = SocketAddr>,
    limit: Duration,
) -> io::Result<TcpStream> {
    let mut last = io::Error::new(io::ErrorKind::NotFound, "the host has no address");
    for addr in addrs {
        match tokio::time::timeout(limit, TcpStream::connect(addr)).await {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(e)) => last = e,
            Err(_) => {
                last = io::Error::new(io::ErrorKind::TimedOut, "the address did not answer");
            }
        }
    }
    Err(last)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Upstream {
    /// `host` is also the SNI name and the certificate name.
    Tls { host: String, port: u16 },
    /// The test seam; never built from the environment.
    Plain(SocketAddr),
}

impl Upstream {
    pub fn anthropic() -> Self {
        Upstream::Tls {
            host: super::INFERENCE_HOST.to_owned(),
            port: 443,
        }
    }
}

pub trait UpstreamIo: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> UpstreamIo for T {}

pub type UpstreamStream = Box<dyn UpstreamIo>;

/// TLS configuration built once, so each request only pays the handshake.
pub struct Connector {
    upstream: Upstream,
    #[cfg(target_os = "linux")]
    tls: Option<TlsConnector>,
}

impl Connector {
    /// ALPN is pinned to `http/1.1`: the proxy writes HTTP/1.1, so `h2` would be a protocol error.
    #[cfg(target_os = "linux")]
    pub fn new(upstream: Upstream) -> io::Result<Self> {
        let tls = match &upstream {
            Upstream::Plain(_) => None,
            Upstream::Tls { .. } => Some(TlsConnector::from(Arc::new(tls_client_config()?))),
        };
        Ok(Connector { upstream, tls })
    }

    /// No TLS stack off Linux: refused outright, never downgraded or unverified.
    #[cfg(not(target_os = "linux"))]
    pub fn new(upstream: Upstream) -> io::Result<Self> {
        match upstream {
            Upstream::Plain(_) => Ok(Connector { upstream }),
            Upstream::Tls { .. } => Err(tls_unsupported()),
        }
    }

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
                let addrs = tokio::net::lookup_host((host.as_str(), *port)).await?;
                let tcp = dial_first(addrs, DIAL_TIMEOUT).await?;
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

/// The provider is passed explicitly; no process-global default is relied on.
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

    /// Linux keeps one connection for a listener with backlog 0 and drops the SYN of the
    /// next one: an address that never answers, without a network.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_dead_address_leaves_time_for_the_next_one() {
        let limit = Duration::from_millis(200);
        let socket = tokio::net::TcpSocket::new_v4().expect("a socket");
        socket
            .bind("127.0.0.1:0".parse().expect("an address"))
            .expect("bind");
        let full = socket.listen(0).expect("listen");
        let dead = full.local_addr().expect("its address");
        let mut held = Vec::new();
        while let Ok(stream) = tokio::time::timeout(limit, TcpStream::connect(dead)).await {
            held.push(stream.expect("a connection in the backlog"));
            assert!(held.len() < 16, "the backlog never filled");
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind the live one");
        let live = listener.local_addr().expect("its address");

        let stream = dial_first([dead, live], limit)
            .await
            .expect("the live address is reached");
        assert_eq!(stream.peer_addr().expect("a peer"), live);

        let err = dial_first([dead], limit).await.expect_err("dead");
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        let err = dial_first([], limit).await.expect_err("no address");
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }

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
