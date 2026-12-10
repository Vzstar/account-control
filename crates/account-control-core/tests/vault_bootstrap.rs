use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use account_control_core::domain::{
    CreateChannelAccountRequest, CreatePersonaRequest, CreateProxyRequest, ExecutionBackend,
    Platform, ProxyScheme, TemplateId,
};
use account_control_core::error::CoreError;
use account_control_core::keyring::{
    bootstrap_store_with_keyring, bootstrap_store_with_legacy_key, BootstrapVaultResult,
    InMemoryKeyringStore, KeyringStore, VAULT_SENTINEL_METADATA_KEY,
};
use account_control_core::store::{Store, StoredAppSettings, StoredAppSettingsSecrets};
use account_control_core::vault::{SecretVault, MASTER_KEY_ENV};
use chrono::Utc;
use rusqlite::Connection;
use serde_json::json;
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};

const LEGACY_API_KEY: &str = "legacy-test-api-key";

fn write_legacy_settings(store: &Store) {
    store
        .save_app_settings(
            &StoredAppSettings::default(),
            &StoredAppSettingsSecrets {
                simple_api_key: Some(LEGACY_API_KEY.to_string()),
                ..Default::default()
            },
            Utc::now(),
        )
        .unwrap();
}

fn write_legacy_account(store: &Store) -> (String, String) {
    let now = Utc::now();
    let proxy = store
        .create_proxy(
            CreateProxyRequest {
                label: "Legacy proxy".to_string(),
                scheme: ProxyScheme::Http,
                host: "proxy.example.test".to_string(),
                port: 8000,
                username: Some("legacy-test-user".to_string()),
                password: Some("legacy-test-password".to_string()),
            },
            now,
        )
        .unwrap();
    let persona = store
        .create_persona(
            CreatePersonaRequest {
                name: "Legacy persona".to_string(),
                topic_positioning: "test".to_string(),
                tone_of_voice: "test".to_string(),
                default_template_id: TemplateId::Checklist,
                style_config: Default::default(),
            },
            now,
        )
        .unwrap();
    let account = store
        .create_account(
            CreateChannelAccountRequest {
                persona_id: persona.id,
                platform: Platform::Xiaohongshu,
                display_name: "Legacy account".to_string(),
                execution_backend: ExecutionBackend::BuiltinBrowser,
                external_profile_id: None,
                proxy_endpoint_id: Some(proxy.id.clone()),
                is_dev_direct: false,
            },
            now,
        )
        .unwrap();
    store
        .save_account_storage_state(&account, &json!({"cookies": []}), now)
        .unwrap();
    (proxy.id, account.id)
}

fn assert_legacy_settings_readable(store: &Store) {
    assert_eq!(
        store
            .load_app_settings()
            .unwrap()
            .1
            .simple_api_key
            .as_deref(),
        Some(LEGACY_API_KEY)
    );
}

fn spawn_headless(data_dir: &Path, vault: &SecretVault) -> Child {
    std::fs::write(data_dir.join(".env"), "").unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_account-control-server"));
    command
        .current_dir(data_dir)
        .env_clear()
        .env("ACCOUNT_CONTROL_DATA_DIR", data_dir)
        .env("ACCOUNT_CONTROL_BIND", "127.0.0.1:0")
        .env(MASTER_KEY_ENV, vault.to_base64())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.env("SystemRoot", std::env::var_os("SystemRoot").unwrap());
    command.spawn().unwrap()
}

