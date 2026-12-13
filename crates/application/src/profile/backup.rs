//! Encrypted profile backup, authenticated preview, and staged restore.

use crate::session::{QueueUnavailable, SessionId};
use std::{fmt, sync::Arc};
use zeroize::Zeroizing;

/// A masked input value shared by UI messages and cleared when the last owner drops it.
#[derive(Clone, Default)]
pub struct Passphrase(Option<Arc<Zeroizing<String>>>);

impl Passphrase {
    pub const MAX_CHARACTERS: usize = 128;

    pub fn from_input(value: String) -> Self {
        if value.is_empty() {
            Self::default()
        } else {
            Self(Some(Arc::new(Zeroizing::new(value))))
        }
    }

    /// Used by the masked text input and the cryptography adapter.
    pub fn as_str(&self) -> &str {
        self.0.as_deref().map_or("", |value| value.as_str())
    }

    pub fn supports_export(&self) -> bool {
        let value = self.as_str();
        value.trim().chars().take(12).count() == 12 && self.supports_inspection()
    }

    pub fn supports_inspection(&self) -> bool {
        let value = self.as_str();
        !value.is_empty()
            && value.chars().take(Self::MAX_CHARACTERS + 1).count() <= Self::MAX_CHARACTERS
    }

    /// Move the input into an adapter that takes ownership of secret storage.
    pub fn into_secret(self) -> Zeroizing<String> {
        self.0.map(Arc::unwrap_or_clone).unwrap_or_default()
    }
}

impl fmt::Debug for Passphrase {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Passphrase([redacted])")
    }
}

pub enum Request {
    #[cfg(windows)]
    KeyProtection(Option<bool>),
    Export(Passphrase),
    RevealExport,
    Pick,
    Inspect(Passphrase),
    /// Confirm the exact preview the user saw.
    Restore(SessionId),
}

pub struct Preview {
    pub ticket: SessionId,
    pub name: String,
    pub room_identity: String,
    pub contact_identity: String,
}

pub enum Event {
    #[cfg(windows)]
    KeyProtection(bool),
    Exported,
    Revealed,
    Picked(Option<String>),
    Inspected(Preview),
    RestoreScheduled,
    PreviewCleared,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    #[cfg(windows)]
    KeyProtection,
    Export,
    Inspect,
    Restore,
    FileAction,
}

/// Runs expensive work away from the UI and retains the authenticated payload in the adapter.
pub trait Workspace {
    fn request_handoff(
        &mut self,
        _request: super::handoff::Request,
    ) -> Result<(), QueueUnavailable> {
        Err(QueueUnavailable::Closed)
    }
    fn poll_handoff(&mut self) -> Option<super::handoff::Event> {
        None
    }
    fn session_away(&self) -> bool {
        false
    }
    fn request_backup(&mut self, request: Request) -> Result<(), QueueUnavailable>;
    fn poll_backup(&mut self) -> Option<Result<Event, Error>>;
    fn clear_backup_preview(&mut self);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passphrases_are_redacted_and_preserve_spaces_for_encryption() {
        let passphrase = Passphrase::from_input("  synthetic-fixture-secret  ".into());
        assert!(passphrase.supports_export());
        assert_eq!(format!("{passphrase:?}"), "Passphrase([redacted])");
        assert_eq!(
            passphrase.into_secret().as_str(),
            "  synthetic-fixture-secret  "
        );
        assert!(!Passphrase::from_input(" short ".into()).supports_export());
        assert!(!Passphrase::from_input("x".repeat(129)).supports_inspection());
    }
}
