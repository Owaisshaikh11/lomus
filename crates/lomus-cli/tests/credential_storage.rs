use lomus_cli::{DesktopCredentialStore, KeyringError, KeyringPort, OsKeyringPort};
use lomus_core::{CredentialStore, TlsIdentity};
use std::collections::HashMap;
use std::sync::Mutex;
use tempfile::TempDir;
use uuid::Uuid;

struct MockKeyringPort {
    available: bool,
    entries: Mutex<HashMap<(String, String), String>>,
}

impl MockKeyringPort {
    fn available() -> Self {
        Self {
            available: true,
            entries: Mutex::new(HashMap::new()),
        }
    }

    fn unavailable() -> Self {
        Self {
            available: false,
            entries: Mutex::new(HashMap::new()),
        }
    }
}

impl KeyringPort for MockKeyringPort {
    fn set_secret(&self, service: &str, key: &str, value: &str) -> Result<(), KeyringError> {
        if !self.available {
            return Err(KeyringError::Unavailable(
                "no secret service daemon".to_string(),
            ));
        }
        self.entries
            .lock()
            .unwrap()
            .insert((service.to_string(), key.to_string()), value.to_string());
        Ok(())
    }

    fn get_secret(&self, service: &str, key: &str) -> Result<Option<String>, KeyringError> {
        if !self.available {
            return Err(KeyringError::Unavailable(
                "no secret service daemon".to_string(),
            ));
        }
        Ok(self
            .entries
            .lock()
            .unwrap()
            .get(&(service.to_string(), key.to_string()))
            .cloned())
    }

    fn delete_secret(&self, service: &str, key: &str) -> Result<(), KeyringError> {
        if !self.available {
            return Err(KeyringError::Unavailable(
                "no secret service daemon".to_string(),
            ));
        }
        self.entries
            .lock()
            .unwrap()
            .remove(&(service.to_string(), key.to_string()));
        Ok(())
    }
}

#[test]
fn desktop_credential_store_prefers_os_keyring_without_writing_fallback_files() {
    let tmp = TempDir::new().unwrap();
    let fallback_path = tmp.path().join("credentials.json");
    let store = DesktopCredentialStore::new(Some(MockKeyringPort::available()), &fallback_path);

    let device_id = Uuid::new_v4();
    let tls = TlsIdentity {
        cert_pem: "CERT".to_string(),
        key_pem: "KEY".to_string(),
        fingerprint: "abcd".to_string(),
    };

    store.save_token(device_id, "secret-token").unwrap();
    store.save_tls_identity(device_id, &tls).unwrap();

    assert_eq!(
        store.load_token(device_id).unwrap().as_deref(),
        Some("secret-token")
    );
    assert_eq!(store.load_tls_identity(device_id).unwrap(), Some(tls));

    // Secrets live only in OS keyring, not written to plaintext fallback files.
    assert!(!fallback_path.exists());
    assert!(!tmp.path().join("tls_identities.json").exists());
}

#[test]
fn desktop_credential_store_falls_back_to_0600_files_when_keyring_unavailable() {
    let tmp = TempDir::new().unwrap();
    let fallback_path = tmp.path().join("credentials.json");
    let store = DesktopCredentialStore::new(Some(MockKeyringPort::unavailable()), &fallback_path);

    let device_id = Uuid::new_v4();
    let tls = TlsIdentity {
        cert_pem: "CERT-FB".to_string(),
        key_pem: "KEY-FB".to_string(),
        fingerprint: "ef01".to_string(),
    };

    store.save_token(device_id, "fallback-token").unwrap();
    store.save_tls_identity(device_id, &tls).unwrap();

    assert!(fallback_path.exists());
    assert!(tmp.path().join("tls_identities.json").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&fallback_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(tmp.path().join("tls_identities.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }

    // Re-opening reads persisted fallback values cleanly.
    let reloaded =
        DesktopCredentialStore::new(Some(MockKeyringPort::unavailable()), &fallback_path);
    assert_eq!(
        reloaded.load_token(device_id).unwrap().as_deref(),
        Some("fallback-token")
    );
    assert_eq!(reloaded.load_tls_identity(device_id).unwrap(), Some(tls));
}

#[test]
fn os_keyring_adapter_round_trip_or_clean_fallback() {
    let tmp = TempDir::new().unwrap();
    let fallback_path = tmp.path().join("credentials.json");
    let store = DesktopCredentialStore::with_os_keyring(&fallback_path);
    let device_id = Uuid::new_v4();

    store.save_token(device_id, "smoke-token").unwrap();
    assert_eq!(
        store.load_token(device_id).unwrap().as_deref(),
        Some("smoke-token")
    );

    // Clean up if a real Secret Service daemon was active on the host.
    let _ = OsKeyringPort.delete_secret("lomus", &format!("token:{device_id}"));
}
