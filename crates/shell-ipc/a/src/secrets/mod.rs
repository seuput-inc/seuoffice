//! Electron's `safeStorage` for the shell: the same values under the same
//! key, so nothing stored by the Electron build is re-sealed or lost, and a
//! fall back to the Electron build still opens what the shell sealed.
//!
//! The key is where Chromium keeps it: the keychain item `<name> Safe
//! Storage` on macOS, `os_crypt.encrypted_key` of `<userData>/Local State`
//! under DPAPI on Windows. Elsewhere encryption is not available; the
//! callers then keep values plain, as they did on Linux without a keyring.

mod oscrypt;
mod platform;

use std::path::PathBuf;
use std::sync::OnceLock;

use main_core::packages::ai_provider::settings_secrets::CodecThrow;
use main_core::shell::ai_secrets::SafeStorageLike;

pub use oscrypt::{Key, Opened};
pub use platform::OS_KEY_STORE;

const ENCRYPT_UNAVAILABLE: &str = "Error while encrypting the text provided to safeStorage.encryptString. Encryption is not available.";
const DECRYPT_UNAVAILABLE: &str = "Error while decrypting the ciphertext provided to safeStorage.decryptString. Decryption is not available.";
const DECRYPT_FAILED: &str =
    "Error while decrypting the ciphertext provided to safeStorage.decryptString.";

/// Where the key lives: the app name Electron had when it made it, and the
/// userData folder
#[derive(Clone, Debug)]
pub struct KeyPlace {
    /// `app.getName()` before ready: `seuoffice` for the installed app
    /// (decision 0019)
    pub app_name: String,
    pub user_data: PathBuf,
}

impl KeyPlace {
    pub fn keychain_service(&self) -> String {
        format!("{} Safe Storage", self.app_name)
    }

    pub fn keychain_account(&self) -> String {
        format!("{} Key", self.app_name)
    }

    pub fn local_state(&self) -> PathBuf {
        self.user_data.join("Local State")
    }
}

/// `safeStorage`. The key is read (or made, when there is none yet) the
/// first time a value is sealed or opened, as Chromium does; on macOS that
/// read may show the keychain's prompt once for a new build (decision 0029).
pub struct OsSafeStorage {
    place: KeyPlace,
    key: OnceLock<Option<Key>>,
}

impl OsSafeStorage {
    pub fn new(place: KeyPlace) -> Self {
        OsSafeStorage {
            place,
            key: OnceLock::new(),
        }
    }

    fn key(&self) -> Option<&Key> {
        self.key
            .get_or_init(|| platform::load_or_create_key(&self.place))
            .as_ref()
    }

    pub fn is_encryption_available(&self) -> bool {
        self.key().is_some()
    }

    pub fn encrypt_string(&self, plain: &str) -> Result<Vec<u8>, String> {
        let key = self.key().ok_or(ENCRYPT_UNAVAILABLE)?;
        let mut nonce = [0u8; 12];
        getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
        Ok(key.seal(plain.as_bytes(), nonce))
    }

    pub fn decrypt_string(&self, sealed: &[u8]) -> Result<String, String> {
        let key = self.key().ok_or(DECRYPT_UNAVAILABLE)?;
        let plain = match key.open(sealed) {
            Opened::Plain(plain) => plain,
            Opened::Failed => return Err(DECRYPT_FAILED.into()),
            Opened::Unprefixed => platform::open_unprefixed(sealed).ok_or(DECRYPT_FAILED)?,
        };
        Ok(String::from_utf8_lossy(&plain).into_owned())
    }
}

impl SafeStorageLike for OsSafeStorage {
    fn is_encryption_available(&self) -> bool {
        OsSafeStorage::is_encryption_available(self)
    }

    fn encrypt_string(&self, plain: &str) -> Result<Vec<u8>, CodecThrow> {
        OsSafeStorage::encrypt_string(self, plain).map_err(CodecThrow)
    }

    fn decrypt_string(&self, sealed: &[u8]) -> Result<String, CodecThrow> {
        OsSafeStorage::decrypt_string(self, sealed).map_err(CodecThrow)
    }
}

/// A random keychain password as Chromium makes one: base64 of 16 bytes
#[cfg_attr(
    any(not(target_os = "macos"), test, feature = "probe"),
    allow(dead_code)
)]
fn new_keychain_password() -> Option<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).ok()?;
    Some(jscompat::base64(&bytes))
}

