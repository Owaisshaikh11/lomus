use lomus_core::{CoreError, CredentialStore, TlsIdentity};
use serde::{Serialize, de::DeserializeOwned};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const KEYRING_SERVICE: &str = "lomus";
const KEYRING_B64_PREFIX: &str = "lomus-b64-v1:";
const B64_URL_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Encodes a secret as single-line, INI-safe ASCII (`lomus-b64-v1:<base64url>`).
///
/// GNOME Keyring's plaintext INI backend (`GKeyFile`) can corrupt the keyring file if a secret
/// contains unescaped newlines or backslashes (such as PEM certificates in `TlsIdentity` JSON).
pub fn encode_keyring_secret(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(KEYRING_B64_PREFIX.len() + bytes.len().div_ceil(3) * 4);
    out.push_str(KEYRING_B64_PREFIX);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_URL_ALPHABET[((n >> 18) & 0x3f) as usize] as char);
        out.push(B64_URL_ALPHABET[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64_URL_ALPHABET[((n >> 6) & 0x3f) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(B64_URL_ALPHABET[(n & 0x3f) as usize] as char);
        }
    }
    out
}

/// Decodes a secret previously encoded with [`encode_keyring_secret`], passing through
/// unprefixed legacy values unchanged for backwards compatibility.
pub fn decode_keyring_secret(stored: &str) -> Result<String, KeyringError> {
    let Some(payload) = stored.strip_prefix(KEYRING_B64_PREFIX) else {
        return Ok(stored.to_string());
    };
    if payload.len() % 4 == 1 {
        return Err(KeyringError::Other(
            "invalid encoded keyring secret length".to_string(),
        ));
    }
    let mut bytes = Vec::with_capacity(payload.len() * 3 / 4);
    let raw = payload.as_bytes();
    for chunk in raw.chunks(4) {
        let mut vals = [0u32; 4];
        for (idx, &ch) in chunk.iter().enumerate() {
            vals[idx] = decode_b64_url_byte(ch)?;
        }
        let n = (vals[0] << 18) | (vals[1] << 12) | (vals[2] << 6) | vals[3];
        bytes.push(((n >> 16) & 0xff) as u8);
        if chunk.len() > 2 {
            bytes.push(((n >> 8) & 0xff) as u8);
        }
        if chunk.len() > 3 {
            bytes.push((n & 0xff) as u8);
        }
    }
    String::from_utf8(bytes)
        .map_err(|err| KeyringError::Other(format!("invalid UTF-8 in keyring secret: {err}")))
}

fn decode_b64_url_byte(ch: u8) -> Result<u32, KeyringError> {
    match ch {
        b'A'..=b'Z' => Ok((ch - b'A') as u32),
        b'a'..=b'z' => Ok((ch - b'a' + 26) as u32),
        b'0'..=b'9' => Ok((ch - b'0' + 52) as u32),
        b'-' => Ok(62),
        b'_' => Ok(63),
        _ => Err(KeyringError::Other(
            "invalid character in encoded keyring secret".to_string(),
        )),
    }
}

/// Errors returned by an OS keyring adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyringError {
    Unavailable(String),
    Other(String),
}

/// Edge port abstracting OS-native secret storage (Linux Secret Service / Windows Credential Manager).
pub trait KeyringPort: Send + Sync {
    fn set_secret(&self, key: &str, value: &str) -> Result<(), KeyringError>;
    fn get_secret(&self, key: &str) -> Result<Option<String>, KeyringError>;
}

/// Production [`KeyringPort`] backed by the `keyring` crate (Secret Service on Linux, Credential Manager on Windows).
#[derive(Debug, Default, Clone, Copy)]
pub struct OsKeyringPort;

impl OsKeyringPort {
    fn map_error(err: keyring::Error) -> KeyringError {
        match err {
            keyring::Error::NoDefaultStore
            | keyring::Error::NoStorageAccess(_)
            | keyring::Error::PlatformFailure(_)
            | keyring::Error::NotSupportedByStore(_) => KeyringError::Unavailable(err.to_string()),
            other => KeyringError::Other(other.to_string()),
        }
    }

