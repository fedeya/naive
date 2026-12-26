//! TLS for the connections of plugins. The system says which servers to trust.
use std::{io, sync::OnceLock};

use rustls_platform_verifier::BuilderVerifierExt;
use tokio::net::TcpStream;
use tokio_rustls::{
    TlsConnector,
    client::TlsStream,
    rustls::{self, ClientConfig, crypto::aws_lc_rs, pki_types::ServerName},
};

/// Loading the settings takes a moment, so wait for the first connection.
fn connector() -> io::Result<TlsConnector> {
    static SHARED: OnceLock<Result<TlsConnector, rustls::Error>> = OnceLock::new();
    let shared = SHARED.get_or_init(|| {
        let config = ClientConfig::builder_with_provider(aws_lc_rs::default_provider().into())
            .with_safe_default_protocol_versions()?
            .with_platform_verifier()?
            .with_no_client_auth();
        Ok(TlsConnector::from(std::sync::Arc::new(config)))
    });
    shared.clone().map_err(io::Error::other)
}

/// Encrypt the connection and check that the certificate belongs to the host.
pub async fn wrap(stream: TcpStream, host: &str) -> io::Result<TlsStream<TcpStream>> {
    let name = ServerName::try_from(host.to_owned()).map_err(io::Error::other)?;
    connector()?.connect(name, stream).await
}
