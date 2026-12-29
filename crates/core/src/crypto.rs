//! Reads values encrypted by XPipe v24 and later.

use std::path::Path;

use aes_gcm::{Aes256Gcm, KeyInit, Nonce, aead::Aead};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{
    Engine,
    alphabet::URL_SAFE,
    engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig, general_purpose::STANDARD},
};
use serde::Deserialize;
use serde_json::Value;

const BASE64: GeneralPurpose = GeneralPurpose::new(
    &URL_SAFE,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);
pub const IV_LEN: usize = 12;

#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("cannot read the vault key: {0}")]
    Io(#[from] std::io::Error),
    #[error("the vault key file is malformed")]
    Malformed,
}

/// `None` opens only what is not encrypted.
pub struct VaultKey(Option<Aes256Gcm>);

#[derive(Deserialize)]
struct Encrypted {
    secrets: Vec<Secret>,
}

#[derive(Deserialize)]
struct Secret {
    principal: String,
    secret: String,
    token: String,
}

impl VaultKey {
    pub const NONE: Self = Self(None);

    pub fn load(file: &Path) -> Result<Self, KeyError> {
        let text = std::fs::read_to_string(file)?;
        let mut lines = text.lines();
        let (Some(id), Some(salt)) = (lines.next(), lines.next()) else { return Err(KeyError::Malformed) };
        let salt = STANDARD.decode(salt).map_err(|_| KeyError::Malformed)?;
        let params = Params::new(12288, 3, 1, Some(32)).expect("constant parameters are valid");
        let mut key = [0u8; 32];
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(id.as_bytes(), &salt, &mut key)
            .map_err(|_| KeyError::Malformed)?;
        Ok(Self(Some(Aes256Gcm::new_from_slice(&key).expect("the key is 32 bytes"))))
    }

    fn decrypt(&self, value: &str) -> Option<Vec<u8>> {
        let bytes = decode(value)?;
        let (iv, data) = bytes.split_at_checked(IV_LEN)?;
        self.0.as_ref()?.decrypt(&Nonce::try_from(iv).ok()?, data).ok()
    }

    /// Returns plain values as they are and decrypts encrypted ones. `None`
    /// means that the value belongs to a user or role this key does not cover.
    pub fn open(&self, value: Value) -> Option<Value> {
        if !is_encrypted(&value) {
            return Some(value);
        }
        let encrypted: Encrypted = serde_json::from_value(value).ok()?;
        encrypted
            .secrets
            .iter()
            .filter(|s| self.decrypt(&s.token).is_some_and(|t| t == s.principal.as_bytes()))
            .find_map(|s| serde_json::from_slice(&self.decrypt(&s.secret)?).ok())
    }
}

pub fn decode(text: &str) -> Option<Vec<u8>> {
    BASE64.decode(text).ok()
}

pub fn is_encrypted(value: &Value) -> bool {
    value.as_object().is_some_and(|o| o.len() == 1 && o.contains_key("secrets"))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::json;

    pub const KEY_FILE: &str = "0b9ce9c5-6fd1-4c4b-9e1c-0d6a4e3f1a11\nAAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";

    impl VaultKey {
        pub fn seal(&self, value: &Value) -> Value {
            let encrypt = |data: &[u8]| {
                let iv = [7u8; IV_LEN];
                let mut out = iv.to_vec();
                out.extend(self.0.as_ref().unwrap().encrypt(&Nonce::from(iv), data).unwrap());
                BASE64.encode(out)
            };
            let principal = "be815152-05d2-4094-84d3-f0eea9200d5f";
            json!({"secrets": [{"name": "vault", "principal": principal, "iteration": 1,
                "secret": encrypt(value.to_string().as_bytes()), "token": encrypt(principal.as_bytes())}]})
        }
    }

    #[test]
    fn opens_its_own_values_only() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("vaultkey");
        std::fs::write(&file, KEY_FILE).unwrap();
        let key = VaultKey::load(&file).unwrap();
        std::fs::write(&file, KEY_FILE.replace("0b9c", "ffff")).unwrap();
        let other = VaultKey::load(&file).unwrap();
        let value = json!({"type": "none"});
        assert_eq!(key.open(key.seal(&value)), Some(value.clone()));
        assert_eq!(key.open(other.seal(&value)), None);
        assert_eq!(key.open(value.clone()), Some(value));
    }
}
