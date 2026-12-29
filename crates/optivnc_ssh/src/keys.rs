//! Private keys for logging in: reading, creating and describing them.

use russh::keys::ssh_key::LineEnding;
use russh::keys::{Algorithm, HashAlg, PrivateKey, decode_secret_key};

/// Why a private key could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyError {
    /// The key has a passphrase and none was given.
    PassphraseNeeded,
    /// The passphrase is wrong, or the key is damaged.
    WrongPassphrase,
    Unusable(String),
}

/// A private key that can be used without a passphrase.
#[derive(Clone)]
pub struct SshKey(PrivateKey);

impl SshKey {
    /// Read a private key file (OpenSSH or PEM). A passphrase given for a key
    /// that has none is ignored.
    pub fn read(text: &str, passphrase: Option<&str>) -> Result<Self, KeyError> {
        let text = text.trim();
        if text.starts_with("ssh-") || text.starts_with("ecdsa-") {
            return Err(KeyError::Unusable(
                "This is a public key. Choose the private one, usually the file without .pub"
                    .into(),
            ));
        }
        let passphrase = passphrase.filter(|p| !p.is_empty());
        // Some readers need the line break after the last line.
        match decode_secret_key(&format!("{text}\n"), passphrase) {
            Ok(key) if key.is_encrypted() => Err(KeyError::PassphraseNeeded),
            Ok(key) => Ok(Self(key)),
            Err(russh::keys::Error::KeyIsEncrypted) => Err(KeyError::PassphraseNeeded),
            Err(_) if passphrase.is_some() => Err(KeyError::WrongPassphrase),
            Err(e) => Err(KeyError::Unusable(format!("Not a usable private key: {e}"))),
        }
    }

    /// Create an Ed25519 key.
    pub fn generate(comment: &str) -> Result<Self, String> {
        let mut key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)
            .map_err(|e| format!("Could not create a key: {e}"))?;
        key.set_comment(comment);
        Ok(Self(key))
    }

    /// The private key in OpenSSH form, without a passphrase.
    pub fn private_text(&self) -> Result<String, String> {
        self.0
            .to_openssh(LineEnding::LF)
            .map(|text| text.to_string())
            .map_err(|e| format!("Could not write the key: {e}"))
    }

    /// The line for the server's `authorized_keys`.
    pub fn public_line(&self) -> Result<String, String> {
        self.0
            .public_key()
            .to_openssh()
            .map_err(|e| format!("Could not write the public key: {e}"))
    }

    pub fn fingerprint(&self) -> String {
        self.0.public_key().fingerprint(HashAlg::Sha256).to_string()
    }

    pub(crate) fn private(&self) -> PrivateKey {
        self.0.clone()
    }
}
