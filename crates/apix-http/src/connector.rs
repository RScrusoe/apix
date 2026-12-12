use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use rustls::ClientConfig;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, ring as ring_provider};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use rustls_platform_verifier::BuilderVerifierExt;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

use crate::SendError;
use crate::timing::ConnectionPhases;

pub(crate) trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Target {
    pub https: bool,
    /// Without IPv6 brackets.
    pub host: String,
    pub port: u16,
}

pub(crate) struct Connected {
    pub io: Box<dyn Io>,
    pub negotiated_h2: bool,
    pub phases: ConnectionPhases,
}

/// Opens instrumented connections. TLS configs are built on first use because loading the
/// platform trust store is not free and plain-http sessions never need it.
#[derive(Default)]
pub(crate) struct Connector {
    verifying: Mutex<Option<Arc<ClientConfig>>>,
    insecure: Mutex<Option<Arc<ClientConfig>>>,
}

impl Connector {
    pub async fn connect(&self, target: &Target, insecure: bool) -> Result<Connected, SendError> {
        let (addresses, dns) = resolve(target).await?;
        let connect_started = Instant::now();
        let tcp = connect_any(&addresses).await?;
        let connect = connect_started.elapsed();
        let mut phases = ConnectionPhases {
            dns,
            connect: Some(connect),
            tls: None,
        };
        if !target.https {
            return Ok(Connected {
                io: Box::new(tcp),
                negotiated_h2: false,
                phases,
            });
        }
        let config = self.tls_config(insecure)?;
        let server_name = ServerName::try_from(target.host.clone())
            .map_err(|error| SendError::InvalidUrl(format!("bad TLS server name: {error}")))?;
        let tls_started = Instant::now();
        let stream = TlsConnector::from(config)
            .connect(server_name, tcp)
            .await
            .map_err(|error| SendError::Tls(error.to_string()))?;
        phases.tls = Some(tls_started.elapsed());
        let negotiated_h2 = stream.get_ref().1.alpn_protocol() == Some(b"h2");
        Ok(Connected {
            io: Box::new(stream),
            negotiated_h2,
            phases,
        })
    }

    fn tls_config(&self, insecure: bool) -> Result<Arc<ClientConfig>, SendError> {
        let slot = if insecure {
            &self.insecure
        } else {
            &self.verifying
        };
        let mut slot = slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(config) = slot.as_ref() {
            return Ok(config.clone());
        }
        let config = Arc::new(build_tls_config(insecure)?);
        *slot = Some(config.clone());
        Ok(config)
    }
}

// aws-lc-rs (the non-deprecated default) needs a C++ toolchain; ring is enough here.
#[allow(deprecated)]
fn build_tls_config(insecure: bool) -> Result<ClientConfig, SendError> {
    let provider = Arc::new(ring_provider::default_provider());
    let builder = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|error| SendError::Tls(error.to_string()))?;
    let mut config = if insecure {
        builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AcceptAnyCertificate { provider }))
            .with_no_client_auth()
    } else {
        builder
            .with_platform_verifier()
            .map_err(|error| SendError::Tls(error.to_string()))?
            .with_no_client_auth()
    };
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(config)
}

async fn resolve(
    target: &Target,
) -> Result<(Vec<SocketAddr>, Option<std::time::Duration>), SendError> {
    if let Ok(ip) = target.host.parse::<IpAddr>() {
        return Ok((vec![SocketAddr::new(ip, target.port)], None));
    }
    let started = Instant::now();
    let addresses: Vec<SocketAddr> = tokio::net::lookup_host((target.host.as_str(), target.port))
        .await
        .map_err(|error| SendError::Dns(format!("{}: {error}", target.host)))?
        .collect();
    let elapsed = started.elapsed();
    if addresses.is_empty() {
        return Err(SendError::Dns(format!(
            "{}: no addresses found",
            target.host
        )));
    }
    Ok((addresses, Some(elapsed)))
}

async fn connect_any(addresses: &[SocketAddr]) -> Result<TcpStream, SendError> {
    let mut last_error = None;
    for address in addresses {
        match TcpStream::connect(address).await {
            Ok(stream) => {
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Err(error) => last_error = Some(format!("{address}: {error}")),
        }
    }
    Err(SendError::Connect(
        last_error.unwrap_or_else(|| "no addresses to connect to".into()),
    ))
}

#[derive(Debug)]
struct AcceptAnyCertificate {
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for AcceptAnyCertificate {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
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
            &self.provider.signature_verification_algorithms,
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
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(host: &str, port: u16) -> Target {
        Target {
            https: false,
            host: host.into(),
            port,
        }
    }

    #[tokio::test]
    async fn ip_literals_skip_dns_and_report_none() {
        let (addresses, dns) = resolve(&target("127.0.0.1", 80)).await.unwrap();
        assert_eq!(addresses, vec!["127.0.0.1:80".parse().unwrap()]);
        assert_eq!(dns, None);
    }

    #[tokio::test]
    async fn hostnames_are_resolved_and_timed() {
        let (addresses, dns) = resolve(&target("localhost", 80)).await.unwrap();
        assert!(!addresses.is_empty());
        assert!(dns.is_some());
    }

    #[tokio::test]
    async fn unresolvable_names_map_to_dns_errors() {
        let error = resolve(&target("no-such-host.invalid", 80))
            .await
            .err()
            .unwrap();
        assert!(matches!(error, SendError::Dns(_)));
    }

    #[tokio::test]
    async fn refused_connections_map_to_connect_errors() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let error = Connector::default()
            .connect(&target("127.0.0.1", port), false)
            .await;
        assert!(matches!(error, Err(SendError::Connect(_))));
    }
}
