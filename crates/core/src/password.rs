//! Passwords for `ssh`, handed over only when it asks for them.

use std::{process::Command, time::Duration};

use aes_gcm::{Aes128Gcm, KeyInit, Nonce, aead::Aead};
use serde_json::{Value, json};

use crate::{crypto, process};

/// XPipe hides passwords with this fixed key, inside the real encryption of the
/// vault. It is the same in every installation and protects nothing.
const XPIPE_KEY: [u8; 16] = 0xac89_0c8e_aa4b_7963_19e6_65de_883b_4ba7_u128.to_be_bytes();
const KEYRING_SERVICE: &str = "shellgate";
/// Setting that points to the keyring of this PC instead of 1Password.
pub const KEYRING: &str = "keyring";
const OP_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, thiserror::Error)]
pub enum PasswordError {
    #[error("the password saved in the vault is not readable")]
    Unreadable,
    #[error("1Password: {0}")]
    OnePassword(String),
    #[error("system keyring: {0}")]
    Keyring(#[from] keyring::Error),
}

/// Where a password is, without its value.
#[derive(Clone, PartialEq, Eq)]
pub enum Password {
    Vault(String),
    /// An `op://` reference.
    Reference(String),
    Keyring(String),
}

impl Password {
    /// Reads a setting of this PC: `keyring` or an `op://` reference.
    pub fn from_setting(setting: &str, identity: &str) -> Option<Self> {
        if setting == KEYRING {
            return Some(Self::Keyring(identity.into()));
        }
        setting.starts_with("op://").then(|| Self::Reference(setting.into()))
    }

    /// Reads a decrypted XPipe strategy. The others are asked in the terminal.
    ///
    /// References to a password manager are among them: whoever can write to the
    /// vault could send any 1Password item of the user to a server of their own.
    pub fn from_strategy(strategy: &Value) -> Option<Self> {
        match strategy.get("type")?.as_str()? {
            "inPlace" => Some(Self::Vault(strategy.pointer("/value/encryptedValue")?.as_str()?.into())),
            _ => None,
        }
    }

    pub fn read(&self) -> Result<String, PasswordError> {
        match self {
            Self::Vault(hidden) => reveal(hidden).ok_or(PasswordError::Unreadable),
            Self::Keyring(identity) => Ok(keyring::Entry::new(KEYRING_SERVICE, identity)?.get_password()?),
            Self::Reference(reference) => {
                let mut command = Command::new("op");
                command.args(["read", "--no-newline", reference]);
                let output =
                    process::run(&mut command, OP_TIMEOUT).map_err(|e| PasswordError::OnePassword(e.to_string()))?;
                if !output.success() {
                    let reason = if output.status.is_none() { "no answer".into() } else { output.stderr };
                    return Err(PasswordError::OnePassword(reason.trim().into()));
                }
                String::from_utf8(output.stdout).map_err(|_| PasswordError::Unreadable)
            }
        }
    }
}

pub fn store(identity: &str, password: &str) -> Result<(), PasswordError> {
    Ok(keyring::Entry::new(KEYRING_SERVICE, identity)?.set_password(password)?)
}

pub fn forget(identity: &str) -> Result<(), PasswordError> {
    match keyring::Entry::new(KEYRING_SERVICE, identity)?.delete_credential() {
        Err(keyring::Error::NoEntry) => Ok(()),
        other => Ok(other?),
    }
}

/// Whether a reference to 1Password can be shared: `op://vault/item/[section/]field`, with only
/// the characters that 1Password allows. A variable would not be what the user reads.
pub fn is_reference(text: &str) -> bool {
    let parts: Vec<&str> = text.strip_prefix("op://").unwrap_or_default().split('/').collect();
    (3..=4).contains(&parts.len())
        && parts.iter().all(|p| !p.trim().is_empty())
        && text.len() <= 512
        && text.chars().all(|c| c.is_ascii_alphanumeric() || ":/-_. ?=".contains(c))
}

/// The strategy of XPipe for a password in the vault. It still has to be encrypted.
pub fn in_vault(password: &str) -> Option<Value> {
    let cipher = Aes128Gcm::new_from_slice(&XPIPE_KEY).expect("the key is 16 bytes");
    let hidden = crypto::encode(&crypto::with_nonce(&cipher, password.as_bytes())?);
    Some(json!({"type": "inPlace", "value": {"type": "internal", "encryptedValue": hidden}}))
}

fn reveal(hidden: &str) -> Option<String> {
    let bytes = crypto::decode(hidden)?;
    let (iv, data) = bytes.split_at_checked(crypto::IV_LEN)?;
    let cipher = Aes128Gcm::new_from_slice(&XPIPE_KEY).expect("the key is 16 bytes");
    String::from_utf8(cipher.decrypt(&Nonce::try_from(iv).ok()?, data).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "writes to the keyring of this PC, then cleans up"]
    fn keeps_a_password_in_the_keyring() {
        let password = Password::from_setting(KEYRING, "shellgate-test").unwrap();
        store("shellgate-test", "segreta è\"1").unwrap();
        assert_eq!(password.read().unwrap(), "segreta è\"1");
        forget("shellgate-test").unwrap();
        assert!(password.read().is_err() && forget("shellgate-test").is_ok());
    }

    #[test]
    fn knows_what_can_be_shared() {
        for good in ["op://Team/Web server/password", "op://a/b/admin/one-time?attribute=otp"] {
            assert!(is_reference(good), "{good}");
        }
        let bad = [
            "hunter2",
            "op://a/b",
            "op://a//c",
            "op://$HOME/b/c",
            "op://a/b/c\n",
            "op://a/b/\u{202e}c",
            "op://a/b/c/d/e",
        ];
        for bad in bad {
            assert!(!is_reference(bad), "{bad:?}");
        }
    }

    #[test]
    fn reads_xpipe_strategies() {
        let hidden = "H6ev4ZzuTwMzJdIUKWsmUC6adA_15WweVDCSq0aliaS-";
        let in_place = json!({"type": "inPlace", "value": {"type": "internal", "encryptedValue": hidden}});
        assert_eq!(Password::from_strategy(&in_place).unwrap().read().unwrap(), "prova");
        let written = in_vault("è\"1").unwrap();
        assert_eq!(Password::from_strategy(&written).unwrap().read().unwrap(), "è\"1");
        let reference = json!({"type": "passwordManager", "key": "op://a/b/c"});
        assert!(Password::from_strategy(&reference).is_none(), "the vault must not choose 1Password items");
        assert!(Password::from_setting("op://a/b/c", "").is_some() && Password::from_setting("--help", "").is_none());
    }
}
