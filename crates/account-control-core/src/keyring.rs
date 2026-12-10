use std::path::Path;
use std::sync::{Arc, Mutex};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use chrono::{DateTime, Utc};

use crate::domain::PreservedBusinessCounts;
use crate::error::CoreError;
use crate::store::Store;
use crate::vault::{SecretVault, MASTER_KEY_ENV};

pub const WINDOWS_CREDENTIAL_TARGET: &str = "AccountControl/MasterKey";
pub const VAULT_SENTINEL_METADATA_KEY: &str = "vault_sentinel_b64";

pub trait KeyringStore: Send + Sync {
    fn get_master_key(&self) -> Result<Option<String>, CoreError>;
    fn set_master_key(&self, key: &str) -> Result<(), CoreError>;
    fn delete_master_key(&self) -> Result<(), CoreError>;
}

#[derive(Debug, Clone)]
pub struct WindowsCredentialKeyring {
    target_name: String,
}

impl Default for WindowsCredentialKeyring {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsCredentialKeyring {
    pub fn new() -> Self {
        Self {
            target_name: WINDOWS_CREDENTIAL_TARGET.to_string(),
        }
    }

    pub fn with_target(target_name: impl Into<String>) -> Self {
        Self {
            target_name: target_name.into(),
        }
    }

    pub fn target_name(&self) -> &str {
        &self.target_name
    }
}

#[cfg(windows)]
mod win_impl {
    use std::ffi::c_void;
    use std::ptr;

    use windows_sys::Win32::Foundation::{GetLastError, ERROR_NOT_FOUND};
    use windows_sys::Win32::Security::Credentials::{
        CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
        CRED_TYPE_GENERIC,
    };

    use super::{KeyringStore, WindowsCredentialKeyring};
    use crate::error::CoreError;

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    impl KeyringStore for WindowsCredentialKeyring {
        fn get_master_key(&self) -> Result<Option<String>, CoreError> {
            let target = to_wide_null(&self.target_name);
            let mut cred_ptr: *mut CREDENTIALW = ptr::null_mut();

            // SAFETY: `target` is null-terminated UTF-16 and `cred_ptr` receives a Windows-allocated
            // CREDENTIALW pointer that is freed with `CredFree` before returning.
            let ok = unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred_ptr) };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                if err == ERROR_NOT_FOUND {
                    return Ok(None);
                }
                return Err(CoreError::Vault(format!(
                    "Windows Credential Manager CredReadW failed with error code {err}"
                )));
            }

            if cred_ptr.is_null() {
                return Ok(None);
            }

            // SAFETY: `cred_ptr` is non-null and valid until `CredFree`.
            let result = unsafe {
                let cred = &*cred_ptr;
                let blob_slice = if cred.CredentialBlob.is_null() || cred.CredentialBlobSize == 0 {
                    &[]
                } else {
                    std::slice::from_raw_parts(cred.CredentialBlob, cred.CredentialBlobSize as usize)
                };
                let parsed = String::from_utf8(blob_slice.to_vec()).map_err(|e| {
                    CoreError::Vault(format!("credential blob is not valid UTF-8: {e}"))
                });
                CredFree(cred_ptr as *const c_void);
                parsed
            }?;

            Ok(Some(result))
        }

        fn set_master_key(&self, key: &str) -> Result<(), CoreError> {
            let mut target = to_wide_null(&self.target_name);
            let mut user = to_wide_null("AccountControl");
            let mut blob = key.as_bytes().to_vec();

            let cred = CREDENTIALW {
                Flags: 0,
                Type: CRED_TYPE_GENERIC,
                TargetName: target.as_mut_ptr(),
                Comment: ptr::null_mut(),
                LastWritten: windows_sys::Win32::Foundation::FILETIME {
                    dwLowDateTime: 0,
                    dwHighDateTime: 0,
                },
                CredentialBlobSize: blob.len() as u32,
                CredentialBlob: blob.as_mut_ptr(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                AttributeCount: 0,
                Attributes: ptr::null_mut(),
                TargetAlias: ptr::null_mut(),
                UserName: user.as_mut_ptr(),
            };

            // SAFETY: All pointers in `cred` reference live buffers for the duration of `CredWriteW`.
            let ok = unsafe { CredWriteW(&cred, 0) };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                return Err(CoreError::Vault(format!(
                    "Windows Credential Manager CredWriteW failed with error code {err}"
                )));
            }
            Ok(())
        }

        fn delete_master_key(&self) -> Result<(), CoreError> {
            let target = to_wide_null(&self.target_name);
            // SAFETY: `target` is null-terminated UTF-16.
            let ok = unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                if err == ERROR_NOT_FOUND {
                    return Ok(());
                }
                return Err(CoreError::Vault(format!(
                    "Windows Credential Manager CredDeleteW failed with error code {err}"
                )));
            }
            Ok(())
        }
    }
}

#[cfg(not(windows))]
impl KeyringStore for WindowsCredentialKeyring {
    fn get_master_key(&self) -> Result<Option<String>, CoreError> {
        Err(CoreError::Config(
            "Windows Credential Manager is only available on Windows".to_string(),
        ))
    }

