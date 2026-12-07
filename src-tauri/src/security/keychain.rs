use keyring::Entry;
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};

const SERVICE: &str = "io.sshuttle.ui";

/// Stable keychain key for a given profile's saved SSH password. Centralizing
/// this prevents drift between the manager that reads it and the commands
/// that write/clear it.
pub fn profile_password_key(profile_id: &str) -> String {
    format!("profile-pwd-{profile_id}")
}

/// Secret storage abstraction backed by the platform's native credential
/// manager (Keychain on macOS, Credential Manager on Windows, Secret Service
/// on Linux). The `keyring` crate handles the platform differences.
#[derive(Clone, Debug)]
pub struct SecretStore;

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct StoredSecret {
    pub key: String,
    pub has_value: bool,
}

impl SecretStore {
    pub fn new() -> Self {
        Self
    }

    pub fn set(&self, key: &str, value: &str) -> AppResult<()> {
        let entry = Entry::new(SERVICE, key)?;
        entry.set_password(value)?;
        Ok(())
    }

    pub fn get(&self, key: &str) -> AppResult<Option<String>> {
        let entry = Entry::new(SERVICE, key)?;
        match entry.get_password() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(AppError::Keyring(e)),
        }
    }

    pub fn delete(&self, key: &str) -> AppResult<()> {
        let entry = Entry::new(SERVICE, key)?;
        match entry.delete_credential() {
            Ok(()) => Ok(()),
            Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(AppError::Keyring(e)),
        }
    }

    #[cfg(target_os = "macos")]
    pub fn contains(&self, key: &str) -> AppResult<bool> {
        use keyring::macos::decode_error;
        use security_framework::item::{ItemClass, ItemSearchOptions};
        use security_framework::os::macos::keychain::{SecKeychain, SecPreferencesDomain};

        let keychain =
            SecKeychain::default_for_domain(SecPreferencesDomain::User).map_err(decode_error)?;
        // Use the same keychain as keyring. An existence query needs no
        // password data and must not ask the user to unlock an item.
        let result = ItemSearchOptions::new()
            .keychains(&[keychain])
            .class(ItemClass::generic_password())
            .service(SERVICE)
            .account(key)
            .skip_authenticated_items(true)
            .search();
        match result.map_err(decode_error) {
            Ok(_) => Ok(true),
            Err(keyring::Error::NoEntry) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    #[cfg(windows)]
    pub fn contains(&self, key: &str) -> AppResult<bool> {
        match Entry::new(SERVICE, key)?.get_attributes() {
            Ok(_) => Ok(true),
            Err(keyring::Error::NoEntry) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    pub fn contains(&self, key: &str) -> AppResult<bool> {
        Ok(self.get(key)?.is_some())
    }

    pub fn presence(&self, key: &str) -> StoredSecret {
        StoredSecret {
            key: key.to_string(),
            has_value: self.contains(key).unwrap_or(false),
        }
    }
}

impl Default for SecretStore {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn windows_saved_status_uses_credential_attributes() {
        let store = SecretStore::new();
        let key = format!("status-test-{}", uuid::Uuid::new_v4());
        assert!(!store.contains(&key).unwrap());
        // A binary credential exists even when its blob is not a UTF-16 password.
        let entry = Entry::new(SERVICE, &key).unwrap();
        entry.set_secret(&[0xff]).unwrap();
        let present = store.contains(&key);
        entry.delete_credential().unwrap();
        assert!(present.unwrap());
        assert!(!store.contains(&key).unwrap());
    }
}
