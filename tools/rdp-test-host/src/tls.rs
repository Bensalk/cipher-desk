//! The test host's TLS certificate and key, read from PEM files.
//!
//! The app's own copy of the IronRDP server leaves out its file-loading
//! helper, so the test host does this itself.

use std::path::Path;
use std::sync::Arc;

use anyhow::Context as _;
use ironrdp_server::tokio_rustls::rustls::pki_types::pem::PemObject as _;
use ironrdp_server::tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};
use ironrdp_server::tokio_rustls::{rustls, TlsAcceptor};
use x509_cert::der::Decode as _;

pub struct Identity {
    certs: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
    /// The certificate's public key, which NLA (CredSSP) binds to.
    pub pub_key: Vec<u8>,
}

impl Identity {
    pub fn from_pem_files(cert: &Path, key: &Path) -> anyhow::Result<Self> {
        let certs = CertificateDer::pem_file_iter(cert)
            .with_context(|| format!("reading {cert:?}"))?
            .collect::<Result<Vec<_>, _>>()
            .with_context(|| format!("reading {cert:?}"))?;
        let key = PrivateKeyDer::from_pem_file(key).with_context(|| format!("reading {key:?}"))?;
        let first = certs.first().context("no certificate")?;
        let parsed = x509_cert::Certificate::from_der(first).context("parsing the certificate")?;
        let pub_key = parsed
            .tbs_certificate()
            .subject_public_key_info()
            .subject_public_key
            .as_bytes()
            .context("public key is not whole bytes")?
            .to_owned();
        Ok(Self {
            certs,
            key,
            pub_key,
        })
    }

    pub fn acceptor(&self) -> anyhow::Result<TlsAcceptor> {
        // Same ring provider as the app's host (rust/host/src/identity.rs).
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .context("TLS versions")?
            .with_no_client_auth()
            .with_single_cert(self.certs.clone(), self.key.clone_key())
            .context("bad certificate/key")?;
        Ok(TlsAcceptor::from(Arc::new(config)))
    }
}
