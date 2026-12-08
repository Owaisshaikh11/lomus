use crate::error::CoreError;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Mutex;
use uuid::Uuid;

/// Per-**Device** self-signed TLS keypair and SHA-256 certificate fingerprint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TlsIdentity {
    pub cert_pem: String,
    pub key_pem: String,
    pub fingerprint: String,
}

/// Edge adapter trait for storing and retrieving per-**Device** bearer tokens and TLS identities.
pub trait CredentialStore: Send + Sync {
    fn save_token(&self, device_id: Uuid, token: &str) -> Result<(), CoreError>;
    fn load_token(&self, device_id: Uuid) -> Result<Option<String>, CoreError>;
    fn save_tls_identity(&self, device_id: Uuid, identity: &TlsIdentity) -> Result<(), CoreError>;
    fn load_tls_identity(&self, device_id: Uuid) -> Result<Option<TlsIdentity>, CoreError>;
}

/// Ephemeral in-memory [`CredentialStore`] for isolated tests.
#[derive(Default)]
pub struct MemoryCredentialStore {
    tokens: Mutex<HashMap<Uuid, String>>,
    tls_identities: Mutex<HashMap<Uuid, TlsIdentity>>,
}

impl MemoryCredentialStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl CredentialStore for MemoryCredentialStore {
    fn save_token(&self, device_id: Uuid, token: &str) -> Result<(), CoreError> {
        let mut guard = self.tokens.lock().expect("credential mutex poisoned");
        guard.insert(device_id, token.to_string());
        Ok(())
    }

    fn load_token(&self, device_id: Uuid) -> Result<Option<String>, CoreError> {
        let guard = self.tokens.lock().expect("credential mutex poisoned");
        Ok(guard.get(&device_id).cloned())
    }

    fn save_tls_identity(&self, device_id: Uuid, identity: &TlsIdentity) -> Result<(), CoreError> {
        let mut guard = self
            .tls_identities
            .lock()
            .expect("tls identity mutex poisoned");
        guard.insert(device_id, identity.clone());
        Ok(())
    }

    fn load_tls_identity(&self, device_id: Uuid) -> Result<Option<TlsIdentity>, CoreError> {
        let guard = self
            .tls_identities
            .lock()
            .expect("tls identity mutex poisoned");
        Ok(guard.get(&device_id).cloned())
    }
}
