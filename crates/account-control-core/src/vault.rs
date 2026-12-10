use aes_gcm::aead::{Aead, KeyInit, OsRng};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use base64::engine::general_purpose::{STANDARD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use rand::RngCore;
use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::error::CoreError;

pub const MASTER_KEY_ENV: &str = "ACCOUNT_CONTROL_MASTER_KEY";
const VAULT_VERSION_V1: u8 = 0x01;
const NONCE_LEN: usize = 12;
const VAULT_SENTINEL_PLAINTEXT: &[u8] = b"account-control-vault-sentinel-v1";

#[derive(Clone)]
pub struct SecretVault {
    key_bytes: [u8; 32],
}

impl std::fmt::Debug for SecretVault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecretVault")
            .field("key_bytes", &"[REDACTED]")
            .finish()
    }
}

impl SecretVault {
    pub fn from_env() -> Result<Self, CoreError> {
        let raw = std::env::var(MASTER_KEY_ENV).map_err(|_| {
            CoreError::Config(format!(
                "missing required environment variable {MASTER_KEY_ENV} (refusing plaintext fallback per ADR-0005)"
            ))
        })?;
        Self::from_key_str(&raw)
    }

    pub fn from_key_str(raw: &str) -> Result<Self, CoreError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(CoreError::Config(format!(
                "{MASTER_KEY_ENV} is empty (32-byte base64 or 64-char hex required)"
            )));
        }

        let decoded = if trimmed.len() == 64 && trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
            hex::decode(trimmed).map_err(|e| {
                CoreError::Config(format!("invalid hex in {MASTER_KEY_ENV}: {e}"))
            })?
        } else {
            STANDARD
                .decode(trimmed)
                .or_else(|_| URL_SAFE.decode(trimmed))
                .or_else(|_| URL_SAFE_NO_PAD.decode(trimmed))
                .map_err(|e| {
                    CoreError::Config(format!(
                        "invalid base64/hex in {MASTER_KEY_ENV}: {e}"
                    ))
                })?
        };

        if decoded.len() != 32 {
            return Err(CoreError::Config(format!(
                "{MASTER_KEY_ENV} must decode to exactly 32 bytes for AES-256-GCM, got {} bytes",
                decoded.len()
            )));
        }

        let mut key_bytes = [0u8; 32];
        key_bytes.copy_from_slice(&decoded);
        Ok(Self { key_bytes })
    }

    pub fn from_raw_bytes(key_bytes: [u8; 32]) -> Self {
        Self { key_bytes }
    }

    pub fn generate_random() -> Self {
        let mut key_bytes = [0u8; 32];
        OsRng.fill_bytes(&mut key_bytes);
        Self { key_bytes }
    }

    pub fn to_base64(&self) -> String {
        STANDARD.encode(self.key_bytes)
    }

    pub fn encrypt_sentinel(&self) -> Result<Vec<u8>, CoreError> {
        self.encrypt(VAULT_SENTINEL_PLAINTEXT)
    }

    pub fn verify_sentinel(&self, blob: &[u8]) -> Result<(), CoreError> {
        let plaintext = self.decrypt(blob)?;
        if plaintext.as_slice() != VAULT_SENTINEL_PLAINTEXT {
            return Err(CoreError::Vault(
                "vault sentinel payload mismatch".to_string(),
            ));
        }
        Ok(())
    }

    pub fn encrypt(&self, plaintext: &[u8]) -> Result<Vec<u8>, CoreError> {
        let key = Key::<Aes256Gcm>::from_slice(&self.key_bytes);
        let cipher = Aes256Gcm::new(key);

        let mut nonce_bytes = [0u8; NONCE_LEN];
        OsRng.fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);

        let ciphertext = cipher
            .encrypt(nonce, plaintext)
            .map_err(|e| CoreError::Vault(format!("encryption failed: {e}")))?;

        let mut output = Vec::with_capacity(1 + NONCE_LEN + ciphertext.len());
        output.push(VAULT_VERSION_V1);
        output.extend_from_slice(&nonce_bytes);
        output.extend_from_slice(&ciphertext);
        Ok(output)
    }

    pub fn decrypt(&self, blob: &[u8]) -> Result<Vec<u8>, CoreError> {
        if blob.len() < 1 + NONCE_LEN + 16 {
            return Err(CoreError::Vault(
                "ciphertext blob truncated or malformed".to_string(),
            ));
        }
        if blob[0] != VAULT_VERSION_V1 {
            return Err(CoreError::Vault(format!(
                "unsupported vault envelope version: {}",
                blob[0]
            )));
        }

        let nonce = Nonce::from_slice(&blob[1..1 + NONCE_LEN]);
        let ciphertext = &blob[1 + NONCE_LEN..];

        let key = Key::<Aes256Gcm>::from_slice(&self.key_bytes);
        let cipher = Aes256Gcm::new(key);
        cipher
            .decrypt(nonce, ciphertext)
            .map_err(|_| CoreError::Vault("decryption or authentication tag check failed".to_string()))
    }

    pub fn encrypt_json<T: Serialize>(&self, value: &T) -> Result<Vec<u8>, CoreError> {
        let bytes = serde_json::to_vec(value)?;
        self.encrypt(&bytes)
    }

    pub fn decrypt_json<T: DeserializeOwned>(&self, blob: &[u8]) -> Result<T, CoreError> {
        let bytes = self.decrypt(blob)?;
        serde_json::from_slice(&bytes)
            .map_err(|e| CoreError::Vault(format!("decrypted json parse failed: {e}")))
    }
}
