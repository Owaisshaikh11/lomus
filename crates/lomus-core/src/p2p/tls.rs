use super::discovery::detect_tailscale_ip;
use crate::credentials::{CredentialStore, TlsIdentity};
use crate::error::CoreError;
use rcgen::{CertificateParams, KeyPair};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::{DigitallySignedStruct, SignatureScheme};
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use subtle::ConstantTimeEq;
use uuid::Uuid;

/// Computes the lowercase hex SHA-256 fingerprint of a DER-encoded X.509 certificate.
pub fn cert_sha256_fingerprint(cert_der: &[u8]) -> String {
    hex::encode(Sha256::digest(cert_der))
}

/// Generates a fresh self-signed TLS keypair and SHA-256 certificate fingerprint for a **Device**.
pub fn generate_tls_identity(device_name: &str) -> Result<TlsIdentity, CoreError> {
    let sanitized_host: String = device_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let host_label = sanitized_host.trim_matches('-');
    let local_dns = if host_label.is_empty() {
        "lomus-device.local".to_string()
    } else {
        format!("{host_label}.local")
    };

    let mut sans = vec![
        "localhost".to_string(),
        "127.0.0.1".to_string(),
        "::1".to_string(),
        "lomus.local".to_string(),
        local_dns,
    ];
    if let Some(ts_ip) = detect_tailscale_ip() {
        sans.push(ts_ip.to_string());
    }

    let params = CertificateParams::new(sans)
        .map_err(|err| CoreError::Tls(format!("invalid certificate SANs: {err}")))?;
    let key_pair = KeyPair::generate()
        .map_err(|err| CoreError::Tls(format!("failed to generate TLS keypair: {err}")))?;
    let cert = params
        .self_signed(&key_pair)
        .map_err(|err| CoreError::Tls(format!("failed to self-sign certificate: {err}")))?;

    let fingerprint = cert_sha256_fingerprint(cert.der().as_ref());
    Ok(TlsIdentity {
        cert_pem: cert.pem(),
        key_pem: key_pair.serialize_pem(),
        fingerprint,
    })
}

/// Loads an existing [`TlsIdentity`] from `credentials` or generates and persists a new one.
pub fn ensure_tls_identity(
    credentials: &dyn CredentialStore,
    device_id: Uuid,
    device_name: &str,
) -> Result<TlsIdentity, CoreError> {
    if let Some(existing) = credentials.load_tls_identity(device_id)? {
        return Ok(existing);
    }
    let identity = generate_tls_identity(device_name)?;
    credentials.save_tls_identity(device_id, &identity)?;
    Ok(identity)
}

#[allow(deprecated)]
fn ring_provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Builds a `rustls::ServerConfig` from a **Device**'s [`TlsIdentity`].
pub fn build_rustls_server_config(
    identity: &TlsIdentity,
) -> Result<Arc<rustls::ServerConfig>, CoreError> {
    let certs: Vec<CertificateDer<'static>> =
        CertificateDer::pem_slice_iter(identity.cert_pem.as_bytes())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|err| {
                CoreError::Tls(format!("failed to parse device certificate PEM: {err}"))
            })?;
    if certs.is_empty() {
        return Err(CoreError::Tls(
            "device certificate PEM contained no certificates".to_string(),
        ));
    }
    let key = PrivateKeyDer::from_pem_slice(identity.key_pem.as_bytes())
        .map_err(|err| CoreError::Tls(format!("failed to parse device private key PEM: {err}")))?;

    let provider = ring_provider();
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|err| CoreError::Tls(format!("TLS protocol config error: {err}")))?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|err| CoreError::Tls(format!("invalid TLS server keypair: {err}")))?;

    Ok(Arc::new(config))
}

#[derive(Debug)]
struct PinnedFingerprintVerifier {
    expected_fingerprint: String,
    provider: Arc<CryptoProvider>,
}

impl PinnedFingerprintVerifier {
    fn new(expected_fingerprint: &str) -> Self {
        Self {
            expected_fingerprint: expected_fingerprint.trim().to_ascii_lowercase(),
            provider: ring_provider(),
        }
    }
}

impl ServerCertVerifier for PinnedFingerprintVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let actual = cert_sha256_fingerprint(end_entity.as_ref());
        let matches = actual.len() == self.expected_fingerprint.len()
            && bool::from(
                actual
                    .as_bytes()
                    .ct_eq(self.expected_fingerprint.as_bytes()),
            );
        if matches {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure,
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(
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
        verify_tls13_signature(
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

/// Builds a `reqwest::Client` that strictly pins the remote **Device**'s SHA-256 `tls_fingerprint`.
pub fn build_pinned_https_client(expected_fingerprint: &str) -> Result<reqwest::Client, CoreError> {
    let provider = ring_provider();
    let client_config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|err| CoreError::Tls(format!("TLS client protocol error: {err}")))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedFingerprintVerifier::new(
            expected_fingerprint,
        )))
        .with_no_client_auth();

    reqwest::Client::builder()
        .use_preconfigured_tls(client_config)
        .build()
        .map_err(CoreError::from)
}
