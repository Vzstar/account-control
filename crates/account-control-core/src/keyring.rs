use std::path::Path;
use std::sync::{Arc, Mutex};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use chrono::{DateTime, Utc};

use crate::domain::PreservedBusinessCounts;
use crate::error::CoreError;
use crate::store::{LegacyVaultContents, Store, VaultBootstrap};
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
    bootstrap_store_with_legacy_key(db_path, keyring, None)
}

pub fn bootstrap_store_with_legacy_key(
    db_path: &Path,
    keyring: &dyn KeyringStore,
    legacy_key: Option<&str>,
) -> Result<(Store, BootstrapVaultResult), CoreError> {
    let store = Store::open_with_optional_vault(db_path, None)?;
    let result = store.with_vault_bootstrap(|db| bootstrap_vault(db, keyring, legacy_key))?;
    match &result {
        BootstrapVaultResult::Ready(vault) => store.set_active_vault(vault.clone()),
        BootstrapVaultResult::RecoveryRequired { reason } => {
            store.set_recovery_required(Some(reason.clone()));
        }
    }
    Ok((store, result))
}

fn bootstrap_vault(
    db: &VaultBootstrap<'_>,
    keyring: &dyn KeyringStore,
    legacy_key: Option<&str>,
) -> Result<BootstrapVaultResult, CoreError> {
    let sentinel = match db.sentinel()? {
        Some(encoded) => {
            let Ok(decoded) = STANDARD.decode(encoded.trim()) else {
                return Ok(recovery_required(
                    "本地数据库的密钥校验哨兵已损坏，需要重置加密凭据",
                ));
            };
            Some(decoded)
        }
        None => None,
    };
    let primary_key = keyring
        .get_master_key()?
        .filter(|key| !key.trim().is_empty());
    let primary_vault = primary_key
        .as_deref()
        .and_then(|key| SecretVault::from_key_str(key).ok());
    let legacy_vault = legacy_key.and_then(|key| SecretVault::from_key_str(key).ok());

    let vault = if let Some(sentinel) = sentinel.as_deref() {
        let Some(vault) = [primary_vault, legacy_vault]
            .into_iter()
            .flatten()
            .find(|vault| vault.verify_sentinel(sentinel).is_ok())
        else {
            let reason = if primary_key.is_none() && legacy_key.is_none() {
                "系统凭证库中未找到主密钥。若持有原密钥，请设置 ACCOUNT_CONTROL_MASTER_KEY 后重启，否则请重置加密凭据"
            } else {
                "当前主密钥与本地数据库不匹配。若持有原密钥，请设置 ACCOUNT_CONTROL_MASTER_KEY 后重启，否则请重置加密凭据"
            };
            return Ok(recovery_required(reason));
        };
        vault
    } else {
        match db.check_legacy_contents(primary_vault.as_ref())? {
            LegacyVaultContents::Empty => match primary_vault {
                Some(vault) => vault,
                None if primary_key.is_none() => SecretVault::generate_random(),
                None => {
                    return Ok(recovery_required(
                        "系统凭证库中的主密钥格式无效，请重置加密凭据",
                    ));
                }
            },
            LegacyVaultContents::Authenticated(vault) => vault.clone(),
            LegacyVaultContents::Locked => {
                let LegacyVaultContents::Authenticated(vault) =
                    db.check_legacy_contents(legacy_vault.as_ref())?
                else {
                    return Ok(recovery_required(
                        "无法解密本地数据库中已有的凭据。若持有旧密钥，请设置 ACCOUNT_CONTROL_MASTER_KEY 后重启，否则请重置加密凭据",
                    ));
                };
                vault.clone()
            }
        }
    };

    if primary_key.is_none() {
        keyring.set_master_key(&vault.to_base64())?;
    }
    if sentinel.is_none() {
        db.write_sentinel(&STANDARD.encode(vault.encrypt_sentinel()?))?;
    }
    Ok(BootstrapVaultResult::Ready(vault))
}

fn recovery_required(reason: &str) -> BootstrapVaultResult {
    BootstrapVaultResult::RecoveryRequired {
        reason: reason.to_string(),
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