    fn set_master_key(&self, _key: &str) -> Result<(), CoreError> {
        Err(CoreError::Config(
            "Windows Credential Manager is only available on Windows".to_string(),
        ))
    }

    fn delete_master_key(&self) -> Result<(), CoreError> {
        Err(CoreError::Config(
            "Windows Credential Manager is only available on Windows".to_string(),
        ))
    }
}

#[derive(Debug, Clone, Default)]
pub struct InMemoryKeyringStore {
    inner: Arc<Mutex<Option<String>>>,
}

impl InMemoryKeyringStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_key(key: impl Into<String>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Some(key.into()))),
        }
    }
}

impl KeyringStore for InMemoryKeyringStore {
    fn get_master_key(&self) -> Result<Option<String>, CoreError> {
        Ok(self.inner.lock().expect("keyring mutex poisoned").clone())
    }

    fn set_master_key(&self, key: &str) -> Result<(), CoreError> {
        *self.inner.lock().expect("keyring mutex poisoned") = Some(key.to_string());
        Ok(())
    }

    fn delete_master_key(&self) -> Result<(), CoreError> {
        *self.inner.lock().expect("keyring mutex poisoned") = None;
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct EnvKeyringStore;

impl EnvKeyringStore {
    pub fn new() -> Self {
        Self
    }
}

impl KeyringStore for EnvKeyringStore {
    fn get_master_key(&self) -> Result<Option<String>, CoreError> {
        match std::env::var(MASTER_KEY_ENV) {
            Ok(v) if !v.trim().is_empty() => Ok(Some(v)),
            _ => Ok(None),
        }
    }

    fn set_master_key(&self, _key: &str) -> Result<(), CoreError> {
        Err(CoreError::Config(format!(
            "{MASTER_KEY_ENV} is externally managed and cannot be modified by EnvKeyringStore"
        )))
    }

    fn delete_master_key(&self) -> Result<(), CoreError> {
        Err(CoreError::Config(format!(
            "{MASTER_KEY_ENV} is externally managed and cannot be deleted by EnvKeyringStore"
        )))
    }
}

#[derive(Debug, Clone)]
pub enum BootstrapVaultResult {
    Ready(SecretVault),
    RecoveryRequired { reason: String },
}

pub fn bootstrap_store_with_keyring(
    db_path: &Path,
    keyring: &dyn KeyringStore,
) -> Result<(Store, BootstrapVaultResult), CoreError> {
    let store = Store::open_with_optional_vault(db_path, None)?;
    let sentinel_b64 = store.get_metadata(VAULT_SENTINEL_METADATA_KEY)?;

    match sentinel_b64 {
        None => {
            let vault = match keyring.get_master_key()? {
                Some(raw) if !raw.trim().is_empty() => SecretVault::from_key_str(&raw)?,
                _ => {
                    let generated = SecretVault::generate_random();
                    keyring.set_master_key(&generated.to_base64())?;
                    generated
                }
            };
            let sentinel = vault.encrypt_sentinel()?;
            store.set_metadata(VAULT_SENTINEL_METADATA_KEY, &STANDARD.encode(sentinel))?;
            store.set_active_vault(vault.clone());
            store.set_recovery_required(None);
            Ok((store, BootstrapVaultResult::Ready(vault)))
        }
        Some(encoded) => {
            let sentinel_bytes = match STANDARD.decode(encoded.trim()) {
                Ok(b) => b,
                Err(_) => {
                    let reason = "本地数据库的密钥校验哨兵已损坏，需要重置加密凭据".to_string();
                    store.set_recovery_required(Some(reason.clone()));
                    return Ok((store, BootstrapVaultResult::RecoveryRequired { reason }));
                }
            };

            let maybe_key = keyring.get_master_key()?;
            let Some(raw_key) = maybe_key.filter(|k| !k.trim().is_empty()) else {
                let reason = "系统凭证库中未找到主密钥（可能因更换设备或重装系统），请重置加密凭据以恢复使用".to_string();
                store.set_recovery_required(Some(reason.clone()));
                return Ok((store, BootstrapVaultResult::RecoveryRequired { reason }));
            };

            match SecretVault::from_key_str(&raw_key)
                .and_then(|vault| vault.verify_sentinel(&sentinel_bytes).map(|()| vault))
            {
                Ok(vault) => {
                    store.set_active_vault(vault.clone());
                    store.set_recovery_required(None);
                    Ok((store, BootstrapVaultResult::Ready(vault)))
                }
                Err(_) => {
                    let reason = "系统凭证库中的主密钥与当前本地数据库不匹配，无法解密已保存的敏感凭据，请重置加密凭据".to_string();
                    store.set_recovery_required(Some(reason.clone()));
                    Ok((store, BootstrapVaultResult::RecoveryRequired { reason }))
                }
            }
        }
    }
}

pub fn reset_encrypted_credentials(
    store: &Store,
    keyring: &dyn KeyringStore,
    now: DateTime<Utc>,
) -> Result<PreservedBusinessCounts, CoreError> {
    let new_vault = SecretVault::generate_random();
    keyring.set_master_key(&new_vault.to_base64())?;
    let sentinel_b64 = STANDARD.encode(new_vault.encrypt_sentinel()?);
    store.reset_encrypted_secrets_and_swap_vault(new_vault, &sentinel_b64, now)
}
