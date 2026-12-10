use std::path::Path;
use std::str::FromStr;
use std::sync::{Arc, Mutex, RwLock};

use chrono::{DateTime, Duration, Utc};
use rusqlite::types::ValueRef;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::adapter_pack::{
    bundled_baseline_envelope, BUNDLED_BASELINE_VERSION, DEFAULT_ROLLBACK_THRESHOLD,
};
use crate::domain::{
    AccountVariant, AdapterPack, AdapterPackHistoryItem, AdapterPackStateResponse,
    AdapterPackStatus, AuditEvent, Brief, BriefStatus, CanonicalAsset, CardSpec, ChannelAccount,
    ChannelAccountStatus, ComplianceGateReport, CreateBriefRequest, CreateChannelAccountRequest,
    CreatePersonaRequest, CreateProxyRequest, DeduplicationGateReport, DraftDelivery,
    DraftDeliveryStatus, EnvironmentPreflightReport, EnvironmentPreflightStatus, ExecutionBackend,
    Persona, PersonaStyleConfig, Platform, PlatformRendition, PreservedBusinessCounts,
    ProhibitedRule, ProhibitedRuleInput, ProxyCredentials, ProxyEndpoint, ProxyScheme,
    RenderedCardFile, SettingsMode, SignedAdapterPackEnvelope, TemplateId,
    UpdateChannelAccountRequest, UpdatePersonaRequest, VariantStatus,
};
use crate::error::CoreError;
use crate::gates::{
    default_prohibited_rules, variant_text_for_embedding, DedupReference, TextEmbedding,
};
use crate::keyring::VAULT_SENTINEL_METADATA_KEY;
use crate::preflight::{require_ready_preflight, SiblingPreflightSnapshot};
use crate::vault::SecretVault;

pub const DEFAULT_ADSPOWER_API_URL: &str = "http://127.0.0.1:50325";
pub const DEFAULT_BITBROWSER_API_URL: &str = "http://127.0.0.1:54345";
pub const DEFAULT_EGRESS_PROBE_URL: &str = "https://api.ipify.org?format=json";
const ADAPTER_CONSECUTIVE_BROKEN_META_KEY: &str = "adapter_pack_consecutive_selector_broken";
const ADAPTER_ROLLBACK_THRESHOLD_META_KEY: &str = "adapter_pack_rollback_threshold";
const DELIVERY_PREFLIGHT_FAILED: &str = "账号环境预检未通过，请修复阻断项并重新执行环境预检";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredAppSettings {
    #[serde(default)]
    pub settings_mode: SettingsMode,
    #[serde(default)]
    pub simple_base_url: String,
    #[serde(default)]
    pub simple_model: String,
    #[serde(default)]
    pub simple_embedding_model: String,
    #[serde(default)]
    pub canonical_base_url: String,
    #[serde(default)]
    pub canonical_model: String,
    #[serde(default)]
    pub variant_base_url: String,
    #[serde(default)]
    pub variant_model: String,
    #[serde(default)]
    pub embedding_base_url: String,
    #[serde(default)]
    pub embedding_model: String,
    #[serde(default)]
    pub image_base_url: Option<String>,
    #[serde(default)]
    pub image_model: Option<String>,
    #[serde(default = "default_adspower_url")]
    pub adspower_api_url: String,
    #[serde(default = "default_bitbrowser_url")]
    pub bitbrowser_api_url: String,
    #[serde(default)]
    pub browser_executable_path: Option<String>,
    #[serde(default)]
    pub adapter_pack_manifest_url: Option<String>,
    #[serde(default = "default_egress_probe_url")]
    pub preflight_egress_probe_url: String,
}

#[derive(Debug, Clone)]
pub struct LeasedDelivery {
    pub delivery: DraftDelivery,
    pub lease_token: String,
    pub lease_expires_at: DateTime<Utc>,
}

#[derive(Clone, Copy)]
pub(crate) struct DeliveryReconciliation<'a> {
    pub delivery: &'a DraftDelivery,
    pub account: &'a ChannelAccount,
    pub updated_storage_state: Option<&'a Value>,
}

enum DeliveryTransitionGuard<'a> {
    Unfenced,
    Lease(&'a str),
    Submit {
        lease: &'a LeasedDelivery,
        binding_revision: i64,
        preflight_validity: Option<Duration>,
    },
    Reconciliation(DeliveryReconciliation<'a>),
}

fn default_adspower_url() -> String {
    DEFAULT_ADSPOWER_API_URL.to_string()
}

fn default_bitbrowser_url() -> String {
    DEFAULT_BITBROWSER_API_URL.to_string()
}

fn default_egress_probe_url() -> String {
    DEFAULT_EGRESS_PROBE_URL.to_string()
}

impl Default for StoredAppSettings {
    fn default() -> Self {
        Self {
            settings_mode: SettingsMode::Simple,
            simple_base_url: String::new(),
            simple_model: "gpt-4o-mini".to_string(),
            simple_embedding_model: "text-embedding-3-small".to_string(),
            canonical_base_url: String::new(),
            canonical_model: String::new(),
            variant_base_url: String::new(),
            variant_model: String::new(),
            embedding_base_url: String::new(),
            embedding_model: String::new(),
            image_base_url: None,
            image_model: None,
            adspower_api_url: default_adspower_url(),
            bitbrowser_api_url: default_bitbrowser_url(),
            browser_executable_path: None,
            adapter_pack_manifest_url: None,
            preflight_egress_probe_url: default_egress_probe_url(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StoredAppSettingsSecrets {
    #[serde(default)]
    pub simple_api_key: Option<String>,
    #[serde(default)]
    pub canonical_api_key: Option<String>,
    #[serde(default)]
    pub variant_api_key: Option<String>,
    #[serde(default)]
    pub embedding_api_key: Option<String>,
    #[serde(default)]
    pub image_api_key: Option<String>,
}

#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
    vault: Arc<RwLock<Option<SecretVault>>>,
    recovery_reason: Arc<RwLock<Option<String>>>,
    _data_dir_lock: Option<Arc<crate::data_dir::DataDirLock>>,
}

pub(crate) enum LegacyVaultContents<'a> {
    Empty,
    Authenticated(&'a SecretVault),
    Locked,
}

pub(crate) struct VaultBootstrap<'a> {
    conn: &'a Connection,
}

impl VaultBootstrap<'_> {
    pub(crate) fn sentinel(&self) -> Result<Option<String>, CoreError> {
        read_metadata(self.conn, VAULT_SENTINEL_METADATA_KEY)
    }

    pub(crate) fn write_sentinel(&self, value: &str) -> Result<(), CoreError> {
        write_metadata(self.conn, VAULT_SENTINEL_METADATA_KEY, value)
    }

    pub(crate) fn check_legacy_contents<'a>(
        &self,
        vault: Option<&'a SecretVault>,
    ) -> Result<LegacyVaultContents<'a>, CoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT credentials_ciphertext FROM proxy_endpoints WHERE credentials_ciphertext IS NOT NULL
             UNION ALL
             SELECT storage_state_ciphertext FROM channel_accounts WHERE storage_state_ciphertext IS NOT NULL
             UNION ALL
             SELECT api_keys_ciphertext FROM app_settings WHERE api_keys_ciphertext IS NOT NULL",
        )?;
        let mut rows = stmt.query([])?;
        let mut contents = LegacyVaultContents::Empty;
        while let Some(row) = rows.next()? {
            let (Some(vault), ValueRef::Blob(ciphertext)) = (vault, row.get_ref(0)?) else {
                return Ok(LegacyVaultContents::Locked);
            };
            if vault.decrypt(ciphertext).is_err() {
                return Ok(LegacyVaultContents::Locked);
            }
            contents = LegacyVaultContents::Authenticated(vault);
        }
        Ok(contents)
    }
}

fn read_metadata(conn: &Connection, key: &str) -> Result<Option<String>, CoreError> {
    conn.query_row(
        "SELECT value FROM metadata WHERE key = ?1",
        params![key],
        |row| row.get(0),
    )
    .optional()
    .map_err(CoreError::from)
}