    fn entry(key: &str) -> Result<keyring::Entry, KeyringError> {
        if std::env::var("LOMUS_DISABLE_OS_KEYRING")
            .ok()
            .is_some_and(|v| {
                let trimmed = v.trim();
                !trimmed.is_empty()
                    && !matches!(trimmed.to_ascii_lowercase().as_str(), "0" | "false" | "no")
            })
        {
            return Err(KeyringError::Unavailable(
                "OS keyring disabled via LOMUS_DISABLE_OS_KEYRING".to_string(),
            ));
        }
        if let Err(err) = keyring::Entry::store_status() {
            return Err(KeyringError::Unavailable(err.to_string()));
        }
        keyring::Entry::new(KEYRING_SERVICE, key).map_err(Self::map_error)
    }

    pub fn delete_secret(&self, key: &str) -> Result<(), KeyringError> {
        let entry = Self::entry(key)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(Self::map_error(err)),
        }
    }
}

impl KeyringPort for OsKeyringPort {
    fn set_secret(&self, key: &str, value: &str) -> Result<(), KeyringError> {
        let entry = Self::entry(key)?;
        let encoded = encode_keyring_secret(value);
        entry.set_password(&encoded).map_err(Self::map_error)
    }

    fn get_secret(&self, key: &str) -> Result<Option<String>, KeyringError> {
        let entry = Self::entry(key)?;
        match entry.get_password() {
            Ok(secret) => decode_keyring_secret(&secret).map(Some),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(Self::map_error(err)),
        }
    }
}

/// File-backed [`CredentialStore`] storing bearer tokens and TLS identities with `0600` permissions on Unix.
pub struct FileCredentialStore {
    tokens_path: PathBuf,
    tls_path: PathBuf,
}

impl FileCredentialStore {
    /// Creates a file store rooted at `tokens_path`, placing TLS identities in a sibling `tls_identities.json`.
    pub fn new(tokens_path: impl AsRef<Path>) -> Self {
        let tokens_path = tokens_path.as_ref().to_path_buf();
        let tls_path = tokens_path.with_file_name("tls_identities.json");
        Self {
            tokens_path,
            tls_path,
        }
    }

    fn read_json_map<V: DeserializeOwned>(path: &Path) -> Result<HashMap<String, V>, CoreError> {
        if !path.exists() {
            return Ok(HashMap::new());
        }
        let raw = fs::read_to_string(path)?;
        if raw.trim().is_empty() {
            return Ok(HashMap::new());
        }
        Ok(serde_json::from_str(&raw)?)
    }

    fn write_json_map<V: Serialize>(
        path: &Path,
        map: &HashMap<String, V>,
    ) -> Result<(), CoreError> {
        use std::io::Write;

        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let body = serde_json::to_string_pretty(map)?;
        let tmp_path = path.with_extension("json.tmp");
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp_path)?;
        file.write_all(body.as_bytes())?;
        file.sync_all()?;
        fs::rename(&tmp_path, path)?;
        Ok(())
    }
}

impl CredentialStore for FileCredentialStore {
    fn save_token(&self, device_id: Uuid, token: &str) -> Result<(), CoreError> {
        let mut map = Self::read_json_map::<String>(&self.tokens_path)?;
        map.insert(device_id.to_string(), token.to_string());
        Self::write_json_map(&self.tokens_path, &map)
    }

    fn load_token(&self, device_id: Uuid) -> Result<Option<String>, CoreError> {
        let map = Self::read_json_map::<String>(&self.tokens_path)?;
        Ok(map.get(&device_id.to_string()).cloned())
    }

    fn save_tls_identity(&self, device_id: Uuid, identity: &TlsIdentity) -> Result<(), CoreError> {
        let mut map = Self::read_json_map::<TlsIdentity>(&self.tls_path)?;
        map.insert(device_id.to_string(), identity.clone());
        Self::write_json_map(&self.tls_path, &map)
    }

    fn load_tls_identity(&self, device_id: Uuid) -> Result<Option<TlsIdentity>, CoreError> {
        let map = Self::read_json_map::<TlsIdentity>(&self.tls_path)?;
        Ok(map.get(&device_id.to_string()).cloned())
    }
}

/// Desktop [`CredentialStore`] preferring OS-secure storage via [`KeyringPort`] and falling back
/// automatically to `0600` [`FileCredentialStore`] when no Secret Service daemon is active.
pub struct DesktopCredentialStore<K: KeyringPort = OsKeyringPort> {
    keyring: Option<K>,
    fallback: FileCredentialStore,
}

