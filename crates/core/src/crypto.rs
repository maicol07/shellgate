//! Reads and writes values encrypted by XPipe v24 and later.

use std::path::Path;

use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, Generate, Key, array::typenum::U12},
};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{
    Engine,
    alphabet::URL_SAFE,
    engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig, general_purpose::STANDARD},
};
use serde::Deserialize;
use serde_json::{Value, json};

const BASE64: GeneralPurpose = GeneralPurpose::new(
    &URL_SAFE,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);
pub const IV_LEN: usize = 12;
/// What XPipe calls the key in the vault, which everyone who reads the vault has.
pub const VAULT_PRINCIPAL: &str = "be815152-05d2-4094-84d3-f0eea9200d5f";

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

    /// The text of a new key file, with a random id and salt.
    pub fn new_file() -> String {
        format!("{}\n{}", uuid::Uuid::new_v4(), STANDARD.encode(Key::<Aes256Gcm>::generate()))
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

    /// Encrypts `value` in place of `old`. XPipe takes the value with the highest iteration.
    /// `None` without a key.
    pub fn seal(&self, value: &Value, old: &Value) -> Option<Value> {
        let cipher = self.0.as_ref()?;
        let encrypt = |data: &[u8]| Some(encode(&with_nonce(cipher, data)?));
        let iterations = old["secrets"].as_array().into_iter().flatten().filter_map(|s| s["iteration"].as_u64());
        let iteration = iterations.max().unwrap_or(0) + 1;
        Some(json!({"secrets": [{
            "name": "vault", "principal": VAULT_PRINCIPAL, "iteration": iteration,
            "secret": encrypt(value.to_string().as_bytes())?, "token": encrypt(VAULT_PRINCIPAL.as_bytes())?,
        }]}))
    }
}

/// Encrypts with a new random nonce, which goes before the data.
pub fn with_nonce(cipher: &impl Aead<NonceSize = U12>, data: &[u8]) -> Option<Vec<u8>> {
    let nonce = Nonce::generate();
    Some([nonce.to_vec(), cipher.encrypt(&nonce, data).ok()?].concat())
}

pub fn encode(bytes: &[u8]) -> String {
    BASE64.encode(bytes)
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

    pub const KEY_FILE: &str = "0b9ce9c5-6fd1-4c4b-9e1c-0d6a4e3f1a11\nAAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";

    #[test]
    fn opens_its_own_values_only() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("vaultkey");
        std::fs::write(&file, KEY_FILE).unwrap();
        let key = VaultKey::load(&file).unwrap();
        std::fs::write(&file, KEY_FILE.replace("0b9c", "ffff")).unwrap();
        let other = VaultKey::load(&file).unwrap();
        let value = json!({"type": "none"});
        let sealed = key.seal(&value, &Value::Null).unwrap();
        let again = key.seal(&value, &sealed).unwrap();
        assert_eq!((&sealed["secrets"][0]["iteration"], &again["secrets"][0]["iteration"]), (&json!(1), &json!(2)));
        assert_ne!(sealed["secrets"][0]["token"], again["secrets"][0]["token"], "the nonce changes");
        assert_eq!(key.open(sealed), Some(value.clone()));
        assert_eq!(key.open(other.seal(&value, &Value::Null).unwrap()), None);
        assert!(VaultKey::NONE.seal(&value, &Value::Null).is_none());
        assert_eq!(key.open(value.clone()), Some(value));
    }
}
