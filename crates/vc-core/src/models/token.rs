//! The optional Hugging Face token: kept only in Windows Credential Manager (or memory, for tests), never in settings,
//! logs, the DB or an error message.

use std::fmt;
use std::sync::Mutex;

use super::error::ModelsError;

const MAX_TOKEN_LEN: usize = 512;

/// A secret string whose `Debug` output is redacted.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    /// Wraps a token after checking it looks like one: printable ASCII without spaces, 1..=512 chars
    /// (surrounding whitespace is trimmed first).
    pub fn new(raw: &str) -> Result<Self, ModelsError> {
        let t = raw.trim();
        if t.is_empty() || t.len() > MAX_TOKEN_LEN || !t.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(ModelsError::Token(
                "a Hugging Face token is 1-512 printable characters without spaces".into(),
            ));
        }
        Ok(Self(t.to_owned()))
    }

    /// The secret itself; only for the `Authorization` header.
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

/// Where the token lives.
pub trait TokenStore: Send + Sync {
    /// The stored token, if any.
    fn get(&self) -> Result<Option<Secret>, ModelsError>;
    /// Stores (replaces) the token.
    fn set(&self, token: &Secret) -> Result<(), ModelsError>;
    /// Removes the token; removing a missing one is fine.
    fn clear(&self) -> Result<(), ModelsError>;
}

/// Windows Credential Manager entry `VibeCheck` / `huggingface-token` (generic credential, no global keyring state).
pub struct CredentialManagerStore {
    entry: keyring_core::Entry,
}

impl CredentialManagerStore {
    /// Service name of the credential.
    pub const SERVICE: &'static str = "VibeCheck";
    /// User name of the credential.
    pub const USER: &'static str = "huggingface-token";

    /// The app's credential.
    pub fn new() -> Result<Self, ModelsError> {
        Self::with_names(Self::SERVICE, Self::USER)
    }

    /// A credential with other names (tests use their own so they never touch the user's token).
    #[cfg(windows)]
    pub fn with_names(service: &str, user: &str) -> Result<Self, ModelsError> {
        let store: std::sync::Arc<keyring_core::CredentialStore> =
            windows_native_keyring_store::Store::new().map_err(token_err)?;
        // `Local` keeps the token on this machine; the store's default (`Enterprise`) can roam with a domain profile.
        let entry = keyring_core::Entry::new_in_store_with_modifiers(
            &store,
            service,
            user,
            &std::collections::HashMap::from([("persistence", "Local")]),
        )
        .map_err(token_err)?;
        Ok(Self { entry })
    }

    /// Credential Manager only exists on Windows.
    #[cfg(not(windows))]
    pub fn with_names(_service: &str, _user: &str) -> Result<Self, ModelsError> {
        Err(ModelsError::Token(
            "no credential store on this platform".into(),
        ))
    }
}

#[cfg(all(test, windows))]
impl CredentialManagerStore {
    /// The `persistence` attribute of the stored credential (`Local`, `Enterprise` or `Session`).
    pub(crate) fn persistence(&self) -> Option<String> {
        self.entry.get_attributes().ok()?.remove("persistence")
    }
}

fn token_err(e: keyring_core::Error) -> ModelsError {
    // keyring errors never contain the secret; the message is safe to surface.
    ModelsError::Token(e.to_string())
}

impl TokenStore for CredentialManagerStore {
    fn get(&self) -> Result<Option<Secret>, ModelsError> {
        match self.entry.get_password() {
            Ok(p) => Ok(Secret::new(&p).ok()),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(e) => Err(token_err(e)),
        }
    }

    fn set(&self, token: &Secret) -> Result<(), ModelsError> {
        self.entry.set_password(token.expose()).map_err(token_err)
    }

    fn clear(&self) -> Result<(), ModelsError> {
        match self.entry.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(e) => Err(token_err(e)),
        }
    }
}

/// In-memory store for tests and for callers without a credential store.
#[derive(Default)]
pub struct MemoryTokenStore(Mutex<Option<Secret>>);

impl TokenStore for MemoryTokenStore {
    fn get(&self) -> Result<Option<Secret>, ModelsError> {
        Ok(self.0.lock().map(|g| g.clone()).unwrap_or(None))
    }

    fn set(&self, token: &Secret) -> Result<(), ModelsError> {
        if let Ok(mut g) = self.0.lock() {
            *g = Some(token.clone());
        }
        Ok(())
    }

    fn clear(&self) -> Result<(), ModelsError> {
        if let Ok(mut g) = self.0.lock() {
            *g = None;
        }
        Ok(())
    }
}