#[test]
fn legacy_database_without_matching_key_requires_recovery_without_changing_credentials() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("legacy.db");
    let original_vault = SecretVault::from_raw_bytes([11; 32]);
    write_legacy_settings(&Store::open(&db_path, original_vault.clone()).unwrap());

    let wrong_key = SecretVault::from_raw_bytes([12; 32]).to_base64();
    for initial_key in [Some(wrong_key), None, Some("malformed".to_string())] {
        let keyring = match initial_key.as_ref() {
            Some(key) => InMemoryKeyringStore::with_key(key),
            None => InMemoryKeyringStore::new(),
        };
        let (store, result) = bootstrap_store_with_keyring(&db_path, &keyring).unwrap();
        assert!(matches!(
            result,
            BootstrapVaultResult::RecoveryRequired { .. }
        ));
        assert!(matches!(
            store.load_app_settings(),
            Err(CoreError::RecoveryRequired(_))
        ));
        assert_eq!(
            store.get_metadata(VAULT_SENTINEL_METADATA_KEY).unwrap(),
            None
        );
        assert_eq!(keyring.get_master_key().unwrap(), initial_key);
    }

    let original_keyring = InMemoryKeyringStore::with_key(original_vault.to_base64());
    let (store, result) = bootstrap_store_with_keyring(&db_path, &original_keyring).unwrap();
    assert!(matches!(result, BootstrapVaultResult::Ready(_)));
    assert_legacy_settings_readable(&store);
    assert!(store
        .get_metadata(VAULT_SENTINEL_METADATA_KEY)
        .unwrap()
        .is_some());
}

#[test]
fn authenticated_legacy_key_migrates_and_all_credentials_remain_readable_after_restart() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("legacy.db");
    let vault = SecretVault::from_raw_bytes([21; 32]);
    let legacy_key = vault.to_base64();
    let legacy_store = Store::open(&db_path, vault).unwrap();
    write_legacy_settings(&legacy_store);
    let (proxy_id, account_id) = write_legacy_account(&legacy_store);
    drop(legacy_store);

    let keyring = InMemoryKeyringStore::new();
    let (store, result) =
        bootstrap_store_with_legacy_key(&db_path, &keyring, Some(&legacy_key)).unwrap();
    assert!(matches!(result, BootstrapVaultResult::Ready(_)));
    assert_eq!(
        keyring.get_master_key().unwrap().as_deref(),
        Some(legacy_key.as_str())
    );
    assert!(store
        .get_metadata(VAULT_SENTINEL_METADATA_KEY)
        .unwrap()
        .is_some());
    drop(store);

    let (store, result) = bootstrap_store_with_keyring(&db_path, &keyring).unwrap();
    assert!(matches!(result, BootstrapVaultResult::Ready(_)));
    assert_legacy_settings_readable(&store);
    let (_, credentials) = store.get_proxy_with_credentials(&proxy_id).unwrap();
    assert_eq!(
        credentials.unwrap().password.as_deref(),
        Some("legacy-test-password")
    );
    assert_eq!(
        store
            .get_account_storage_state(&store.get_account(&account_id).unwrap())
            .unwrap(),
        Some(json!({"cookies": []}))
    );
}

