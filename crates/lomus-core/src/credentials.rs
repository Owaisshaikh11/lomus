use crate::error::CoreError;
use std::collections::HashMap;
use std::sync::Mutex;
use uuid::Uuid;

/// Edge adapter trait for storing and retrieving per-**Device** bearer tokens.
pub trait CredentialStore: Send + Sync {
    fn save_token(&self, device_id: Uuid, token: &str) -> Result<(), CoreError>;
    fn load_token(&self, device_id: Uuid) -> Result<Option<String>, CoreError>;
}

/// Ephemeral in-memory [`CredentialStore`] for isolated tests.
#[derive(Default)]
pub struct MemoryCredentialStore {
    tokens: Mutex<HashMap<Uuid, String>>,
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
}