/// `process.platform` of this build
pub const PLATFORM: &str = if cfg!(target_os = "macos") {
    "darwin"
} else if cfg!(windows) {
    "win32"
} else {
    "linux"
};

/// `safeStorageCodec(safeStorage, process.platform, () =>
/// sealingKeyOnDisk(<userData>/Local State))` of the shell entry: the codec
/// the AI settings and the home search's keys are sealed with, owned so the
/// shell can hand it out as a host
pub struct ShellSecretCodec {
    storage: std::sync::Arc<OsSafeStorage>,
    local_state: String,
}

impl ShellSecretCodec {
    pub fn new(storage: std::sync::Arc<OsSafeStorage>) -> Self {
        let local_state = storage.place.local_state().to_string_lossy().into_owned();
        ShellSecretCodec {
            storage,
            local_state,
        }
    }
}

impl main_core::packages::ai_provider::settings_secrets::AiSecretCodec for ShellSecretCodec {
    fn seal(&self, plain: &str) -> Result<Option<String>, CodecThrow> {
        self.codec(|codec| codec.seal(plain))
    }

    fn open(&self, sealed: &str) -> Result<Option<String>, CodecThrow> {
        self.codec(|codec| codec.open(sealed))
    }
}

impl ShellSecretCodec {
    fn codec<R>(
        &self,
        run: impl FnOnce(&dyn main_core::packages::ai_provider::settings_secrets::AiSecretCodec) -> R,
    ) -> R {
        let key_on_disk = || main_core::shell::ai_secrets::sealing_key_on_disk(&self.local_state);
        run(&main_core::shell::ai_secrets::SafeStorageCodec {
            storage: self.storage.as_ref(),
            platform: PLATFORM,
            key_on_disk: &key_on_disk,
        })
    }
}

/// The hosts the shell inserts (`host/secrets.rs`): `safeStorage` itself
/// (the Drive token and the MCP secrets seal with it) and the AI settings'
/// codec over it
pub type SafeStorageHost = std::sync::Arc<OsSafeStorage>;
pub type SecretCodecHost = std::sync::Arc<ShellSecretCodec>;

/// Reversible XOR-0x5a [`SafeStorageLike`] stand-in for unit tests and probe cases.
#[cfg(any(test, feature = "probe"))]
pub struct FakeSafeStorage {
    pub available: bool,
    pub backend: Option<String>,
    pub fail_encrypt: bool,
    pub fail_decrypt: bool,
}

#[cfg(any(test, feature = "probe"))]
impl Default for FakeSafeStorage {
    fn default() -> Self {
        Self {
            available: true,
            backend: Some("gnome_libsecret".into()),
            fail_encrypt: false,
            fail_decrypt: false,
        }
    }
}

#[cfg(any(test, feature = "probe"))]
impl SafeStorageLike for FakeSafeStorage {
    fn is_encryption_available(&self) -> bool {
        self.available
    }

    fn encrypt_string(&self, plain: &str) -> Result<Vec<u8>, CodecThrow> {
        if self.fail_encrypt {
            return Err(CodecThrow("encrypt failed".into()));
        }
        Ok(plain.bytes().map(|b| b ^ 0x5a).collect())
    }

    fn decrypt_string(&self, sealed: &[u8]) -> Result<String, CodecThrow> {
        if self.fail_decrypt {
            return Err(CodecThrow("decrypt failed".into()));
        }
        let plain: Vec<u8> = sealed.iter().map(|b| b ^ 0x5a).collect();
        Ok(String::from_utf8_lossy(&plain).into_owned())
    }

    fn get_selected_storage_backend(&self) -> Option<String> {
        self.backend.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unit test never reads the person's keychain item or DPAPI key: the
    /// storage of a test build has no key, whatever its place names
    // a test build has no OS key store: it does not compile otherwise
    const _: () = assert!(!OS_KEY_STORE);

    #[test]
    fn a_test_build_never_reaches_the_os_key_store() {
        let storage = OsSafeStorage::new(KeyPlace {
            app_name: "seuoffice".into(),
            user_data: std::env::temp_dir().join("shell-a-no-keychain"),
        });
        assert!(!storage.is_encryption_available());
        assert!(storage.encrypt_string("secret").is_err());
    }
}