#[test]
fn legacy_database_with_any_damaged_encrypted_column_stays_locked() {
    for (table, column) in [
        ("proxy_endpoints", "credentials_ciphertext"),
        ("channel_accounts", "storage_state_ciphertext"),
        ("app_settings", "api_keys_ciphertext"),
    ] {
        let dir = TempDir::new().unwrap();
        let db_path = dir.path().join("legacy.db");
        let vault = SecretVault::from_raw_bytes([31; 32]);
        let legacy_key = vault.to_base64();
        let store = Store::open(&db_path, vault).unwrap();
        write_legacy_settings(&store);
        write_legacy_account(&store);
        drop(store);

        let conn = Connection::open(&db_path).unwrap();
        conn.execute(&format!("UPDATE {table} SET {column} = X'01'"), [])
            .unwrap();
        let keyring = InMemoryKeyringStore::new();
        let (store, result) =
            bootstrap_store_with_legacy_key(&db_path, &keyring, Some(&legacy_key)).unwrap();
        assert!(
            matches!(result, BootstrapVaultResult::RecoveryRequired { .. }),
            "{table}.{column}"
        );
        assert_eq!(
            store.get_metadata(VAULT_SENTINEL_METADATA_KEY).unwrap(),
            None
        );
        assert_eq!(keyring.get_master_key().unwrap(), None);
        let damaged_blob: Vec<u8> = conn
            .query_row(&format!("SELECT {column} FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(damaged_blob, vec![1]);
    }
}

#[test]
fn legacy_key_unlocks_its_database_without_replacing_another_databases_key() {
    let dir = TempDir::new().unwrap();
    let other_db_path = dir.path().join("other.db");
    let legacy_db_path = dir.path().join("legacy.db");
    let vault = SecretVault::from_raw_bytes([41; 32]);
    let legacy_key = vault.to_base64();
    write_legacy_settings(&Store::open(&legacy_db_path, vault).unwrap());

    let keyring = InMemoryKeyringStore::new();
    let (store, result) = bootstrap_store_with_keyring(&other_db_path, &keyring).unwrap();
    assert!(matches!(result, BootstrapVaultResult::Ready(_)));
    let existing_key = keyring.get_master_key().unwrap().unwrap();
    drop(store);

    for _ in 0..2 {
        let (store, result) =
            bootstrap_store_with_legacy_key(&legacy_db_path, &keyring, Some(&legacy_key)).unwrap();
        assert!(matches!(result, BootstrapVaultResult::Ready(_)));
        assert_legacy_settings_readable(&store);
        assert!(store
            .get_metadata(VAULT_SENTINEL_METADATA_KEY)
            .unwrap()
            .is_some());
        assert_eq!(
            keyring.get_master_key().unwrap().as_deref(),
            Some(existing_key.as_str())
        );
    }
    let (_, result) = bootstrap_store_with_keyring(&other_db_path, &keyring).unwrap();
    assert!(matches!(result, BootstrapVaultResult::Ready(_)));
}

#[tokio::test]
async fn headless_rejects_wrong_key_for_sealed_and_unsealed_databases_before_serving() {
    for sealed in [false, true] {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join(".env"), "").unwrap();
        let db_path = dir.path().join("account_control.db");
        let vault = SecretVault::from_raw_bytes([51; 32]);
        let store = if sealed {
            let keyring = InMemoryKeyringStore::with_key(vault.to_base64());
            bootstrap_store_with_keyring(&db_path, &keyring).unwrap().0
        } else {
            Store::open(&db_path, vault.clone()).unwrap()
        };
        write_legacy_settings(&store);
        let sentinel = store.get_metadata(VAULT_SENTINEL_METADATA_KEY).unwrap();
        drop(store);

        let child = spawn_headless(dir.path(), &SecretVault::from_raw_bytes([52; 32]));
        let output = tokio::time::timeout(Duration::from_secs(5), child.wait_with_output())
            .await
            .expect("headless server kept running with an unverified master key")
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains("FATAL:"), "{error}");
        assert!(error.contains(MASTER_KEY_ENV), "{error}");

        let store = Store::open(&db_path, vault).unwrap();
        assert_eq!(
            store.get_metadata(VAULT_SENTINEL_METADATA_KEY).unwrap(),
            sentinel
        );
        assert_legacy_settings_readable(&store);
    }
}

#[tokio::test]
async fn headless_starts_with_the_environment_key_on_new_and_legacy_databases() {
    for legacy in [false, true] {
        let dir = TempDir::new().unwrap();
        let db_path = dir.path().join("account_control.db");
        let vault = SecretVault::from_raw_bytes([61; 32]);
        if legacy {
            write_legacy_settings(&Store::open(&db_path, vault.clone()).unwrap());
        }

        let mut child = spawn_headless(dir.path(), &vault);
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let listening = tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(line) = lines.next_line().await.unwrap() {
                if line.contains("account-control-server listening") {
                    return true;
                }
            }
            false
        })
        .await
        .unwrap();
        if !listening {
            let output = child.wait_with_output().await.unwrap();
            panic!(
                "headless server exited during valid vault bootstrap: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        child.kill().await.unwrap();

        let store = Store::open(&db_path, vault).unwrap();
        assert!(store
            .get_metadata(VAULT_SENTINEL_METADATA_KEY)
            .unwrap()
            .is_some());
        if legacy {
            assert_legacy_settings_readable(&store);
        }
    }
}