impl DesktopCredentialStore<OsKeyringPort> {
    pub fn with_os_keyring(fallback_credentials_path: impl AsRef<Path>) -> Self {
        Self::new(Some(OsKeyringPort), fallback_credentials_path)
    }

    pub fn file_only(fallback_credentials_path: impl AsRef<Path>) -> Self {
        Self::new(None, fallback_credentials_path)
    }
}

/// Returns `"OS Keyring"` when an OS secret-service keyring is enabled and reachable, otherwise
/// `"local 0600 file"`.
pub fn detect_credential_storage_label(use_os_keyring: bool) -> &'static str {
    if !use_os_keyring
        || std::env::var_os("LOMUS_DISABLE_OS_KEYRING").is_some_and(|v| !v.is_empty())
    {
        return "local 0600 file";
    }
    match OsKeyringPort.get_secret("lomus:probe") {
        Ok(_) => "OS Keyring",
        Err(KeyringError::Unavailable(_)) => "local 0600 file",
        Err(KeyringError::Other(_)) => "OS Keyring",
    }
}

impl<K: KeyringPort> DesktopCredentialStore<K> {
    pub fn new(keyring: Option<K>, fallback_credentials_path: impl AsRef<Path>) -> Self {
        Self {
            keyring,
            fallback: FileCredentialStore::new(fallback_credentials_path),
        }
    }

    fn token_key(device_id: Uuid) -> String {
        format!("token:{device_id}")
    }

    fn tls_key(device_id: Uuid) -> String {
        format!("tls:{device_id}")
    }

    fn save_with_fallback(
        &self,
        key: &str,
        value: &str,
        on_fallback: impl FnOnce(&FileCredentialStore) -> Result<(), CoreError>,
    ) -> Result<(), CoreError> {
        if let Some(kr) = &self.keyring {
            match kr.set_secret(key, value) {
                Ok(()) => return Ok(()),
                Err(KeyringError::Unavailable(_)) => {}
                Err(KeyringError::Other(msg)) => return Err(CoreError::CredentialStore(msg)),
            }
        }
        on_fallback(&self.fallback)
    }

    fn load_with_fallback<T>(
        &self,
        key: &str,
        parse: impl FnOnce(&str) -> Result<T, CoreError>,
        on_fallback: impl FnOnce(&FileCredentialStore) -> Result<Option<T>, CoreError>,
    ) -> Result<Option<T>, CoreError> {
        if let Some(kr) = &self.keyring {
            match kr.get_secret(key) {
                Ok(Some(raw)) => return Ok(Some(parse(&raw)?)),
                Ok(None) | Err(KeyringError::Unavailable(_)) => {}
                Err(KeyringError::Other(msg)) => return Err(CoreError::CredentialStore(msg)),
            }
        }
        on_fallback(&self.fallback)
    }
}

impl<K: KeyringPort> CredentialStore for DesktopCredentialStore<K> {
    fn save_token(&self, device_id: Uuid, token: &str) -> Result<(), CoreError> {
        let key = Self::token_key(device_id);
        self.save_with_fallback(&key, token, |fb| fb.save_token(device_id, token))
    }

    fn load_token(&self, device_id: Uuid) -> Result<Option<String>, CoreError> {
        let key = Self::token_key(device_id);
        self.load_with_fallback(
            &key,
            |raw| Ok(raw.to_string()),
            |fb| fb.load_token(device_id),
        )
    }

    fn save_tls_identity(&self, device_id: Uuid, identity: &TlsIdentity) -> Result<(), CoreError> {
        let key = Self::tls_key(device_id);
        let serialized = serde_json::to_string(identity)?;
        self.save_with_fallback(&key, &serialized, |fb| {
            fb.save_tls_identity(device_id, identity)
        })
    }

    fn load_tls_identity(&self, device_id: Uuid) -> Result<Option<TlsIdentity>, CoreError> {
        let key = Self::tls_key(device_id);
        self.load_with_fallback(
            &key,
            |raw| Ok(serde_json::from_str(raw)?),
            |fb| fb.load_tls_identity(device_id),
        )
    }
}