fn write_metadata(conn: &Connection, key: &str, value: &str) -> Result<(), CoreError> {
    conn.execute(
        "INSERT INTO metadata (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

impl Store {
    pub fn open(db_path: &Path, vault: SecretVault) -> Result<Self, CoreError> {
        Self::open_with_optional_vault(db_path, Some(vault))
    }

    pub fn open_with_optional_vault(
        db_path: &Path,
        vault: Option<SecretVault>,
    ) -> Result<Self, CoreError> {
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(db_path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = FULL;
             PRAGMA busy_timeout = 5000;
             PRAGMA foreign_keys = ON;",
        )?;

        let store = Self {
            conn: Arc::new(Mutex::new(conn)),
            vault: Arc::new(RwLock::new(vault)),
            recovery_reason: Arc::new(RwLock::new(None)),
            _data_dir_lock: None,
        };
        store.migrate()?;
        Ok(store)
    }

    /// Retains an acquired data directory lock in this store and any clones created from it.
    pub fn with_data_dir_lock(mut self, lock: crate::data_dir::DataDirLock) -> Self {
        self._data_dir_lock = Some(Arc::new(lock));
        self
    }

    fn require_vault(&self) -> Result<SecretVault, CoreError> {
        if let Some(reason) = self.recovery_reason() {
            return Err(CoreError::RecoveryRequired(reason));
        }
        self.vault
            .read()
            .expect("vault rwlock poisoned")
            .clone()
            .ok_or_else(|| {
                CoreError::RecoveryRequired(
                    "主密钥未就绪，请先执行加密凭据重置".to_string(),
                )
            })
    }

    pub fn is_recovery_required(&self) -> bool {
        self.recovery_reason
            .read()
            .expect("recovery_reason rwlock poisoned")
            .is_some()
    }

    pub fn recovery_reason(&self) -> Option<String> {
        self.recovery_reason
            .read()
            .expect("recovery_reason rwlock poisoned")
            .clone()
    }

    pub fn set_recovery_required(&self, reason: Option<String>) {
        *self
            .recovery_reason
            .write()
            .expect("recovery_reason rwlock poisoned") = reason;
    }

    pub fn set_active_vault(&self, vault: SecretVault) {
        *self.vault.write().expect("vault rwlock poisoned") = Some(vault);
    }

    pub fn get_metadata(&self, key: &str) -> Result<Option<String>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        read_metadata(&conn, key)
    }

    pub fn set_metadata(&self, key: &str, value: &str) -> Result<(), CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        write_metadata(&conn, key, value)
    }

    pub(crate) fn with_vault_bootstrap<T>(
        &self,
        bootstrap: impl FnOnce(&VaultBootstrap<'_>) -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        let mut conn = self.conn.lock().expect("sqlite mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let result = bootstrap(&VaultBootstrap { conn: &tx })?;
        tx.commit()?;
        Ok(result)
    }

    pub fn checkpoint_wal(&self) -> Result<(), CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }

    pub fn count_preserved_business_records(&self) -> Result<PreservedBusinessCounts, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let count_table = |table: &str| -> Result<usize, CoreError> {
            let n: i64 = conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| {
                r.get(0)
            })?;
            Ok(n.max(0) as usize)
        };
        Ok(PreservedBusinessCounts {
            personas: count_table("personas")?,
            accounts: count_table("channel_accounts")?,
            briefs: count_table("briefs")?,
            variants: count_table("account_variants")?,
            renditions: count_table("platform_renditions")?,
            deliveries: count_table("draft_deliveries")?,
            audit_events: count_table("audit_events")?,
        })
    }

    pub fn reset_encrypted_secrets_and_swap_vault(
        &self,
        new_vault: SecretVault,
        new_sentinel_b64: &str,
        now: DateTime<Utc>,
    ) -> Result<PreservedBusinessCounts, CoreError> {
        let now_str = now.to_rfc3339();
        {
            let mut conn = self.conn.lock().expect("sqlite mutex poisoned");
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute(
                "UPDATE proxy_endpoints SET credentials_ciphertext = NULL, has_credentials = 0",
                [],
            )?;
            tx.execute(
                "UPDATE channel_accounts SET storage_state_ciphertext = NULL, updated_at = ?1",
                params![now_str],
            )?;
            tx.execute(
                "UPDATE app_settings SET api_keys_ciphertext = NULL, updated_at = ?1",
                params![now_str],
            )?;
            write_metadata(&tx, VAULT_SENTINEL_METADATA_KEY, new_sentinel_b64)?;
            let event_id = Uuid::new_v4().to_string();
            tx.execute(
                "INSERT INTO audit_events
                 (id, event_type, entity_type, entity_id, account_id, severity, message,
                  payload_json, created_at)
                 VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, ?7, ?8)",
                params![
                    event_id,
                    "vault_credentials_reset",
                    "system",
                    "vault",
                    "warning",
                    "Operator reset encrypted credentials and rotated local master key; all business data preserved",
                    serde_json::to_string(&json!({ "non_destructive": true }))?,
                    now_str,
                ],
            )?;
            tx.commit()?;
        }

        self.set_active_vault(new_vault);
        self.set_recovery_required(None);
        self.count_preserved_business_records()
    }

    fn migrate(&self) -> Result<(), CoreError> {
        let mut conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS metadata (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS compliance_rules (
                id TEXT PRIMARY KEY,
                pattern TEXT NOT NULL,
                is_regex INTEGER NOT NULL,
                category TEXT NOT NULL DEFAULT '',
                description TEXT NOT NULL DEFAULT '',
                enabled INTEGER NOT NULL DEFAULT 1,
                sort_order INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS personas (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                topic_positioning TEXT NOT NULL,
                tone_of_voice TEXT NOT NULL,
                default_template_id TEXT NOT NULL,
                style_config_json TEXT NOT NULL,
                archived INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS proxy_endpoints (
                id TEXT PRIMARY KEY,
                label TEXT NOT NULL,
                scheme TEXT NOT NULL,
                host TEXT NOT NULL,
                port INTEGER NOT NULL,
                credentials_ciphertext BLOB,
                has_credentials INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS channel_accounts (
                id TEXT PRIMARY KEY,
                persona_id TEXT NOT NULL REFERENCES personas(id),
                platform TEXT NOT NULL,
                display_name TEXT NOT NULL,
                status TEXT NOT NULL,
                proxy_endpoint_id TEXT REFERENCES proxy_endpoints(id),
                is_dev_direct INTEGER NOT NULL DEFAULT 0,
                storage_state_ciphertext BLOB,
                quarantine_reason TEXT,
                last_canary_at TEXT,
                last_canary_ok INTEGER,
                last_canary_details TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE UNIQUE INDEX IF NOT EXISTS idx_unique_active_proxy
                ON channel_accounts(proxy_endpoint_id)
                WHERE proxy_endpoint_id IS NOT NULL AND status != 'archived';

            CREATE UNIQUE INDEX IF NOT EXISTS idx_unique_dev_direct
                ON channel_accounts(is_dev_direct)
                WHERE is_dev_direct = 1 AND status != 'archived';

            CREATE TABLE IF NOT EXISTS briefs (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                topic_instruction TEXT NOT NULL,
                reference_text TEXT,
                raw_image_paths_json TEXT NOT NULL,
                target_account_ids_json TEXT NOT NULL,
                require_canonical_review INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL,
                canonical_asset_json TEXT,
                error_message TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS account_variants (
                id TEXT PRIMARY KEY,
                brief_id TEXT NOT NULL REFERENCES briefs(id),
                account_id TEXT NOT NULL REFERENCES channel_accounts(id),
                status TEXT NOT NULL,
                title TEXT NOT NULL,
                body TEXT NOT NULL,
                hashtags_json TEXT NOT NULL,
                template_id TEXT NOT NULL,
                cards_json TEXT NOT NULL,
                ai_disclosure_enabled INTEGER NOT NULL DEFAULT 1,
                retry_count INTEGER NOT NULL DEFAULT 0,
                compliance_report_json TEXT,
                deduplication_report_json TEXT,
                embedding_json TEXT,
                embedding_space_json TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_variants_brief ON account_variants(brief_id);
            CREATE INDEX IF NOT EXISTS idx_variants_status ON account_variants(status);

            CREATE TABLE IF NOT EXISTS platform_renditions (
                id TEXT PRIMARY KEY,
                variant_id TEXT NOT NULL REFERENCES account_variants(id),
                version INTEGER NOT NULL,
                platform TEXT NOT NULL,
                template_id TEXT NOT NULL,
                ai_disclosure_enabled INTEGER NOT NULL DEFAULT 1,
                rendered_files_json TEXT NOT NULL,
                image_phashes_json TEXT NOT NULL,
                output_dir TEXT NOT NULL,
                safe_zone_ok INTEGER NOT NULL DEFAULT 1,
                overflow_detected INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL
            );

            CREATE UNIQUE INDEX IF NOT EXISTS idx_rendition_variant_version
                ON platform_renditions(variant_id, version);

            CREATE TABLE IF NOT EXISTS draft_deliveries (
                id TEXT PRIMARY KEY,
                account_id TEXT NOT NULL REFERENCES channel_accounts(id),
                variant_id TEXT NOT NULL REFERENCES account_variants(id),
                rendition_id TEXT NOT NULL REFERENCES platform_renditions(id),
                idempotency_key TEXT NOT NULL UNIQUE,
                status TEXT NOT NULL,
                remote_draft_id TEXT,
                attempt_count INTEGER NOT NULL DEFAULT 0,
                reconcile_attempts INTEGER NOT NULL DEFAULT 0,
                last_error TEXT,
                scheduled_at TEXT NOT NULL,
                lease_owner TEXT,
                lease_expires_at TEXT,
                delivered_at TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_deliveries_status_sched
                ON draft_deliveries(status, scheduled_at);
            CREATE INDEX IF NOT EXISTS idx_deliveries_account_delivered
                ON draft_deliveries(account_id, status, delivered_at);

            CREATE TABLE IF NOT EXISTS audit_events (
                id TEXT PRIMARY KEY,
                event_type TEXT NOT NULL,
                entity_type TEXT NOT NULL,
                entity_id TEXT NOT NULL,
                account_id TEXT,
                severity TEXT NOT NULL,
                message TEXT NOT NULL,
                payload_json TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_audit_created ON audit_events(created_at);

            CREATE TABLE IF NOT EXISTS app_settings (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                settings_json TEXT NOT NULL,
                api_keys_ciphertext BLOB,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS adapter_packs (
                version TEXT PRIMARY KEY,
                platform TEXT NOT NULL,
                status TEXT NOT NULL,
                key_id TEXT NOT NULL,
                signature_verified INTEGER NOT NULL DEFAULT 1,
                payload_json TEXT NOT NULL,
                signature_base64 TEXT NOT NULL,
                activated_at TEXT NOT NULL,
                is_active INTEGER NOT NULL DEFAULT 0,
                is_known_good INTEGER NOT NULL DEFAULT 0,
                sort_seq INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS preflight_history (
                id TEXT PRIMARY KEY,
                account_id TEXT NOT NULL REFERENCES channel_accounts(id),
                status TEXT NOT NULL,
                report_json TEXT NOT NULL,
                checked_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_preflight_history_account
                ON preflight_history(account_id, checked_at);",
        )?;

        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let has_embedding_space: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM pragma_table_info('account_variants')
             WHERE name = 'embedding_space_json')",
            [],
            |r| r.get(0),
        )?;
        if !has_embedding_space {
            tx.execute(
                "ALTER TABLE account_variants ADD COLUMN embedding_space_json TEXT",
                [],
            )?;
        }

        // Phase 1 -> Phase 1.5 additive column migrations on channel_accounts.
        let existing_cols: Vec<String> = {
            let mut stmt = tx.prepare("PRAGMA table_info(channel_accounts)")?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(1))?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        let ensure_col = |col_name: &str, alter_sql: &str| -> Result<(), CoreError> {
            if !existing_cols.iter().any(|c| c == col_name) {
                tx.execute(alter_sql, [])?;
            }
            Ok(())
        };
        ensure_col(
            "execution_backend",
            "ALTER TABLE channel_accounts ADD COLUMN execution_backend TEXT NOT NULL DEFAULT 'builtin_browser'",
        )?;
        ensure_col(
            "external_profile_id",
            "ALTER TABLE channel_accounts ADD COLUMN external_profile_id TEXT",
        )?;
        ensure_col(
            "last_preflight_at",
            "ALTER TABLE channel_accounts ADD COLUMN last_preflight_at TEXT",
        )?;
        ensure_col(
            "last_preflight_status",
            "ALTER TABLE channel_accounts ADD COLUMN last_preflight_status TEXT",
        )?;
        ensure_col(
            "last_preflight_report_json",
            "ALTER TABLE channel_accounts ADD COLUMN last_preflight_report_json TEXT",
        )?;
        ensure_col(
            "last_egress_ip",
            "ALTER TABLE channel_accounts ADD COLUMN last_egress_ip TEXT",
        )?;
        ensure_col(
            "last_fingerprint_hash",
            "ALTER TABLE channel_accounts ADD COLUMN last_fingerprint_hash TEXT",
        )?;
        if !existing_cols.iter().any(|c| c == "binding_revision") {
            tx.execute(
                "ALTER TABLE channel_accounts ADD COLUMN binding_revision INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
            tx.execute(
                "UPDATE channel_accounts
                 SET last_preflight_at = CASE WHEN last_preflight_status = 'fail' THEN last_preflight_at END,
                     last_preflight_report_json = CASE WHEN last_preflight_status = 'fail' THEN last_preflight_report_json END,
                     last_preflight_status = CASE WHEN last_preflight_status = 'fail' THEN 'fail' END,
                     last_egress_ip = NULL, last_fingerprint_hash = NULL",
                [],
            )?;
        }

        tx.execute(
            "CREATE UNIQUE INDEX IF NOT EXISTS idx_unique_external_profile
             ON channel_accounts(execution_backend, external_profile_id)
             WHERE external_profile_id IS NOT NULL AND status != 'archived'",
            [],
        )?;
        tx.commit()?;

        // Seed bundled baseline adapter pack if none exist yet.
        let pack_count: i64 =
            conn.query_row("SELECT COUNT(*) FROM adapter_packs", [], |r| r.get(0))?;
        if pack_count == 0 {
            let baseline = bundled_baseline_envelope();
            let now_str = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO adapter_packs
                 (version, platform, status, key_id, signature_verified, payload_json,
                  signature_base64, activated_at, is_active, is_known_good, sort_seq)
                 VALUES (?1, ?2, ?3, ?4, 1, ?5, ?6, ?7, 1, 1, 1)",
                params![
                    baseline.payload.version,
                    baseline.payload.platform.as_str(),
                    AdapterPackStatus::BundledBaseline.as_str(),
                    baseline.key_id,
                    serde_json::to_string(&baseline.payload)?,
                    baseline.signature_base64,
                    now_str,
                ],
            )?;
            conn.execute(
                "INSERT OR IGNORE INTO metadata (key, value) VALUES (?1, '0')",
                params![ADAPTER_CONSECUTIVE_BROKEN_META_KEY],
            )?;
            conn.execute(
                "INSERT OR IGNORE INTO metadata (key, value) VALUES (?1, ?2)",
                params![
                    ADAPTER_ROLLBACK_THRESHOLD_META_KEY,
                    DEFAULT_ROLLBACK_THRESHOLD.to_string(),
                ],
            )?;
        }

        let initialized: Option<String> = conn
            .query_row(
                "SELECT value FROM metadata WHERE key = 'compliance_rules_initialized'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        if initialized.is_none() {
            for (idx, rule) in default_prohibited_rules().into_iter().enumerate() {
                conn.execute(
                    "INSERT OR IGNORE INTO compliance_rules
                     (id, pattern, is_regex, category, description, enabled, sort_order)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        rule.id,
                        rule.pattern,
                        rule.is_regex as i32,
                        rule.category,
                        rule.description,
                        rule.enabled as i32,
                        idx as i64,
                    ],
                )?;
            }
            conn.execute(
                "INSERT INTO metadata (key, value) VALUES ('compliance_rules_initialized', '1')",
                [],
            )?;
        }

        Ok(())
    }

    // --- Compliance Rules ---

    pub fn list_compliance_rules(&self) -> Result<Vec<ProhibitedRule>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, pattern, is_regex, category, description, enabled
             FROM compliance_rules ORDER BY sort_order ASC, id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(ProhibitedRule {
                id: row.get(0)?,
                pattern: row.get(1)?,
                is_regex: row.get::<_, i32>(2)? != 0,
                category: row.get(3)?,
                description: row.get(4)?,
                enabled: row.get::<_, i32>(5)? != 0,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn replace_compliance_rules(
        &self,
        inputs: Vec<ProhibitedRuleInput>,
    ) -> Result<Vec<ProhibitedRule>, CoreError> {
        for rule in &inputs {
            if rule.pattern.trim().is_empty() {
                return Err(CoreError::Validation(
                    "compliance rule pattern must not be empty".to_string(),
                ));
            }
            if rule.is_regex {
                regex::Regex::new(&rule.pattern).map_err(|e| {
                    CoreError::Validation(format!(
                        "invalid regex pattern '{}': {e}",
                        rule.pattern
                    ))
                })?;
            }
        }

        let mut conn = self.conn.lock().expect("sqlite mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM compliance_rules", [])?;
        let mut saved = Vec::with_capacity(inputs.len());
        for (idx, input) in inputs.into_iter().enumerate() {
            let id = input
                .id
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| format!("rule-{}", Uuid::new_v4()));
            let rule = ProhibitedRule {
                id,
                pattern: input.pattern,
                is_regex: input.is_regex,
                category: input.category,
                description: input.description,
                enabled: input.enabled,
            };
            tx.execute(
                "INSERT INTO compliance_rules
                 (id, pattern, is_regex, category, description, enabled, sort_order)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    rule.id,
                    rule.pattern,
                    rule.is_regex as i32,
                    rule.category,
                    rule.description,
                    rule.enabled as i32,
                    idx as i64,
                ],
            )?;
            saved.push(rule);
        }
        tx.commit()?;
        Ok(saved)
    }

    // --- Personas ---

    pub fn list_personas(&self) -> Result<Vec<Persona>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, name, topic_positioning, tone_of_voice, default_template_id,
                    style_config_json, archived, created_at, updated_at
             FROM personas ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], map_persona_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r??);
        }
        Ok(out)
    }

    pub fn get_persona(&self, id: &str) -> Result<Persona, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.query_row(
            "SELECT id, name, topic_positioning, tone_of_voice, default_template_id,
                    style_config_json, archived, created_at, updated_at
             FROM personas WHERE id = ?1",
            params![id],
            map_persona_row,
        )
        .optional()?
        .transpose()?
        .ok_or_else(|| CoreError::NotFound(format!("persona '{id}' not found")))
    }

    pub fn create_persona(
        &self,
        req: CreatePersonaRequest,
        now: DateTime<Utc>,
    ) -> Result<Persona, CoreError> {
        if req.name.trim().is_empty() {
            return Err(CoreError::Validation("persona name is required".to_string()));
        }
        let id = Uuid::new_v4().to_string();
        let style_json = serde_json::to_string(&req.style_config)?;
        let now_str = now.to_rfc3339();
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.execute(
            "INSERT INTO personas
             (id, name, topic_positioning, tone_of_voice, default_template_id,
              style_config_json, archived, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, ?8)",
            params![
                id,
                req.name.trim(),
                req.topic_positioning.trim(),
                req.tone_of_voice.trim(),
                req.default_template_id.as_str(),
                style_json,
                now_str,
                now_str,
            ],
        )?;
        drop(conn);
        self.get_persona(&id)
    }

    pub fn update_persona(
        &self,
        id: &str,
        req: UpdatePersonaRequest,
        now: DateTime<Utc>,
    ) -> Result<Persona, CoreError> {
        let mut persona = self.get_persona(id)?;
        if let Some(name) = req.name {
            if name.trim().is_empty() {
                return Err(CoreError::Validation(
                    "persona name must not be empty".to_string(),
                ));
            }
            persona.name = name.trim().to_string();
        }
        if let Some(tp) = req.topic_positioning {
            persona.topic_positioning = tp.trim().to_string();
        }
        if let Some(tov) = req.tone_of_voice {
            persona.tone_of_voice = tov.trim().to_string();
        }
        if let Some(tpl) = req.default_template_id {
            persona.default_template_id = tpl;
        }
        if let Some(style) = req.style_config {
            persona.style_config = style;
        }
        if let Some(archived) = req.archived {
            persona.archived = archived;
        }
        persona.updated_at = now;

        let style_json = serde_json::to_string(&persona.style_config)?;
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.execute(
            "UPDATE personas SET name = ?1, topic_positioning = ?2, tone_of_voice = ?3,
             default_template_id = ?4, style_config_json = ?5, archived = ?6, updated_at = ?7
             WHERE id = ?8",
            params![
                persona.name,
                persona.topic_positioning,
                persona.tone_of_voice,
                persona.default_template_id.as_str(),
                style_json,
                persona.archived as i32,
                persona.updated_at.to_rfc3339(),
                persona.id,
            ],
        )?;
        Ok(persona)
    }

    // --- Proxy Endpoints (Encrypted at rest per ADR-0005) ---

    pub fn list_proxies(&self) -> Result<Vec<ProxyEndpoint>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT p.id, p.label, p.scheme, p.host, p.port, p.credentials_ciphertext,
                    p.has_credentials, p.created_at,
                    (SELECT ca.id FROM channel_accounts ca
                     WHERE ca.proxy_endpoint_id = p.id AND ca.status != 'archived' LIMIT 1)
             FROM proxy_endpoints p ORDER BY p.created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, u16>(4)?,
                row.get::<_, Option<Vec<u8>>>(5)?,
                row.get::<_, i32>(6)? != 0,
                row.get::<_, String>(7)?,
                row.get::<_, Option<String>>(8)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, label, scheme, host, port, cred_blob, has_creds, created_at, bound_acct) =
                row?;
            let username = match cred_blob {
                Some(blob) => {
                    let vault = self.require_vault()?;
                    let creds: ProxyCredentials = vault.decrypt_json(&blob)?;
                    creds.username
                }
                None => None,
            };
            out.push(ProxyEndpoint {
                id,
                label,
                scheme: ProxyScheme::from_str(&scheme)?,
                host,
                port,
                username,
                has_credentials: has_creds,
                bound_account_id: bound_acct,
                created_at: parse_dt(&created_at)?,
            });
        }
        Ok(out)
    }

    pub fn create_proxy(
        &self,
        req: CreateProxyRequest,
        now: DateTime<Utc>,
    ) -> Result<ProxyEndpoint, CoreError> {
        if req.label.trim().is_empty() || req.host.trim().is_empty() || req.port == 0 {
            return Err(CoreError::Validation(
                "proxy label, host, and non-zero port are required".to_string(),
            ));
        }

        let username = req.username.filter(|s| !s.is_empty());
        let password = req.password.filter(|s| !s.is_empty());
        let has_credentials = username.is_some() || password.is_some();
        let cred_blob = if has_credentials {
            let vault = self.require_vault()?;
            let creds = ProxyCredentials {
                username: username.clone(),
                password,
            };
            Some(vault.encrypt_json(&creds)?)
        } else {
            None
        };

        let id = Uuid::new_v4().to_string();
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.execute(
            "INSERT INTO proxy_endpoints
             (id, label, scheme, host, port, credentials_ciphertext, has_credentials, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                id,
                req.label.trim(),
                req.scheme.as_str(),
                req.host.trim(),
                req.port,
                cred_blob,
                has_credentials as i32,
                now.to_rfc3339(),
            ],
        )?;

        Ok(ProxyEndpoint {
            id,
            label: req.label.trim().to_string(),
            scheme: req.scheme,
            host: req.host.trim().to_string(),
            port: req.port,
            username,
            has_credentials,
            bound_account_id: None,
            created_at: now,
        })
    }

    pub fn get_proxy_with_credentials(
        &self,
        id: &str,
    ) -> Result<(ProxyEndpoint, Option<ProxyCredentials>), CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let row = conn
            .query_row(
                "SELECT p.id, p.label, p.scheme, p.host, p.port, p.credentials_ciphertext,
                        p.has_credentials, p.created_at,
                        (SELECT ca.id FROM channel_accounts ca
                         WHERE ca.proxy_endpoint_id = p.id AND ca.status != 'archived' LIMIT 1)
                 FROM proxy_endpoints p WHERE p.id = ?1",
                params![id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, u16>(4)?,
                        row.get::<_, Option<Vec<u8>>>(5)?,
                        row.get::<_, i32>(6)? != 0,
                        row.get::<_, String>(7)?,
                        row.get::<_, Option<String>>(8)?,
                    ))
                },
            )
            .optional()?
            .ok_or_else(|| CoreError::NotFound(format!("proxy endpoint '{id}' not found")))?;

        let (id, label, scheme, host, port, cred_blob, has_creds, created_at, bound_acct) = row;
        let creds = match cred_blob {
            Some(blob) => {
                let vault = self.require_vault()?;
                Some(vault.decrypt_json::<ProxyCredentials>(&blob)?)
            }
            None => None,
        };
        let endpoint = ProxyEndpoint {
            id,
            label,
            scheme: ProxyScheme::from_str(&scheme)?,
            host,
            port,
            username: creds.as_ref().and_then(|c| c.username.clone()),
            has_credentials: has_creds,
            bound_account_id: bound_acct,
            created_at: parse_dt(&created_at)?,
        };
        Ok((endpoint, creds))
    }

    pub fn delete_proxy(&self, id: &str) -> Result<(), CoreError> {
        let mut conn = self.conn.lock().expect("sqlite mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exists: Option<String> = tx
            .query_row(
                "SELECT id FROM proxy_endpoints WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .optional()?;
        if exists.is_none() {
            return Err(CoreError::NotFound(format!(
                "proxy endpoint '{id}' not found"
            )));
        }
        let bound: Option<String> = tx
            .query_row(
                "SELECT id FROM channel_accounts
                 WHERE proxy_endpoint_id = ?1 AND status != 'archived' LIMIT 1",
                params![id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(acct_id) = bound {
            return Err(CoreError::Conflict(format!(
                "proxy endpoint '{id}' is currently bound to active channel account '{acct_id}'"
            )));
        }
        tx.execute("DELETE FROM proxy_endpoints WHERE id = ?1", params![id])?;
        tx.commit()?;
        Ok(())
    }

    // --- Channel Accounts (Split Custody: Exclusive Proxy / dev_direct / External Profile ID) ---

    pub fn list_accounts(&self) -> Result<Vec<ChannelAccount>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, persona_id, platform, display_name, status, execution_backend,
                    external_profile_id, proxy_endpoint_id, is_dev_direct, quarantine_reason,
                    last_canary_at, last_canary_ok, last_canary_details, last_preflight_at,
                    last_preflight_status, last_preflight_report_json, created_at, updated_at,
                    binding_revision
             FROM channel_accounts ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], map_account_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r??);
        }
        Ok(out)
    }

    pub fn get_account(&self, id: &str) -> Result<ChannelAccount, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        get_account_row(&conn, id)
    }

    pub(crate) fn get_account_for_binding(
        &self,
        expected: &ChannelAccount,
    ) -> Result<ChannelAccount, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        get_bound_account_row(&conn, &expected.id, expected.binding_revision)
    }

    pub fn create_account(
        &self,
        req: CreateChannelAccountRequest,
        now: DateTime<Utc>,
    ) -> Result<ChannelAccount, CoreError> {
        if req.display_name.trim().is_empty() {
            return Err(CoreError::Validation(
                "channel account display_name is required".to_string(),
            ));
        }

        let backend = req.execution_backend;
        let external_profile_id = normalize_binding_id(req.external_profile_id);
        let mut proxy_id = normalize_binding_id(req.proxy_endpoint_id);
        let is_dev_direct = req.is_dev_direct;

        validate_split_custody(backend, external_profile_id.as_deref(), &mut proxy_id, is_dev_direct)?;

        let id = Uuid::new_v4().to_string();
        let now_str = now.to_rfc3339();
        let mut conn = self.conn.lock().expect("sqlite mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let persona_exists: Option<String> = tx
            .query_row(
                "SELECT id FROM personas WHERE id = ?1",
                params![req.persona_id],
                |r| r.get(0),
            )
            .optional()?;
        if persona_exists.is_none() {
            return Err(CoreError::NotFound(format!(
                "persona '{}' not found",
                req.persona_id
            )));
        }

        if let Some(ref pid) = proxy_id {
            let proxy_exists: Option<String> = tx
                .query_row(
                    "SELECT id FROM proxy_endpoints WHERE id = ?1",
                    params![pid],
                    |r| r.get(0),
                )
                .optional()?;
            if proxy_exists.is_none() {
                return Err(CoreError::NotFound(format!(
                    "proxy endpoint '{pid}' not found"
                )));
            }
            let conflict: Option<String> = tx
                .query_row(
                    "SELECT id FROM channel_accounts
                     WHERE proxy_endpoint_id = ?1 AND status != 'archived' LIMIT 1",
                    params![pid],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(other) = conflict {
                return Err(CoreError::Conflict(format!(
                    "proxy endpoint '{pid}' is already exclusively bound to channel account '{other}'"
                )));
            }
        }

        if is_dev_direct {
            let conflict: Option<String> = tx
                .query_row(
                    "SELECT id FROM channel_accounts
                     WHERE is_dev_direct = 1 AND status != 'archived' LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(other) = conflict {
                return Err(CoreError::Conflict(format!(
                    "only a single dev_direct channel account is permitted; already used by '{other}'"
                )));
            }
        }

        if let Some(ref ext_id) = external_profile_id {
            let conflict: Option<String> = tx
                .query_row(
                    "SELECT id FROM channel_accounts
                     WHERE execution_backend = ?1 AND external_profile_id = ?2
                       AND status != 'archived' LIMIT 1",
                    params![backend.as_str(), ext_id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(other) = conflict {
                return Err(CoreError::Conflict(format!(
                    "external_profile_id '{ext_id}' on {} is already bound to channel account '{other}'",
                    backend.as_str()
                )));
            }
        }

        let insert_res = tx.execute(
            "INSERT INTO channel_accounts
             (id, persona_id, platform, display_name, status, execution_backend,
              external_profile_id, proxy_endpoint_id, is_dev_direct, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                id,
                req.persona_id,
                req.platform.as_str(),
                req.display_name.trim(),
                ChannelAccountStatus::PendingAuth.as_str(),
                backend.as_str(),
                external_profile_id,
                proxy_id,
                is_dev_direct as i32,
                now_str,
                now_str,
            ],
        );

        match insert_res {
            Ok(_) => {}
            Err(rusqlite::Error::SqliteFailure(err, _))
                if err.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                return Err(CoreError::Conflict(
                    "exclusive proxy, external_profile_id, or single dev_direct constraint violated"
                        .to_string(),
                ));
            }
            Err(e) => return Err(CoreError::from(e)),
        }

        tx.commit()?;
        drop(conn);
        self.get_account(&id)
    }

    pub fn update_account(
        &self,
        id: &str,
        req: UpdateChannelAccountRequest,
        now: DateTime<Utc>,
    ) -> Result<ChannelAccount, CoreError> {
        let mut conn = self.conn.lock().expect("sqlite mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing = get_account_row(&tx, id)?;
        let display_name = match req.display_name {
            Some(name) => {
                let trimmed = name.trim().to_string();
                if trimmed.is_empty() {
                    return Err(CoreError::Validation(
                        "channel account display_name must not be empty".to_string(),
                    ));
                }
                trimmed
            }
            None => existing.display_name.clone(),
        };

        let persona_id = req.persona_id.unwrap_or_else(|| existing.persona_id.clone());
        let backend = req.execution_backend.unwrap_or(existing.execution_backend);

        let external_profile_id = match req.external_profile_id {
            Some(value) => normalize_binding_id(value),
            None if backend == existing.execution_backend && backend.is_external_antidetect() => {
                existing.external_profile_id.clone()
            }
            None => None,
        };

        let mut proxy_id = match req.proxy_endpoint_id {
            Some(value) => normalize_binding_id(value),
            None => existing.proxy_endpoint_id.clone(),
        };

        let is_dev_direct = req
            .is_dev_direct
            .unwrap_or(backend == ExecutionBackend::BuiltinBrowser && existing.is_dev_direct);

        validate_split_custody(
            backend,
            external_profile_id.as_deref(),
            &mut proxy_id,
            is_dev_direct,
        )?;

        let binding_changed = backend != existing.execution_backend
            || external_profile_id != existing.external_profile_id
            || proxy_id != existing.proxy_endpoint_id
            || is_dev_direct != existing.is_dev_direct;

        let persona_exists: Option<String> = tx
            .query_row(
                "SELECT id FROM personas WHERE id = ?1",
                params![persona_id],
                |r| r.get(0),
            )
            .optional()?;
        if persona_exists.is_none() {
            return Err(CoreError::NotFound(format!(
                "persona '{persona_id}' not found"
            )));
        }

        if let Some(ref pid) = proxy_id {
            let proxy_exists: Option<String> = tx
                .query_row(
                    "SELECT id FROM proxy_endpoints WHERE id = ?1",
                    params![pid],
                    |r| r.get(0),
                )
                .optional()?;
            if proxy_exists.is_none() {
                return Err(CoreError::NotFound(format!(
                    "proxy endpoint '{pid}' not found"
                )));
            }
            let conflict: Option<String> = tx
                .query_row(
                    "SELECT id FROM channel_accounts
                     WHERE proxy_endpoint_id = ?1 AND status != 'archived' AND id != ?2 LIMIT 1",
                    params![pid, id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(other) = conflict {
                return Err(CoreError::Conflict(format!(
                    "proxy endpoint '{pid}' is already exclusively bound to channel account '{other}'"
                )));
            }
        }

        if is_dev_direct {
            let conflict: Option<String> = tx
                .query_row(
                    "SELECT id FROM channel_accounts
                     WHERE is_dev_direct = 1 AND status != 'archived' AND id != ?1 LIMIT 1",
                    params![id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(other) = conflict {
                return Err(CoreError::Conflict(format!(
                    "only a single dev_direct channel account is permitted; already used by '{other}'"
                )));
            }
        }

        if let Some(ref ext_id) = external_profile_id {
            let conflict: Option<String> = tx
                .query_row(
                    "SELECT id FROM channel_accounts
                     WHERE execution_backend = ?1 AND external_profile_id = ?2
                       AND status != 'archived' AND id != ?3 LIMIT 1",
                    params![backend.as_str(), ext_id, id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(other) = conflict {
                return Err(CoreError::Conflict(format!(
                    "external_profile_id '{ext_id}' on {} is already bound to channel account '{other}'",
                    backend.as_str()
                )));
            }
        }

        let now_str = now.to_rfc3339();
        if binding_changed {
            invalidate_account_bindings(&tx, AccountBindingTarget::Account(id), &now_str)?;
        }
        let update_res = tx.execute(
            "UPDATE channel_accounts
             SET display_name = ?1, persona_id = ?2, execution_backend = ?3,
                 external_profile_id = ?4, proxy_endpoint_id = ?5, is_dev_direct = ?6, updated_at = ?7
             WHERE id = ?8",
            params![
                display_name,
                persona_id,
                backend.as_str(),
                external_profile_id,
                proxy_id,
                is_dev_direct as i32,
                now_str,
                id,
            ],
        );

        match update_res {
            Ok(_) => {}
            Err(rusqlite::Error::SqliteFailure(err, _))
                if err.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                return Err(CoreError::Conflict(
                    "exclusive proxy, external_profile_id, or single dev_direct constraint violated"
                        .to_string(),
                ));
            }
            Err(e) => return Err(CoreError::from(e)),
        }

        let updated = get_account_row(&tx, id)?;
        tx.commit()?;
        Ok(updated)
    }

    pub fn save_account_preflight(
        &self,
        account: &ChannelAccount,
        report: &EnvironmentPreflightReport,
    ) -> Result<(), CoreError> {
        let report_json = serde_json::to_string(report)?;
        let checked_at_str = report.checked_at.to_rfc3339();
        let history_id = Uuid::new_v4().to_string();

        let mut conn = self.conn.lock().expect("sqlite mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let affected = tx.execute(
            "UPDATE channel_accounts
             SET last_preflight_at = ?1,
                 last_preflight_status = ?2,
                 last_preflight_report_json = ?3,
                 last_egress_ip = ?4,
                 last_fingerprint_hash = ?5,
                 updated_at = ?1
             WHERE id = ?6 AND binding_revision = ?7",
            params![
                checked_at_str,
                report.status.as_str(),
                report_json,
                report.observed_egress_ip,
                report.fingerprint_hash,
                account.id,
                account.binding_revision,
            ],
        )?;
        if affected == 0 {
            return Err(account_binding_changed(&account.id));
        }
        tx.execute(
            "INSERT INTO preflight_history (id, account_id, status, report_json, checked_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                history_id,
                account.id,
                report.status.as_str(),
                report_json,
                checked_at_str,
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_sibling_preflight_snapshots(
        &self,
        exclude_account_id: &str,
    ) -> Result<Vec<SiblingPreflightSnapshot>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, display_name, execution_backend, is_dev_direct,
                    last_egress_ip, last_fingerprint_hash
             FROM channel_accounts
             WHERE id != ?1 AND status != 'archived'",
        )?;
        let rows = stmt.query_map(params![exclude_account_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i32>(3)? != 0,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
            ))
        })?;
        let mut out = Vec::new();
        for r in rows {
            let (id, display_name, backend_str, is_dev_direct, last_egress_ip, last_fp) = r?;
            out.push(SiblingPreflightSnapshot {
                account_id: id,
                display_name,
                execution_backend: ExecutionBackend::from_str(&backend_str)?,
                is_dev_direct,
                last_egress_ip,
                last_fingerprint_hash: last_fp,
            });
        }
        Ok(out)
    }

    pub fn get_account_storage_state(
        &self,
        account: &ChannelAccount,
    ) -> Result<Option<Value>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let blob: Option<Vec<u8>> = conn
            .query_row(
                "SELECT storage_state_ciphertext FROM channel_accounts
                 WHERE id = ?1 AND binding_revision = ?2",
                params![account.id, account.binding_revision],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| account_binding_changed(&account.id))?;
        drop(conn);
        blob.map(|bytes| self.require_vault()?.decrypt_json(&bytes))
            .transpose()
    }

    pub fn save_account_storage_state(
        &self,
        account: &ChannelAccount,
        storage_state: &Value,
        now: DateTime<Utc>,
    ) -> Result<(), CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        self.save_account_storage_state_on(&conn, account, storage_state, now)
    }

    fn save_account_storage_state_on(
        &self,
        conn: &Connection,
        account: &ChannelAccount,
        storage_state: &Value,
        now: DateTime<Utc>,
    ) -> Result<(), CoreError> {
        let vault = self.require_vault()?;
        let ciphertext = vault.encrypt_json(storage_state)?;
        let affected = conn.execute(
            "UPDATE channel_accounts SET storage_state_ciphertext = ?1, updated_at = ?2
             WHERE id = ?3 AND binding_revision = ?4",
            params![ciphertext, now.to_rfc3339(), account.id, account.binding_revision],
        )?;
        if affected == 0 {
            return Err(account_binding_changed(&account.id));
        }
        Ok(())
    }

    pub fn transition_account_status(
        &self,
        account: &ChannelAccount,
        next: ChannelAccountStatus,
        quarantine_reason: Option<String>,
        now: DateTime<Utc>,
    ) -> Result<ChannelAccount, CoreError> {
        let mut conn = self.conn.lock().expect("sqlite mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let updated = Self::transition_account_status_on(&tx, account, next, quarantine_reason, now)?;
        tx.commit()?;
        Ok(updated)
    }

    fn transition_account_status_on(
        conn: &Connection,
        account: &ChannelAccount,
        next: ChannelAccountStatus,
        quarantine_reason: Option<String>,
        now: DateTime<Utc>,
    ) -> Result<ChannelAccount, CoreError> {
        let current = get_account_row(conn, &account.id)?;
        if current.binding_revision != account.binding_revision {
            return Err(account_binding_changed(&account.id));
        }
        let validated = current.status.transition_to(next)?;
        conn.execute(
            "UPDATE channel_accounts SET status = ?1, quarantine_reason = ?2, updated_at = ?3
             WHERE id = ?4",
            params![
                validated.as_str(),
                quarantine_reason,
                now.to_rfc3339(),
                account.id,
            ],
        )?;
        get_account_row(conn, &account.id)
    }

    pub fn record_canary_result(
        &self,
        account: &ChannelAccount,
        ok: bool,
        details: &str,
        now: DateTime<Utc>,
    ) -> Result<ChannelAccount, CoreError> {
        let mut conn = self.conn.lock().expect("sqlite mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let affected = tx.execute(
            "UPDATE channel_accounts
             SET last_canary_at = ?1, last_canary_ok = ?2, last_canary_details = ?3, updated_at = ?4
             WHERE id = ?5 AND binding_revision = ?6",
            params![
                now.to_rfc3339(),
                ok as i32,
                details,
                now.to_rfc3339(),
                account.id,
                account.binding_revision,
            ],
        )?;
        if affected == 0 {
            return Err(account_binding_changed(&account.id));
        }
        let updated = get_account_row(&tx, &account.id)?;
        tx.commit()?;
        Ok(updated)
    }

    pub fn list_active_accounts_due_for_canary(
        &self,
        cutoff: DateTime<Utc>,
    ) -> Result<Vec<ChannelAccount>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, persona_id, platform, display_name, status, execution_backend,
                    external_profile_id, proxy_endpoint_id, is_dev_direct, quarantine_reason,
                    last_canary_at, last_canary_ok, last_canary_details, last_preflight_at,
                    last_preflight_status, last_preflight_report_json, created_at, updated_at,
                    binding_revision
             FROM channel_accounts
             WHERE status = 'active' AND (last_canary_at IS NULL OR last_canary_at <= ?1)
             ORDER BY COALESCE(last_canary_at, '') ASC",
        )?;
        let rows = stmt.query_map(params![cutoff.to_rfc3339()], map_account_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r??);
        }
        Ok(out)
    }

    // --- App Settings (AEAD encrypted API keys at rest) ---

    pub fn load_app_settings(
        &self,
    ) -> Result<(StoredAppSettings, StoredAppSettingsSecrets), CoreError> {
        let (settings, ciphertext) = {
            let conn = self.conn.lock().expect("sqlite mutex poisoned");
            read_app_settings(&conn)?
        };
        Ok((settings, self.decrypt_settings_secrets(ciphertext)?))
    }

    fn decrypt_settings_secrets(
        &self,
        ciphertext: Option<Vec<u8>>,
    ) -> Result<StoredAppSettingsSecrets, CoreError> {
        match ciphertext {
            Some(blob) => self.require_vault()?.decrypt_json(&blob),
            None => Ok(StoredAppSettingsSecrets::default()),
        }
    }

    pub fn save_app_settings(
        &self,
        settings: &StoredAppSettings,
        secrets: &StoredAppSettingsSecrets,
        now: DateTime<Utc>,
    ) -> Result<(), CoreError> {
        let mut conn = self.conn.lock().expect("sqlite mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (previous, _) = read_app_settings(&tx)?;
        self.write_app_settings(&tx, &previous, settings, secrets, now)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn update_app_settings(
        &self,
        now: DateTime<Utc>,
        apply: impl FnOnce(&mut StoredAppSettings, &mut StoredAppSettingsSecrets),
    ) -> Result<StoredAppSettings, CoreError> {
        let mut conn = self.conn.lock().expect("sqlite mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (previous, ciphertext) = read_app_settings(&tx)?;
        let mut settings = previous.clone();
        let mut secrets = self.decrypt_settings_secrets(ciphertext)?;
        apply(&mut settings, &mut secrets);
        self.write_app_settings(&tx, &previous, &settings, &secrets, now)?;
        tx.commit()?;
        Ok(settings)
    }

    fn write_app_settings(
        &self,
        tx: &rusqlite::Transaction<'_>,
        previous: &StoredAppSettings,
        settings: &StoredAppSettings,
        secrets: &StoredAppSettingsSecrets,
        now: DateTime<Utc>,
    ) -> Result<(), CoreError> {
        let now_str = now.to_rfc3339();
        for (backend, old_url, new_url, default_url) in [
            (
                ExecutionBackend::Adspower,
                &previous.adspower_api_url,
                &settings.adspower_api_url,
                DEFAULT_ADSPOWER_API_URL,
            ),
            (
                ExecutionBackend::Bitbrowser,
                &previous.bitbrowser_api_url,
                &settings.bitbrowser_api_url,
                DEFAULT_BITBROWSER_API_URL,
            ),
        ] {
            if browser_manager_identity(old_url, default_url)
                != browser_manager_identity(new_url, default_url)
            {
                invalidate_account_bindings(
                    tx,
                    AccountBindingTarget::Backend(backend),
                    &now_str,
                )?;
            }
        }
        let settings_json = serde_json::to_string(settings)?;
        let has_any_secret = secrets.simple_api_key.is_some()
            || secrets.canonical_api_key.is_some()
            || secrets.variant_api_key.is_some()
            || secrets.embedding_api_key.is_some()
            || secrets.image_api_key.is_some();
        let ciphertext = if has_any_secret {
            let vault = self.require_vault()?;
            Some(vault.encrypt_json(secrets)?)
        } else {
            None
        };

        tx.execute(
            "INSERT INTO app_settings (id, settings_json, api_keys_ciphertext, updated_at)
             VALUES (1, ?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET
               settings_json = excluded.settings_json,
               api_keys_ciphertext = excluded.api_keys_ciphertext,
               updated_at = excluded.updated_at",
            params![settings_json, ciphertext, now_str],
        )?;
        Ok(())
    }

    // --- Declarative Signed Adapter Packs & Rollback State Machine ---

    pub fn get_active_adapter_pack(&self) -> Result<AdapterPack, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let payload_json: Option<String> = conn
            .query_row(
                "SELECT payload_json FROM adapter_packs WHERE is_active = 1 LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        match payload_json {
            Some(raw) => serde_json::from_str(&raw).map_err(CoreError::from),
            None => Ok(crate::adapter_pack::bundled_baseline_pack()),
        }
    }

    pub fn get_adapter_pack_state(&self) -> Result<AdapterPackStateResponse, CoreError> {
        struct AdapterPackRow {
            version: String,
            platform: String,
            status: String,
            key_id: String,
            signature_verified: bool,
            activated_at: String,
            is_active: bool,
            is_known_good: bool,
        }

        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT version, platform, status, key_id, signature_verified, activated_at,
                    is_active, is_known_good
             FROM adapter_packs
             ORDER BY sort_seq DESC",
        )?;
        let rows: Vec<AdapterPackRow> = stmt
            .query_map([], |r| {
                Ok(AdapterPackRow {
                    version: r.get(0)?,
                    platform: r.get(1)?,
                    status: r.get(2)?,
                    key_id: r.get(3)?,
                    signature_verified: r.get::<_, i32>(4)? != 0,
                    activated_at: r.get(5)?,
                    is_active: r.get::<_, i32>(6)? != 0,
                    is_known_good: r.get::<_, i32>(7)? != 0,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);

        let consecutive: u32 = conn
            .query_row(
                "SELECT value FROM metadata WHERE key = ?1",
                params![ADAPTER_CONSECUTIVE_BROKEN_META_KEY],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let rollback_threshold: u32 = conn
            .query_row(
                "SELECT value FROM metadata WHERE key = ?1",
                params![ADAPTER_ROLLBACK_THRESHOLD_META_KEY],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .and_then(|s| s.parse().ok())
            .unwrap_or(DEFAULT_ROLLBACK_THRESHOLD);

        let mut active_row = None;
        let mut previous_known_good: Option<String> = None;
        let mut history = Vec::with_capacity(rows.len());

        for row in &rows {
            let status = AdapterPackStatus::from_str(&row.status)?;
            let activated_at = parse_dt(&row.activated_at)?;
            if row.is_active {
                active_row = Some((
                    row.version.clone(),
                    Platform::from_str(&row.platform)?,
                    status,
                    row.signature_verified,
                    activated_at,
                ));
            } else if row.is_known_good && previous_known_good.is_none() {
                previous_known_good = Some(row.version.clone());
            }
            history.push(AdapterPackHistoryItem {
                version: row.version.clone(),
                status,
                key_id: row.key_id.clone(),
                signature_verified: row.signature_verified,
                activated_at,
            });
        }

        let (active_version, platform, status, signature_verified, updated_at) = active_row
            .unwrap_or_else(|| {
                (
                    BUNDLED_BASELINE_VERSION.to_string(),
                    Platform::Xiaohongshu,
                    AdapterPackStatus::BundledBaseline,
                    true,
                    Utc::now(),
                )
            });

        Ok(AdapterPackStateResponse {
            platform,
            active_version,
            status,
            bundled_baseline_version: BUNDLED_BASELINE_VERSION.to_string(),
            previous_known_good_version: previous_known_good,
            consecutive_selector_broken: consecutive,
            rollback_threshold,
            signature_verified,
            updated_at,
            history,
        })
    }

    pub fn activate_adapter_pack(
        &self,
        envelope: &SignedAdapterPackEnvelope,
        now: DateTime<Utc>,
    ) -> Result<AdapterPackStateResponse, CoreError> {
        let now_str = now.to_rfc3339();
        let payload_json = serde_json::to_string(&envelope.payload)?;
        {
            let mut conn = self.conn.lock().expect("sqlite mutex poisoned");
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let next_seq: i64 = tx.query_row(
                "SELECT COALESCE(MAX(sort_seq), 0) + 1 FROM adapter_packs",
                [],
                |r| r.get(0),
            )?;
            tx.execute("UPDATE adapter_packs SET is_active = 0 WHERE is_active = 1", [])?;
            let status = if envelope.payload.version == BUNDLED_BASELINE_VERSION {
                AdapterPackStatus::BundledBaseline
            } else {
                AdapterPackStatus::Active
            };
            let is_known_good = if status == AdapterPackStatus::BundledBaseline {
                1
            } else {
                0
            };
            tx.execute(
                "INSERT INTO adapter_packs
                 (version, platform, status, key_id, signature_verified, payload_json,
                  signature_base64, activated_at, is_active, is_known_good, sort_seq)
                 VALUES (?1, ?2, ?3, ?4, 1, ?5, ?6, ?7, 1, ?8, ?9)
                 ON CONFLICT(version) DO UPDATE SET
                   status = excluded.status,
                   key_id = excluded.key_id,
                   signature_verified = 1,
                   payload_json = excluded.payload_json,
                   signature_base64 = excluded.signature_base64,
                   activated_at = excluded.activated_at,
                   is_active = 1,
                   sort_seq = excluded.sort_seq",
                params![
                    envelope.payload.version,
                    envelope.payload.platform.as_str(),
                    status.as_str(),
                    envelope.key_id,
                    payload_json,
                    envelope.signature_base64,
                    now_str,
                    is_known_good,
                    next_seq,
                ],
            )?;
            tx.execute(
                "INSERT INTO metadata (key, value) VALUES (?1, '0')
                 ON CONFLICT(key) DO UPDATE SET value = '0'",
                params![ADAPTER_CONSECUTIVE_BROKEN_META_KEY],
            )?;
            tx.commit()?;
        }
        self.get_adapter_pack_state()
    }

    /// Updates consecutive `selector_broken` tracking after a Canary Probe.
    /// Returns `Ok(Some((from_version, to_version)))` when auto-rollback triggers.
    pub fn record_adapter_pack_canary_outcome(
        &self,
        selector_broken: bool,
        now: DateTime<Utc>,
    ) -> Result<Option<(String, String)>, CoreError> {
        let now_str = now.to_rfc3339();
        let mut conn = self.conn.lock().expect("sqlite mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let active: Option<(String, String)> = tx
            .query_row(
                "SELECT version, status FROM adapter_packs WHERE is_active = 1 LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((active_version, active_status)) = active else {
            tx.commit()?;
            return Ok(None);
        };

        if !selector_broken {
            tx.execute(
                "INSERT INTO metadata (key, value) VALUES (?1, '0')
                 ON CONFLICT(key) DO UPDATE SET value = '0'",
                params![ADAPTER_CONSECUTIVE_BROKEN_META_KEY],
            )?;
            tx.execute(
                "UPDATE adapter_packs SET is_known_good = 1 WHERE version = ?1",
                params![active_version],
            )?;
            tx.commit()?;
            return Ok(None);
        }

        if active_status == AdapterPackStatus::BundledBaseline.as_str() {
            tx.commit()?;
            return Ok(None);
        }

        let current_count: u32 = tx
            .query_row(
                "SELECT value FROM metadata WHERE key = ?1",
                params![ADAPTER_CONSECUTIVE_BROKEN_META_KEY],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let threshold: u32 = tx
            .query_row(
                "SELECT value FROM metadata WHERE key = ?1",
                params![ADAPTER_ROLLBACK_THRESHOLD_META_KEY],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .and_then(|s| s.parse().ok())
            .unwrap_or(DEFAULT_ROLLBACK_THRESHOLD);

        let next_count = current_count + 1;
        if next_count < threshold {
            tx.execute(
                "INSERT INTO metadata (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![ADAPTER_CONSECUTIVE_BROKEN_META_KEY, next_count.to_string()],
            )?;
            tx.commit()?;
            return Ok(None);
        }

        let target_version = find_rollback_target_tx(&tx, &active_version)?;
        let Some(to_version) = target_version else {
            tx.commit()?;
            return Ok(None);
        };

        perform_rollback_tx(&tx, &active_version, &to_version, &now_str)?;
        tx.commit()?;
        Ok(Some((active_version, to_version)))
    }

    pub fn rollback_adapter_pack(
        &self,
        now: DateTime<Utc>,
    ) -> Result<(String, String, AdapterPackStateResponse), CoreError> {
        let now_str = now.to_rfc3339();
        let (from_version, to_version) = {
            let mut conn = self.conn.lock().expect("sqlite mutex poisoned");
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let active: Option<String> = tx
                .query_row(
                    "SELECT version FROM adapter_packs WHERE is_active = 1 LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .optional()?;
            let from_version = active.ok_or_else(|| {
                CoreError::NotFound("no active adapter pack found".to_string())
            })?;
            let to_version = find_rollback_target_tx(&tx, &from_version)?.ok_or_else(|| {
                CoreError::Validation(
                    "当前已在内置基线规则包，没有可回滚的更早可用版本".to_string(),
                )
            })?;
            perform_rollback_tx(&tx, &from_version, &to_version, &now_str)?;
            tx.commit()?;
            (from_version, to_version)
        };

        let state = self.get_adapter_pack_state()?;
        Ok((from_version, to_version, state))
    }

    // --- Briefs ---

    pub fn list_briefs(&self) -> Result<Vec<Brief>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, title, topic_instruction, reference_text, raw_image_paths_json,
                    target_account_ids_json, require_canonical_review, status,
                    canonical_asset_json, error_message, created_at, updated_at
             FROM briefs ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], map_brief_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r??);
        }
        Ok(out)
    }

    pub fn get_brief(&self, id: &str) -> Result<Brief, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.query_row(
            "SELECT id, title, topic_instruction, reference_text, raw_image_paths_json,
                    target_account_ids_json, require_canonical_review, status,
                    canonical_asset_json, error_message, created_at, updated_at
             FROM briefs WHERE id = ?1",
            params![id],
            map_brief_row,
        )
        .optional()?
        .transpose()?
        .ok_or_else(|| CoreError::NotFound(format!("brief '{id}' not found")))
    }

    pub fn create_brief(
        &self,
        req: CreateBriefRequest,
        now: DateTime<Utc>,
    ) -> Result<Brief, CoreError> {
        if req.title.trim().is_empty() || req.topic_instruction.trim().is_empty() {
            return Err(CoreError::Validation(
                "brief title and topic_instruction are required".to_string(),
            ));
        }
        if req.target_account_ids.is_empty() {
            return Err(CoreError::Validation(
                "brief must target at least one channel account".to_string(),
            ));
        }
        for account_id in &req.target_account_ids {
            let acct = self.get_account(account_id)?;
            if acct.status == ChannelAccountStatus::Archived {
                return Err(CoreError::Validation(format!(
                    "cannot target archived channel account '{account_id}'"
                )));
            }
        }

        let id = Uuid::new_v4().to_string();
        let now_str = now.to_rfc3339();
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.execute(
            "INSERT INTO briefs
             (id, title, topic_instruction, reference_text, raw_image_paths_json,
              target_account_ids_json, require_canonical_review, status, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                id,
                req.title.trim(),
                req.topic_instruction.trim(),
                req.reference_text,
                serde_json::to_string(&req.raw_image_paths)?,
                serde_json::to_string(&req.target_account_ids)?,
                req.require_canonical_review as i32,
                BriefStatus::Submitted.as_str(),
                now_str,
                now_str,
            ],
        )?;
        drop(conn);
        self.get_brief(&id)
    }

    pub fn update_brief_state(
        &self,
        brief_id: &str,
        next: BriefStatus,
        canonical_asset: Option<&CanonicalAsset>,
        error_message: Option<String>,
        now: DateTime<Utc>,
    ) -> Result<Brief, CoreError> {
        let current = self.get_brief(brief_id)?;
        let validated = current.status.transition_to(next)?;
        let canonical_json = match canonical_asset {
            Some(asset) => Some(serde_json::to_string(asset)?),
            None => current
                .canonical_asset
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?,
        };
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.execute(
            "UPDATE briefs SET status = ?1, canonical_asset_json = ?2,
             error_message = ?3, updated_at = ?4 WHERE id = ?5",
            params![
                validated.as_str(),
                canonical_json,
                error_message,
                now.to_rfc3339(),
                brief_id,
            ],
        )?;
        drop(conn);
        self.get_brief(brief_id)
    }

    // --- Account Variants & Platform Renditions ---

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_variant(
        &self,
        variant_id: &str,
        brief_id: &str,
        account_id: &str,
        status: VariantStatus,
        title: &str,
        body: &str,
        hashtags: &[String],
        template_id: TemplateId,
        cards: &[CardSpec],
        ai_disclosure_enabled: bool,
        retry_count: u32,
        compliance_report: Option<&ComplianceGateReport>,
        deduplication_report: Option<&DeduplicationGateReport>,
        embedding: Option<&TextEmbedding>,
        now: DateTime<Utc>,
    ) -> Result<AccountVariant, CoreError> {
        let now_str = now.to_rfc3339();
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.execute(
            "INSERT INTO account_variants
             (id, brief_id, account_id, status, title, body, hashtags_json, template_id,
              cards_json, ai_disclosure_enabled, retry_count, compliance_report_json,
              deduplication_report_json, embedding_json, embedding_space_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
             ON CONFLICT(id) DO UPDATE SET
               status = excluded.status,
               title = excluded.title,
               body = excluded.body,
               hashtags_json = excluded.hashtags_json,
               template_id = excluded.template_id,
               cards_json = excluded.cards_json,
               ai_disclosure_enabled = excluded.ai_disclosure_enabled,
               retry_count = excluded.retry_count,
               compliance_report_json = excluded.compliance_report_json,
               deduplication_report_json = excluded.deduplication_report_json,
               embedding_json = excluded.embedding_json,
               embedding_space_json = excluded.embedding_space_json,
               updated_at = excluded.updated_at",
            params![
                variant_id,
                brief_id,
                account_id,
                status.as_str(),
                title,
                body,
                serde_json::to_string(hashtags)?,
                template_id.as_str(),
                serde_json::to_string(cards)?,
                ai_disclosure_enabled as i32,
                retry_count,
                compliance_report.map(serde_json::to_string).transpose()?,
                deduplication_report.map(serde_json::to_string).transpose()?,
                embedding
                    .map(|embedding| serde_json::to_string(&embedding.vector))
                    .transpose()?,
                embedding
                    .map(|embedding| serde_json::to_string(&embedding.space))
                    .transpose()?,
                now_str,
                now_str,
            ],
        )?;
        drop(conn);
        self.get_variant(variant_id)
    }

    pub fn transition_variant_status(
        &self,
        variant_id: &str,
        next: VariantStatus,
        now: DateTime<Utc>,
    ) -> Result<AccountVariant, CoreError> {
        let current = self.get_variant(variant_id)?;
        let validated = current.status.transition_to(next)?;
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.execute(
            "UPDATE account_variants SET status = ?1, updated_at = ?2 WHERE id = ?3",
            params![validated.as_str(), now.to_rfc3339(), variant_id],
        )?;
        drop(conn);
        self.get_variant(variant_id)
    }

    pub fn save_rendition(
        &self,
        rendition: &PlatformRendition,
    ) -> Result<PlatformRendition, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.execute(
            "INSERT INTO platform_renditions
             (id, variant_id, version, platform, template_id, ai_disclosure_enabled,
              rendered_files_json, image_phashes_json, output_dir, safe_zone_ok,
              overflow_detected, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                rendition.id,
                rendition.variant_id,
                rendition.version,
                rendition.platform.as_str(),
                rendition.template_id.as_str(),
                rendition.ai_disclosure_enabled as i32,
                serde_json::to_string(&rendition.rendered_files)?,
                serde_json::to_string(&rendition.image_phashes)?,
                rendition.output_dir,
                rendition.safe_zone_ok as i32,
                rendition.overflow_detected as i32,
                rendition.created_at.to_rfc3339(),
            ],
        )?;
        Ok(rendition.clone())
    }

    pub fn get_rendition(&self, id: &str) -> Result<PlatformRendition, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.query_row(
            "SELECT id, variant_id, version, platform, template_id, ai_disclosure_enabled,
                    rendered_files_json, image_phashes_json, output_dir, safe_zone_ok,
                    overflow_detected, created_at
             FROM platform_renditions WHERE id = ?1",
            params![id],
            map_rendition_row,
        )
        .optional()?
        .transpose()?
        .ok_or_else(|| CoreError::NotFound(format!("platform rendition '{id}' not found")))
    }

    pub fn latest_rendition_for_variant(
        &self,
        variant_id: &str,
    ) -> Result<Option<PlatformRendition>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.query_row(
            "SELECT id, variant_id, version, platform, template_id, ai_disclosure_enabled,
                    rendered_files_json, image_phashes_json, output_dir, safe_zone_ok,
                    overflow_detected, created_at
             FROM platform_renditions WHERE variant_id = ?1
             ORDER BY version DESC LIMIT 1",
            params![variant_id],
            map_rendition_row,
        )
        .optional()?
        .transpose()
    }

    pub fn get_variant(&self, id: &str) -> Result<AccountVariant, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut variant = conn
            .query_row(
                "SELECT v.id, v.brief_id, v.account_id, ca.display_name, p.name, v.status,
                        v.title, v.body, v.hashtags_json, v.template_id, v.cards_json,
                        v.ai_disclosure_enabled, v.retry_count, v.compliance_report_json,
                        v.deduplication_report_json, v.embedding_json, v.created_at, v.updated_at
                 FROM account_variants v
                 LEFT JOIN channel_accounts ca ON ca.id = v.account_id
                 LEFT JOIN personas p ON p.id = ca.persona_id
                 WHERE v.id = ?1",
                params![id],
                map_variant_row,
            )
            .optional()?
            .transpose()?
            .ok_or_else(|| CoreError::NotFound(format!("account variant '{id}' not found")))?;
        drop(conn);

        if let Some(rendition) = self.latest_rendition_for_variant(&variant.id)? {
            variant.image_urls = rendition.image_urls.clone();
            variant.rendition = Some(rendition);
        }
        Ok(variant)
    }

    pub fn list_variants_for_brief(&self, brief_id: &str) -> Result<Vec<AccountVariant>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT v.id, v.brief_id, v.account_id, ca.display_name, p.name, v.status,
                    v.title, v.body, v.hashtags_json, v.template_id, v.cards_json,
                    v.ai_disclosure_enabled, v.retry_count, v.compliance_report_json,
                    v.deduplication_report_json, v.embedding_json, v.created_at, v.updated_at
             FROM account_variants v
             LEFT JOIN channel_accounts ca ON ca.id = v.account_id
             LEFT JOIN personas p ON p.id = ca.persona_id
             WHERE v.brief_id = ?1 ORDER BY v.created_at ASC",
        )?;
        let rows = stmt.query_map(params![brief_id], map_variant_row)?;
        let mut variants = Vec::new();
        for r in rows {
            variants.push(r??);
        }
        drop(stmt);
        drop(conn);

        for variant in &mut variants {
            if let Some(rendition) = self.latest_rendition_for_variant(&variant.id)? {
                variant.image_urls = rendition.image_urls.clone();
                variant.rendition = Some(rendition);
            }
        }
        Ok(variants)
    }

    pub fn list_review_queue(&self) -> Result<Vec<AccountVariant>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT v.id, v.brief_id, v.account_id, ca.display_name, p.name, v.status,
                    v.title, v.body, v.hashtags_json, v.template_id, v.cards_json,
                    v.ai_disclosure_enabled, v.retry_count, v.compliance_report_json,
                    v.deduplication_report_json, v.embedding_json, v.created_at, v.updated_at
             FROM account_variants v
             LEFT JOIN channel_accounts ca ON ca.id = v.account_id
             LEFT JOIN personas p ON p.id = ca.persona_id
             WHERE v.status = 'human_review_pending' ORDER BY v.updated_at DESC",
        )?;
        let rows = stmt.query_map([], map_variant_row)?;
        let mut variants = Vec::new();
        for r in rows {
            variants.push(r??);
        }
        drop(stmt);
        drop(conn);

        for variant in &mut variants {
            if let Some(rendition) = self.latest_rendition_for_variant(&variant.id)? {
                variant.image_urls = rendition.image_urls.clone();
                variant.rendition = Some(rendition);
            }
        }
        Ok(variants)
    }

    pub fn list_sibling_dedup_refs(
        &self,
        brief_id: &str,
        exclude_variant_id: &str,
    ) -> Result<Vec<DedupReference>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT v.id, v.title, v.body, v.hashtags_json, v.cards_json,
                    v.embedding_json, v.embedding_space_json,
                    (SELECT image_phashes_json FROM platform_renditions
                     WHERE variant_id = v.id ORDER BY version DESC LIMIT 1)
             FROM account_variants v
             WHERE v.brief_id = ?1 AND v.id != ?2
               AND (v.embedding_json IS NOT NULL OR v.status IN ('human_review_pending', 'approved', 'rejected'))
             ORDER BY v.created_at ASC",
        )?;
        let rows = stmt.query_map(params![brief_id, exclude_variant_id], |row| {
            map_dedup_reference(row, "sibling")
        })?;
        rows.map(|row| row?).collect()
    }

    pub fn list_account_history_dedup_refs(
        &self,
        account_id: &str,
        since: DateTime<Utc>,
        exclude_variant_id: Option<&str>,
    ) -> Result<Vec<DedupReference>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT d.id, v.title, v.body, v.hashtags_json, v.cards_json,
                    v.embedding_json, v.embedding_space_json, r.image_phashes_json
             FROM draft_deliveries d
             JOIN account_variants v ON v.id = d.variant_id
             JOIN platform_renditions r ON r.id = d.rendition_id
             WHERE d.account_id = ?1
               AND d.status = 'delivered'
               AND d.delivered_at IS NOT NULL
               AND d.delivered_at >= ?2
               AND (?3 IS NULL OR v.id != ?3)",
        )?;
        let rows = stmt.query_map(
            params![account_id, since.to_rfc3339(), exclude_variant_id],
            |row| map_dedup_reference(row, "history"),
        )?;
        rows.map(|row| row?).collect()
    }

    // --- Draft Deliveries & Transactional Leases (ADR-0001 / ADR-0003 / Spike 2) ---

    pub fn create_delivery(
        &self,
        account_id: &str,
        variant_id: &str,
        rendition_id: &str,
        idempotency_key: &str,
        scheduled_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<DraftDelivery, CoreError> {
        let id = Uuid::new_v4().to_string();
        let now_str = now.to_rfc3339();
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let res = conn.execute(
            "INSERT INTO draft_deliveries
             (id, account_id, variant_id, rendition_id, idempotency_key, status,
              attempt_count, reconcile_attempts, scheduled_at, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, 0, ?7, ?8, ?9)",
            params![
                id,
                account_id,
                variant_id,
                rendition_id,
                idempotency_key,
                DraftDeliveryStatus::Scheduled.as_str(),
                scheduled_at.to_rfc3339(),
                now_str,
                now_str,
            ],
        );
        match res {
            Ok(_) => {}
            Err(rusqlite::Error::SqliteFailure(err, _))
                if err.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                return Err(CoreError::Conflict(format!(
                    "draft delivery already exists for idempotency_key '{idempotency_key}'"
                )));
            }
            Err(e) => return Err(CoreError::from(e)),
        }
        drop(conn);
        self.get_delivery(&id)
    }

    pub fn get_delivery(&self, id: &str) -> Result<DraftDelivery, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        get_delivery_row(&conn, id)
    }

    pub fn list_deliveries(&self) -> Result<Vec<DraftDelivery>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT d.id, d.account_id, ca.display_name, d.variant_id, d.rendition_id,
                    d.idempotency_key, d.status, d.remote_draft_id, d.attempt_count,
                    d.reconcile_attempts, d.last_error, d.scheduled_at, d.delivered_at,
                    d.created_at, d.updated_at
             FROM draft_deliveries d
             LEFT JOIN channel_accounts ca ON ca.id = d.account_id
             ORDER BY d.created_at DESC",
        )?;
        let rows = stmt.query_map([], map_delivery_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r??);
        }
        Ok(out)
    }

    pub fn list_ambiguous_deliveries_for_active_accounts(&self) -> Result<Vec<DraftDelivery>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT d.id, d.account_id, ca.display_name, d.variant_id, d.rendition_id,
                    d.idempotency_key, d.status, d.remote_draft_id, d.attempt_count,
                    d.reconcile_attempts, d.last_error, d.scheduled_at, d.delivered_at,
                    d.created_at, d.updated_at
             FROM draft_deliveries d
             JOIN channel_accounts ca ON ca.id = d.account_id
             WHERE d.status = 'ambiguous' AND ca.status = 'active'
             ORDER BY d.updated_at ASC",
        )?;
        let rows = stmt.query_map([], map_delivery_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r??);
        }
        Ok(out)
    }

    /// Crash recovery (Spike 2): converts any interrupted `submitting` job into
    /// `ambiguous` so remote reconciliation is mandatory before retry, and
    /// releases interrupted pre-submit (`leased` / `uploading`) jobs back to `scheduled`.
    pub fn recover_interrupted_deliveries(
        &self,
        now: DateTime<Utc>,
        force_all_in_flight: bool,
    ) -> Result<Vec<(String, String, DraftDeliveryStatus, DraftDeliveryStatus)>, CoreError> {
        let mut conn = self.conn.lock().expect("sqlite mutex poisoned");
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let now_str = now.to_rfc3339();

        let query = if force_all_in_flight {
            "SELECT id, account_id, status FROM draft_deliveries
             WHERE status IN ('leased', 'uploading', 'submitting')"
        } else {
            "SELECT id, account_id, status FROM draft_deliveries
             WHERE status IN ('leased', 'uploading', 'submitting')
               AND (lease_expires_at IS NULL OR lease_expires_at <= ?1)"
        };

        let candidates: Vec<(String, String, DraftDeliveryStatus)> = {
            let mut stmt = tx.prepare(query)?;
            let mapped = if force_all_in_flight {
                stmt.query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?
            } else {
                stmt.query_map(params![now_str], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?
            };
            let mut out = Vec::with_capacity(mapped.len());
            for (id, acct, st) in mapped {
                out.push((id, acct, DraftDeliveryStatus::from_str(&st)?));
            }
            out
        };

        let mut recovered = Vec::new();
        for (id, acct_id, old_status) in candidates {
            let next_status = match old_status {
                DraftDeliveryStatus::Submitting => DraftDeliveryStatus::Ambiguous,
                DraftDeliveryStatus::Leased | DraftDeliveryStatus::Uploading => {
                    DraftDeliveryStatus::Scheduled
                }
                _ => continue,
            };
            let validated = old_status.transition_to(next_status)?;
            let reason = match validated {
                DraftDeliveryStatus::Ambiguous => {
                    "process crashed or lease expired during submit; reconciliation required"
                }
                _ => "pre-submit lease recovered to scheduled after restart/expiry",
            };
            tx.execute(
                "UPDATE draft_deliveries
                 SET status = ?1, lease_owner = NULL, lease_expires_at = NULL,
                     last_error = COALESCE(last_error, ?2), updated_at = ?3
                 WHERE id = ?4",
                params![validated.as_str(), reason, now_str, id],
            )?;
            recovered.push((id, acct_id, old_status, validated));
        }

        tx.commit()?;
        Ok(recovered)
    }

    pub fn acquire_due_delivery_leases(
        &self,
        now: DateTime<Utc>,
        lease_owner: &str,
        lease_duration_secs: i64,
        max_global_concurrency: usize,
        per_account_hourly_cap: usize,
    ) -> Result<Vec<DraftDelivery>, CoreError> {
        Ok(self
            .acquire_due_delivery_leases_fenced(
                now,
                lease_owner,
                lease_duration_secs,
                max_global_concurrency,
                per_account_hourly_cap,
            )?
            .into_iter()
            .map(|leased| leased.delivery)
            .collect())
    }

    pub fn acquire_due_delivery_leases_fenced(
        &self,
        now: DateTime<Utc>,
        lease_owner: &str,
        lease_duration_secs: i64,
        max_global_concurrency: usize,
        per_account_hourly_cap: usize,
    ) -> Result<Vec<LeasedDelivery>, CoreError> {
        self.acquire_due_delivery_leases_with_clock(
            || now,
            lease_owner,
            lease_duration_secs,
            max_global_concurrency,
            per_account_hourly_cap,
        )
    }

    pub(crate) fn acquire_due_delivery_leases_with_clock(
        &self,
        now: impl FnOnce() -> DateTime<Utc>,
        lease_owner: &str,
        lease_duration_secs: i64,
        max_global_concurrency: usize,
        per_account_hourly_cap: usize,
    ) -> Result<Vec<LeasedDelivery>, CoreError> {
        let mut conn = self.conn.lock().expect("sqlite mutex poisoned");
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let now = now();
        let now_str = now.to_rfc3339();
        let lease_expires_at = Duration::try_seconds(lease_duration_secs)
            .and_then(|duration| now.checked_add_signed(duration))
            .ok_or_else(|| {
                CoreError::Config("LEASE_DURATION_SECS is outside the datetime range".to_string())
            })?;
        let lease_expires = lease_expires_at.to_rfc3339();
        let one_hour_ago = (now - Duration::hours(1)).to_rfc3339();

        let active_global: i64 = tx.query_row(
            "SELECT COUNT(*) FROM draft_deliveries
             WHERE status IN ('leased', 'uploading', 'submitting')",
            [],
            |r| r.get(0),
        )?;

        let remaining_slots = max_global_concurrency.saturating_sub(active_global as usize);
        if remaining_slots == 0 {
            tx.commit()?;
            return Ok(Vec::new());
        }

        let candidates: Vec<(String, String, String, bool)> = {
            let mut stmt = tx.prepare(
                "SELECT d.id, d.account_id, d.idempotency_key, ca.last_preflight_status IS 'fail'
                 FROM draft_deliveries d
                 JOIN channel_accounts ca ON ca.id = d.account_id
                 WHERE d.status = 'scheduled'
                   AND ca.status = 'active'
                   AND d.scheduled_at <= ?1
                   AND (ca.last_preflight_status IS NOT 'fail' OR d.last_error IS NOT ?2)
                 ORDER BY d.scheduled_at ASC, d.created_at ASC",
            )?;
            let rows = stmt
                .query_map(params![now_str, DELIVERY_PREFLIGHT_FAILED], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };

        let mut acquired: Vec<(String, String)> = Vec::new();
        for (delivery_id, account_id, idempotency_key, preflight_failed) in candidates {
            if preflight_failed {
                tx.execute(
                    "UPDATE draft_deliveries SET last_error = ?1, updated_at = ?2 WHERE id = ?3",
                    params![DELIVERY_PREFLIGHT_FAILED, now_str, delivery_id],
                )?;
                Self::insert_audit_event(
                    &tx,
                    &AuditEvent {
                        id: Uuid::new_v4().to_string(),
                        event_type: "delivery_blocked_by_preflight".to_string(),
                        entity_type: "draft_delivery".to_string(),
                        entity_id: delivery_id,
                        account_id: Some(account_id),
                        severity: "error".to_string(),
                        message: DELIVERY_PREFLIGHT_FAILED.to_string(),
                        payload: json!({ "idempotency_key": idempotency_key }),
                        created_at: now,
                    },
                )?;
                continue;
            }
            if acquired.len() >= remaining_slots {
                break;
            }

            let in_flight_for_account: i64 = tx.query_row(
                "SELECT COUNT(*) FROM draft_deliveries
                 WHERE account_id = ?1
                   AND status IN ('leased', 'uploading', 'submitting', 'ambiguous')",
                params![account_id],
                |r| r.get(0),
            )?;
            if in_flight_for_account > 0 {
                continue;
            }

            let recent_delivered: i64 = tx.query_row(
                "SELECT COUNT(*) FROM draft_deliveries
                 WHERE account_id = ?1
                   AND status = 'delivered'
                   AND delivered_at IS NOT NULL
                   AND delivered_at >= ?2",
                params![account_id, one_hour_ago],
                |r| r.get(0),
            )?;
            if (recent_delivered as usize) >= per_account_hourly_cap {
                continue;
            }

            let lease_token = format!("{lease_owner}:{}", Uuid::new_v4());
            let updated = tx.execute(
                "UPDATE draft_deliveries
                 SET status = 'leased', lease_owner = ?1, lease_expires_at = ?2, updated_at = ?3
                 WHERE id = ?4 AND status = 'scheduled'",
                params![lease_token, lease_expires, now_str, delivery_id],
            )?;
            if updated == 1 {
                acquired.push((delivery_id, lease_token));
            }
        }

        tx.commit()?;
        drop(conn);

        let mut out = Vec::with_capacity(acquired.len());
        for (id, lease_token) in acquired {
            out.push(LeasedDelivery {
                delivery: self.get_delivery(&id)?,
                lease_token,
                lease_expires_at,
            });
        }
        Ok(out)
    }

    pub(crate) fn ensure_delivery_reconciliation_current(
        &self,
        delivery: &DraftDelivery,
        account: &ChannelAccount,
    ) -> Result<(), CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        require_current_reconciliation(&conn, delivery, account)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn transition_delivery_for_reconciliation(
        &self,
        reconciliation: DeliveryReconciliation<'_>,
        next: DraftDeliveryStatus,
        remote_draft_id: Option<String>,
        increment_reconcile: bool,
        last_error: Option<String>,
        new_scheduled_at: Option<DateTime<Utc>>,
        now: DateTime<Utc>,
    ) -> Result<DraftDelivery, CoreError> {
        self.transition_delivery_guarded(
            &reconciliation.delivery.id,
            next,
            remote_draft_id,
            false,
            increment_reconcile,
            last_error,
            new_scheduled_at,
            true,
            DeliveryTransitionGuard::Reconciliation(reconciliation),
            || Ok(now),
        )
    }

    pub(crate) fn quarantine_account_for_reconciliation(
        &self,
        reconciliation: DeliveryReconciliation<'_>,
        reason: String,
        now: DateTime<Utc>,
    ) -> Result<DraftDelivery, CoreError> {
        let mut conn = self.conn.lock().expect("sqlite mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_current_reconciliation(&tx, reconciliation.delivery, reconciliation.account)?;
        Self::transition_account_status_on(
            &tx,
            reconciliation.account,
            ChannelAccountStatus::Quarantined,
            Some(reason),
            now,
        )?;
        self.save_reconciliation_storage_state(&tx, reconciliation, now)?;
        let delivery = get_delivery_row(&tx, &reconciliation.delivery.id)?;
        tx.commit()?;
        Ok(delivery)
    }

    fn save_reconciliation_storage_state(
        &self,
        conn: &Connection,
        reconciliation: DeliveryReconciliation<'_>,
        now: DateTime<Utc>,
    ) -> Result<(), CoreError> {
        if reconciliation.account.execution_backend == ExecutionBackend::BuiltinBrowser {
            if let Some(state) = reconciliation.updated_storage_state {
                self.save_account_storage_state_on(conn, reconciliation.account, state, now)?;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn transition_delivery(
        &self,
        delivery_id: &str,
        next: DraftDeliveryStatus,
        remote_draft_id: Option<String>,
        increment_attempt: bool,
        increment_reconcile: bool,
        last_error: Option<String>,
        new_scheduled_at: Option<DateTime<Utc>>,
        clear_lease: bool,
        now: DateTime<Utc>,
    ) -> Result<DraftDelivery, CoreError> {
        self.transition_delivery_fenced(
            delivery_id,
            next,
            remote_draft_id,
            increment_attempt,
            increment_reconcile,
            last_error,
            new_scheduled_at,
            clear_lease,
            None,
            now,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn transition_delivery_fenced(
        &self,
        delivery_id: &str,
        next: DraftDeliveryStatus,
        remote_draft_id: Option<String>,
        increment_attempt: bool,
        increment_reconcile: bool,
        last_error: Option<String>,
        new_scheduled_at: Option<DateTime<Utc>>,
        clear_lease: bool,
        expected_lease_owner: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<DraftDelivery, CoreError> {
        self.transition_delivery_guarded(
            delivery_id,
            next,
            remote_draft_id,
            increment_attempt,
            increment_reconcile,
            last_error,
            new_scheduled_at,
            clear_lease,
            expected_lease_owner
                .map_or(DeliveryTransitionGuard::Unfenced, DeliveryTransitionGuard::Lease),
            || Ok(now),
        )
    }

    pub(crate) fn transition_delivery_to_submitting(
        &self,
        lease: &LeasedDelivery,
        binding_revision: i64,
        preflight_validity: Option<Duration>,
        now: impl FnOnce() -> Result<DateTime<Utc>, CoreError>,
    ) -> Result<DraftDelivery, CoreError> {
        self.transition_delivery_guarded(
            &lease.delivery.id,
            DraftDeliveryStatus::Submitting,
            None,
            true,
            false,
            None,
            None,
            false,
            DeliveryTransitionGuard::Submit {
                lease,
                binding_revision,
                preflight_validity,
            },
            now,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn transition_delivery_guarded(
        &self,
        delivery_id: &str,
        next: DraftDeliveryStatus,
        remote_draft_id: Option<String>,
        increment_attempt: bool,
        increment_reconcile: bool,
        last_error: Option<String>,
        new_scheduled_at: Option<DateTime<Utc>>,
        clear_lease: bool,
        guard: DeliveryTransitionGuard<'_>,
        now: impl FnOnce() -> Result<DateTime<Utc>, CoreError>,
    ) -> Result<DraftDelivery, CoreError> {
        let mut conn = self.conn.lock().expect("sqlite mutex poisoned");
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let now = now()?;
        let expected_lease_owner = match guard {
            DeliveryTransitionGuard::Unfenced => None,
            DeliveryTransitionGuard::Lease(owner) => Some(owner),
            DeliveryTransitionGuard::Submit {
                lease,
                binding_revision,
                preflight_validity,
            } => {
                let account =
                    get_bound_account_row(&tx, &lease.delivery.account_id, binding_revision)?;
                if account.status != ChannelAccountStatus::Active {
                    return Err(CoreError::Conflict(format!(
                        "账号「{}」未处于活跃状态，已暂停草稿交付",
                        account.display_name
                    )));
                }
                require_ready_preflight(&account, now, preflight_validity)?;
                Some(lease.lease_token.as_str())
            }
            DeliveryTransitionGuard::Reconciliation(reconciliation) => {
                require_current_reconciliation(&tx, reconciliation.delivery, reconciliation.account)?;
                None
            }
        };

        let row = tx
            .query_row(
                "SELECT status, remote_draft_id, attempt_count, reconcile_attempts,
                        scheduled_at, delivered_at, lease_owner
                 FROM draft_deliveries
                 WHERE id = ?1",
                params![delivery_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, u32>(2)?,
                        r.get::<_, u32>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, Option<String>>(5)?,
                        r.get::<_, Option<String>>(6)?,
                    ))
                },
            )
            .optional()?
            .ok_or_else(|| CoreError::NotFound(format!("draft delivery '{delivery_id}' not found")))?;

        let (
            current_status_str,
            current_remote_id,
            current_attempt_count,
            current_reconcile_attempts,
            current_scheduled_at,
            current_delivered_at,
            current_lease_owner,
        ) = row;

        let current_status = DraftDeliveryStatus::from_str(&current_status_str)?;
        if let Some(expected_owner) = expected_lease_owner {
            if current_lease_owner.as_deref() != Some(expected_owner) {
                return Err(CoreError::Conflict(format!(
                    "stale lease fencing token for delivery '{delivery_id}' (expected '{expected_owner}', actual {:?})",
                    current_lease_owner
                )));
            }
        }
        let validated = current_status.transition_to(next)?;

        let attempt_count = if increment_attempt {
            current_attempt_count + 1
        } else {
            current_attempt_count
        };
        let reconcile_attempts = if increment_reconcile {
            current_reconcile_attempts + 1
        } else {
            current_reconcile_attempts
        };
        let scheduled_at_str = new_scheduled_at
            .map(|dt| dt.to_rfc3339())
            .unwrap_or(current_scheduled_at);
        let delivered_at = if validated == DraftDeliveryStatus::Delivered {
            Some(now.to_rfc3339())
        } else {
            current_delivered_at
        };
        let final_remote_id = remote_draft_id.or(current_remote_id);
        let now_str = now.to_rfc3339();

        let updated_rows = match (clear_lease, expected_lease_owner) {
            (true, Some(expected_owner)) => tx.execute(
                "UPDATE draft_deliveries
                 SET status = ?1, remote_draft_id = ?2, attempt_count = ?3,
                     reconcile_attempts = ?4, last_error = ?5, scheduled_at = ?6,
                     delivered_at = ?7, lease_owner = NULL, lease_expires_at = NULL,
                     updated_at = ?8
                 WHERE id = ?9 AND status = ?10 AND lease_owner = ?11",
                params![
                    validated.as_str(),
                    final_remote_id,
                    attempt_count,
                    reconcile_attempts,
                    last_error,
                    scheduled_at_str,
                    delivered_at,
                    now_str,
                    delivery_id,
                    current_status.as_str(),
                    expected_owner,
                ],
            )?,
            (false, Some(expected_owner)) => tx.execute(
                "UPDATE draft_deliveries
                 SET status = ?1, remote_draft_id = ?2, attempt_count = ?3,
                     reconcile_attempts = ?4, last_error = ?5, scheduled_at = ?6,
                     delivered_at = ?7, updated_at = ?8
                 WHERE id = ?9 AND status = ?10 AND lease_owner = ?11",
                params![
                    validated.as_str(),
                    final_remote_id,
                    attempt_count,
                    reconcile_attempts,
                    last_error,
                    scheduled_at_str,
                    delivered_at,
                    now_str,
                    delivery_id,
                    current_status.as_str(),
                    expected_owner,
                ],
            )?,
            (true, None) => tx.execute(
                "UPDATE draft_deliveries
                 SET status = ?1, remote_draft_id = ?2, attempt_count = ?3,
                     reconcile_attempts = ?4, last_error = ?5, scheduled_at = ?6,
                     delivered_at = ?7, lease_owner = NULL, lease_expires_at = NULL,
                     updated_at = ?8
                 WHERE id = ?9 AND status = ?10",
                params![
                    validated.as_str(),
                    final_remote_id,
                    attempt_count,
                    reconcile_attempts,
                    last_error,
                    scheduled_at_str,
                    delivered_at,
                    now_str,
                    delivery_id,
                    current_status.as_str(),
                ],
            )?,
            (false, None) => tx.execute(
                "UPDATE draft_deliveries
                 SET status = ?1, remote_draft_id = ?2, attempt_count = ?3,
                     reconcile_attempts = ?4, last_error = ?5, scheduled_at = ?6,
                     delivered_at = ?7, updated_at = ?8
                 WHERE id = ?9 AND status = ?10",
                params![
                    validated.as_str(),
                    final_remote_id,
                    attempt_count,
                    reconcile_attempts,
                    last_error,
                    scheduled_at_str,
                    delivered_at,
                    now_str,
                    delivery_id,
                    current_status.as_str(),
                ],
            )?,
        };

        if updated_rows != 1 {
            return Err(CoreError::Conflict(format!(
                "concurrent delivery state transition detected for '{delivery_id}'"
            )));
        }

        if let DeliveryTransitionGuard::Reconciliation(reconciliation) = guard {
            self.save_reconciliation_storage_state(&tx, reconciliation, now)?;
        }
        let updated = get_delivery_row(&tx, delivery_id)?;
        tx.commit()?;
        Ok(updated)
    }

    // --- Audit Events ---

    #[allow(clippy::too_many_arguments)]
    pub fn record_audit_event(
        &self,
        event_type: &str,
        entity_type: &str,
        entity_id: &str,
        account_id: Option<&str>,
        severity: &str,
        message: &str,
        payload: Value,
        now: DateTime<Utc>,
    ) -> Result<AuditEvent, CoreError> {
        let event = AuditEvent {
            id: Uuid::new_v4().to_string(),
            event_type: event_type.to_string(),
            entity_type: entity_type.to_string(),
            entity_id: entity_id.to_string(),
            account_id: account_id.map(ToString::to_string),
            severity: severity.to_string(),
            message: message.to_string(),
            payload,
            created_at: now,
        };
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        Self::insert_audit_event(&conn, &event)?;
        Ok(event)
    }

    fn insert_audit_event(conn: &Connection, event: &AuditEvent) -> Result<(), CoreError> {
        conn.execute(
            "INSERT INTO audit_events
             (id, event_type, entity_type, entity_id, account_id, severity, message,
              payload_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                event.id,
                event.event_type,
                event.entity_type,
                event.entity_id,
                event.account_id,
                event.severity,
                event.message,
                serde_json::to_string(&event.payload)?,
                event.created_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn list_audit_events(&self) -> Result<Vec<AuditEvent>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, event_type, entity_type, entity_id, account_id, severity,
                    message, payload_json, created_at
             FROM audit_events ORDER BY created_at ASC, rowid ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, String>(8)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, et, ent_t, ent_id, acct_id, sev, msg, payload_str, created_at) = row?;
            out.push(AuditEvent {
                id,
                event_type: et,
                entity_type: ent_t,
                entity_id: ent_id,
                account_id: acct_id,
                severity: sev,
                message: msg,
                payload: serde_json::from_str(&payload_str)?,
                created_at: parse_dt(&created_at)?,
            });
        }
        Ok(out)
    }
}

fn parse_dt(s: &str) -> Result<DateTime<Utc>, CoreError> {
    DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| CoreError::Database(format!("invalid timestamp '{s}': {e}")))
}

fn map_persona_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<Persona, CoreError>> {
    let id: String = row.get(0)?;
    let name: String = row.get(1)?;
    let topic_positioning: String = row.get(2)?;
    let tone_of_voice: String = row.get(3)?;
    let tpl: String = row.get(4)?;
    let style_json: String = row.get(5)?;
    let archived: i32 = row.get(6)?;
    let created_at: String = row.get(7)?;
    let updated_at: String = row.get(8)?;

    Ok((|| {
        Ok(Persona {
            id,
            name,
            topic_positioning,
            tone_of_voice,
            default_template_id: TemplateId::from_str(&tpl)?,
            style_config: serde_json::from_str::<PersonaStyleConfig>(&style_json)?,
            archived: archived != 0,
            created_at: parse_dt(&created_at)?,
            updated_at: parse_dt(&updated_at)?,
        })
    })())
}

enum AccountBindingTarget<'a> {
    Account(&'a str),
    Backend(ExecutionBackend),
}

fn invalidate_account_bindings(
    tx: &rusqlite::Transaction<'_>,
    target: AccountBindingTarget<'_>,
    now: &str,
) -> Result<(), CoreError> {
    let (column, value) = match target {
        AccountBindingTarget::Account(id) => ("id", id),
        AccountBindingTarget::Backend(backend) => ("execution_backend", backend.as_str()),
    };
    let unresolved: Option<(String, String, String)> = tx
        .query_row(
            &format!(
                "SELECT a.display_name, d.id, d.status FROM draft_deliveries d
                 JOIN channel_accounts a ON a.id = d.account_id
                 WHERE a.{column} = ?1 AND d.status IN
                     ('leased', 'uploading', 'submitting', 'ambiguous', 'needs_manual_reconciliation')
                 LIMIT 1"
            ),
            [value],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    if let Some((display_name, delivery_id, status)) = unresolved {
        return Err(CoreError::Conflict(format!(
            "账号「{display_name}」的草稿投递 {delivery_id} 正处于 {status}，请先完成投递或对账，再修改执行环境绑定"
        )));
    }
    tx.execute(
        &format!(
            "UPDATE channel_accounts
             SET binding_revision = binding_revision + 1,
                 status = CASE WHEN status = 'active' THEN 'pending_auth' ELSE status END,
                 storage_state_ciphertext = NULL, last_canary_at = NULL,
                 last_canary_ok = NULL, last_canary_details = NULL,
                 last_preflight_at = NULL, last_preflight_status = NULL,
                 last_preflight_report_json = NULL, last_egress_ip = NULL,
                 last_fingerprint_hash = NULL, updated_at = ?1
             WHERE {column} = ?2"
        ),
        params![now, value],
    )?;
    Ok(())
}

fn read_app_settings(
    conn: &Connection,
) -> Result<(StoredAppSettings, Option<Vec<u8>>), CoreError> {
    let row: Option<(String, Option<Vec<u8>>)> = conn
        .query_row(
            "SELECT settings_json, api_keys_ciphertext FROM app_settings WHERE id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    match row {
        Some((json, ciphertext)) => Ok((serde_json::from_str(&json)?, ciphertext)),
        None => Ok((StoredAppSettings::default(), None)),
    }
}

fn browser_manager_identity(value: &str, default_url: &str) -> String {
    let value = if value.is_empty() { default_url } else { value };
    let value = value.trim().trim_end_matches('/');
    match reqwest::Url::parse(value) {
        Ok(url) => url.as_str().trim_end_matches('/').to_owned(),
        Err(_) => value.to_owned(),
    }
}

fn normalize_binding_id(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn validate_split_custody(
    backend: ExecutionBackend,
    external_profile_id: Option<&str>,
    proxy_id: &mut Option<String>,
    is_dev_direct: bool,
) -> Result<(), CoreError> {
    match backend {
        ExecutionBackend::BuiltinBrowser => {
            if external_profile_id.is_some() {
                return Err(CoreError::Validation(
                    "builtin_browser account must not specify external_profile_id".to_string(),
                ));
            }
            if is_dev_direct && proxy_id.is_some() {
                return Err(CoreError::Validation(
                    "dev_direct account must not specify a proxy_endpoint_id".to_string(),
                ));
            }
            if !is_dev_direct && proxy_id.is_none() {
                return Err(CoreError::Validation(
                    "non-dev_direct builtin_browser channel account requires an exclusive proxy_endpoint_id (ADR-0003)"
                        .to_string(),
                ));
            }
            Ok(())
        }
        ExecutionBackend::Adspower | ExecutionBackend::Bitbrowser => {
            if external_profile_id.is_none() {
                return Err(CoreError::Validation(format!(
                    "{} execution backend requires a non-empty external_profile_id",
                    backend.as_str()
                )));
            }
            if is_dev_direct {
                return Err(CoreError::Validation(format!(
                    "{} execution backend does not allow is_dev_direct = true",
                    backend.as_str()
                )));
            }
            // External antidetect browser owns proxy routing; clear Rust-side proxy binding.
            *proxy_id = None;
            Ok(())
        }
    }
}

fn find_rollback_target_tx(
    tx: &rusqlite::Transaction<'_>,
    active_version: &str,
) -> Result<Option<String>, CoreError> {
    let prev_good: Option<String> = tx
        .query_row(
            "SELECT version FROM adapter_packs
             WHERE version != ?1 AND is_known_good = 1
             ORDER BY sort_seq DESC LIMIT 1",
            params![active_version],
            |r| r.get(0),
        )
        .optional()?;
    if prev_good.is_some() {
        return Ok(prev_good);
    }
    let baseline: Option<String> = tx
        .query_row(
            "SELECT version FROM adapter_packs
             WHERE version != ?1 AND version = ?2
             LIMIT 1",
            params![active_version, BUNDLED_BASELINE_VERSION],
            |r| r.get(0),
        )
        .optional()?;
    Ok(baseline)
}

fn perform_rollback_tx(
    tx: &rusqlite::Transaction<'_>,
    from_version: &str,
    to_version: &str,
    now_str: &str,
) -> Result<(), CoreError> {
    let next_seq: i64 = tx.query_row(
        "SELECT COALESCE(MAX(sort_seq), 0) + 1 FROM adapter_packs",
        [],
        |r| r.get(0),
    )?;
    tx.execute(
        "UPDATE adapter_packs
         SET is_active = 0, status = ?1
         WHERE version = ?2",
        params![AdapterPackStatus::RolledBack.as_str(), from_version],
    )?;
    let restored_status = if to_version == BUNDLED_BASELINE_VERSION {
        AdapterPackStatus::BundledBaseline
    } else {
        AdapterPackStatus::Active
    };
    tx.execute(
        "UPDATE adapter_packs
         SET is_active = 1, status = ?1, activated_at = ?2, sort_seq = ?3
         WHERE version = ?4",
        params![restored_status.as_str(), now_str, next_seq, to_version],
    )?;
    tx.execute(
        "INSERT INTO metadata (key, value) VALUES (?1, '0')
         ON CONFLICT(key) DO UPDATE SET value = '0'",
        params![ADAPTER_CONSECUTIVE_BROKEN_META_KEY],
    )?;
    Ok(())
}

fn account_binding_changed(id: &str) -> CoreError {
    CoreError::Conflict(format!("账号「{id}」的执行环境绑定已变更，请刷新后重试"))
}

fn get_bound_account_row(
    conn: &Connection,
    id: &str,
    binding_revision: i64,
) -> Result<ChannelAccount, CoreError> {
    let current = get_account_row(conn, id)?;
    if current.binding_revision != binding_revision {
        return Err(account_binding_changed(id));
    }
    Ok(current)
}

fn get_account_row(conn: &Connection, id: &str) -> Result<ChannelAccount, CoreError> {
    conn.query_row(
        "SELECT id, persona_id, platform, display_name, status, execution_backend,
                external_profile_id, proxy_endpoint_id, is_dev_direct, quarantine_reason,
                last_canary_at, last_canary_ok, last_canary_details, last_preflight_at,
                last_preflight_status, last_preflight_report_json, created_at, updated_at,
                binding_revision
         FROM channel_accounts WHERE id = ?1",
        params![id],
        map_account_row,
    )
    .optional()?
    .transpose()?
    .ok_or_else(|| CoreError::NotFound(format!("channel account '{id}' not found")))
}

fn map_account_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<ChannelAccount, CoreError>> {
    let id: String = row.get(0)?;
    let persona_id: String = row.get(1)?;
    let platform: String = row.get(2)?;
    let display_name: String = row.get(3)?;
    let status: String = row.get(4)?;
    let execution_backend: String = row.get(5)?;
    let external_profile_id: Option<String> = row.get(6)?;
    let proxy_endpoint_id: Option<String> = row.get(7)?;
    let is_dev_direct: i32 = row.get(8)?;
    let quarantine_reason: Option<String> = row.get(9)?;
    let last_canary_at: Option<String> = row.get(10)?;
    let last_canary_ok: Option<i32> = row.get(11)?;
    let last_canary_details: Option<String> = row.get(12)?;
    let last_preflight_at: Option<String> = row.get(13)?;
    let last_preflight_status: Option<String> = row.get(14)?;
    let last_preflight_report_json: Option<String> = row.get(15)?;
    let created_at: String = row.get(16)?;
    let updated_at: String = row.get(17)?;
    let binding_revision: i64 = row.get(18)?;

    Ok((|| {
        Ok(ChannelAccount {
            id,
            persona_id,
            platform: Platform::from_str(&platform)?,
            display_name,
            status: ChannelAccountStatus::from_str(&status)?,
            execution_backend: ExecutionBackend::from_str(&execution_backend)?,
            external_profile_id,
            proxy_endpoint_id,
            is_dev_direct: is_dev_direct != 0,
            binding_revision,
            quarantine_reason,
            last_canary_at: last_canary_at.as_deref().map(parse_dt).transpose()?,
            last_canary_ok: last_canary_ok.map(|v| v != 0),
            last_canary_details,
            last_preflight_at: last_preflight_at.as_deref().map(parse_dt).transpose()?,
            last_preflight_status: last_preflight_status
                .as_deref()
                .map(EnvironmentPreflightStatus::from_str)
                .transpose()?,
            last_preflight_report: last_preflight_report_json
                .as_deref()
                .map(serde_json::from_str::<EnvironmentPreflightReport>)
                .transpose()?,
            created_at: parse_dt(&created_at)?,
            updated_at: parse_dt(&updated_at)?,
        })
    })())
}

fn map_brief_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<Brief, CoreError>> {
    let id: String = row.get(0)?;
    let title: String = row.get(1)?;
    let topic_instruction: String = row.get(2)?;
    let reference_text: Option<String> = row.get(3)?;
    let raw_image_paths_json: String = row.get(4)?;
    let target_account_ids_json: String = row.get(5)?;
    let require_canonical_review: i32 = row.get(6)?;
    let status: String = row.get(7)?;
    let canonical_asset_json: Option<String> = row.get(8)?;
    let error_message: Option<String> = row.get(9)?;
    let created_at: String = row.get(10)?;
    let updated_at: String = row.get(11)?;

    Ok((|| {
        Ok(Brief {
            id,
            title,
            topic_instruction,
            reference_text,
            raw_image_paths: serde_json::from_str(&raw_image_paths_json)?,
            target_account_ids: serde_json::from_str(&target_account_ids_json)?,
            require_canonical_review: require_canonical_review != 0,
            status: BriefStatus::from_str(&status)?,
            canonical_asset: canonical_asset_json
                .as_deref()
                .map(serde_json::from_str::<CanonicalAsset>)
                .transpose()?,
            error_message,
            created_at: parse_dt(&created_at)?,
            updated_at: parse_dt(&updated_at)?,
        })
    })())
}

fn map_variant_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<AccountVariant, CoreError>> {
    let id: String = row.get(0)?;
    let brief_id: String = row.get(1)?;
    let account_id: String = row.get(2)?;
    let account_display_name: Option<String> = row.get(3)?;
    let persona_name: Option<String> = row.get(4)?;
    let status: String = row.get(5)?;
    let title: String = row.get(6)?;
    let body: String = row.get(7)?;
    let hashtags_json: String = row.get(8)?;
    let template_id: String = row.get(9)?;
    let cards_json: String = row.get(10)?;
    let ai_disclosure_enabled: i32 = row.get(11)?;
    let retry_count: u32 = row.get(12)?;
    let compliance_report_json: Option<String> = row.get(13)?;
    let deduplication_report_json: Option<String> = row.get(14)?;
    let embedding_json: Option<String> = row.get(15)?;
    let created_at: String = row.get(16)?;
    let updated_at: String = row.get(17)?;

    Ok((|| {
        Ok(AccountVariant {
            id,
            brief_id,
            account_id,
            account_display_name,
            persona_name,
            status: VariantStatus::from_str(&status)?,
            title,
            body,
            hashtags: serde_json::from_str(&hashtags_json)?,
            template_id: TemplateId::from_str(&template_id)?,
            cards: serde_json::from_str::<Vec<CardSpec>>(&cards_json)?,
            ai_disclosure_enabled: ai_disclosure_enabled != 0,
            retry_count,
            rendition: None,
            image_urls: Vec::new(),
            compliance_report: compliance_report_json
                .as_deref()
                .map(serde_json::from_str::<ComplianceGateReport>)
                .transpose()?,
            deduplication_report: deduplication_report_json
                .as_deref()
                .map(serde_json::from_str::<DeduplicationGateReport>)
                .transpose()?,
            embedding: embedding_json
                .as_deref()
                .map(serde_json::from_str::<Vec<f32>>)
                .transpose()?,
            created_at: parse_dt(&created_at)?,
            updated_at: parse_dt(&updated_at)?,
        })
    })())
}

fn map_dedup_reference(
    row: &rusqlite::Row<'_>,
    scope: &str,
) -> rusqlite::Result<Result<DedupReference, CoreError>> {
    let target_id: String = row.get(0)?;
    let title: String = row.get(1)?;
    let body: String = row.get(2)?;
    let hashtags_json: String = row.get(3)?;
    let cards_json: String = row.get(4)?;
    let embedding_json: Option<String> = row.get(5)?;
    let embedding_space_json: Option<String> = row.get(6)?;
    let phashes_json: Option<String> = row.get(7)?;

    Ok((|| {
        let hashtags: Vec<String> = serde_json::from_str(&hashtags_json)?;
        let cards: Vec<CardSpec> = serde_json::from_str(&cards_json)?;
        let embedding = match (embedding_json, embedding_space_json) {
            (Some(vector), Some(space)) => Some(TextEmbedding {
                space: serde_json::from_str(&space)?,
                vector: serde_json::from_str(&vector)?,
            }),
            _ => None,
        };
        let phashes = phashes_json
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default();
        Ok(DedupReference {
            target_id,
            scope: scope.to_string(),
            text: variant_text_for_embedding(&title, &body, &hashtags, &cards),
            embedding,
            phashes,
        })
    })())
}

fn map_rendition_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<Result<PlatformRendition, CoreError>> {
    let id: String = row.get(0)?;
    let variant_id: String = row.get(1)?;
    let version: u32 = row.get(2)?;
    let platform: String = row.get(3)?;
    let template_id: String = row.get(4)?;
    let ai_disclosure_enabled: i32 = row.get(5)?;
    let rendered_files_json: String = row.get(6)?;
    let image_phashes_json: String = row.get(7)?;
    let output_dir: String = row.get(8)?;
    let safe_zone_ok: i32 = row.get(9)?;
    let overflow_detected: i32 = row.get(10)?;
    let created_at: String = row.get(11)?;

    Ok((|| {
        let rendered_files: Vec<RenderedCardFile> = serde_json::from_str(&rendered_files_json)?;
        let image_urls: Vec<String> = rendered_files
            .iter()
            .filter_map(|f| {
                Path::new(&f.path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|fname| format!("/api/v1/media/{id}/{fname}"))
            })
            .collect();
        Ok(PlatformRendition {
            id,
            variant_id,
            version,
            platform: Platform::from_str(&platform)?,
            template_id: TemplateId::from_str(&template_id)?,
            ai_disclosure_enabled: ai_disclosure_enabled != 0,
            image_urls,
            rendered_files,
            safe_zone_ok: safe_zone_ok != 0,
            overflow_detected: overflow_detected != 0,
            image_phashes: serde_json::from_str(&image_phashes_json)?,
            output_dir,
            created_at: parse_dt(&created_at)?,
        })
    })())
}

fn get_delivery_row(conn: &Connection, id: &str) -> Result<DraftDelivery, CoreError> {
    conn.query_row(
        "SELECT d.id, d.account_id, ca.display_name, d.variant_id, d.rendition_id,
                d.idempotency_key, d.status, d.remote_draft_id, d.attempt_count,
                d.reconcile_attempts, d.last_error, d.scheduled_at, d.delivered_at,
                d.created_at, d.updated_at
         FROM draft_deliveries d
         LEFT JOIN channel_accounts ca ON ca.id = d.account_id
         WHERE d.id = ?1",
        params![id],
        map_delivery_row,
    )
    .optional()?
    .transpose()?
    .ok_or_else(|| CoreError::NotFound(format!("draft delivery '{id}' not found")))
}

fn require_current_reconciliation(
    conn: &Connection,
    delivery: &DraftDelivery,
    account: &ChannelAccount,
) -> Result<(), CoreError> {
    let still_current: bool = conn.query_row(
        "SELECT EXISTS (
            SELECT 1 FROM draft_deliveries d
            JOIN channel_accounts ca ON ca.id = d.account_id
            WHERE d.id = ?1 AND d.account_id = ?2 AND d.status = ?3
              AND d.attempt_count = ?4 AND d.reconcile_attempts = ?5
              AND d.lease_owner IS NULL AND ca.binding_revision = ?6
        )",
        params![
            delivery.id,
            account.id,
            delivery.status.as_str(),
            delivery.attempt_count,
            delivery.reconcile_attempts,
            account.binding_revision,
        ],
        |row| row.get(0),
    )?;
    if !still_current {
        return Err(CoreError::Conflict(format!(
            "draft delivery '{}' changed during reconciliation",
            delivery.id
        )));
    }
    Ok(())
}

fn map_delivery_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<DraftDelivery, CoreError>> {
    let id: String = row.get(0)?;
    let account_id: String = row.get(1)?;
    let account_display_name: Option<String> = row.get(2)?;
    let variant_id: String = row.get(3)?;
    let rendition_id: String = row.get(4)?;
    let idempotency_key: String = row.get(5)?;
    let status: String = row.get(6)?;
    let remote_draft_id: Option<String> = row.get(7)?;
    let attempt_count: u32 = row.get(8)?;
    let reconcile_attempts: u32 = row.get(9)?;
    let last_error: Option<String> = row.get(10)?;
    let scheduled_at: String = row.get(11)?;
    let delivered_at: Option<String> = row.get(12)?;
    let created_at: String = row.get(13)?;
    let updated_at: String = row.get(14)?;

    Ok((|| {
        Ok(DraftDelivery {
            id,
            account_id,
            account_display_name,
            variant_id,
            rendition_id,
            idempotency_key,
            status: DraftDeliveryStatus::from_str(&status)?,
            remote_draft_id,
            attempt_count,
            reconcile_attempts,
            last_error,
            scheduled_at: parse_dt(&scheduled_at)?,
            delivered_at: delivered_at.as_deref().map(parse_dt).transpose()?,
            created_at: parse_dt(&created_at)?,
            updated_at: parse_dt(&updated_at)?,
        })
    })())
}
