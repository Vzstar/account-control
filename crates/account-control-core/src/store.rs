use std::path::Path;
use std::str::FromStr;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use uuid::Uuid;

use crate::domain::{
    AccountVariant, AuditEvent, Brief, BriefStatus, CanonicalAsset, CardSpec, ChannelAccount,
    ChannelAccountStatus, ComplianceGateReport, CreateBriefRequest, CreateChannelAccountRequest,
    CreatePersonaRequest, CreateProxyRequest, DeduplicationGateReport, DraftDelivery,
    DraftDeliveryStatus, Persona, PersonaStyleConfig, Platform, PlatformRendition,
    ProhibitedRule, ProhibitedRuleInput, ProxyCredentials, ProxyEndpoint, ProxyScheme,
    RenderedCardFile, TemplateId, UpdatePersonaRequest, VariantStatus,
};
use crate::error::CoreError;
use crate::gates::{default_prohibited_rules, DedupReference};
use crate::vault::SecretVault;

#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
    vault: SecretVault,
}

impl Store {
    pub fn open(db_path: &Path, vault: SecretVault) -> Result<Self, CoreError> {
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
            vault,
        };
        store.migrate()?;
        Ok(store)
    }

    fn migrate(&self) -> Result<(), CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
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

            CREATE INDEX IF NOT EXISTS idx_audit_created ON audit_events(created_at);",
        )?;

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
        let tx = conn.transaction()?;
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
                    let creds: ProxyCredentials = self.vault.decrypt_json(&blob)?;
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
            let creds = ProxyCredentials {
                username: username.clone(),
                password,
            };
            Some(self.vault.encrypt_json(&creds)?)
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
            Some(blob) => Some(self.vault.decrypt_json::<ProxyCredentials>(&blob)?),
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
        let tx = conn.transaction()?;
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

    // --- Channel Accounts (Exclusive Proxy & Single dev_direct per ADR-0003) ---

    pub fn list_accounts(&self) -> Result<Vec<ChannelAccount>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, persona_id, platform, display_name, status, proxy_endpoint_id,
                    is_dev_direct, quarantine_reason, last_canary_at, last_canary_ok,
                    last_canary_details, created_at, updated_at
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
        conn.query_row(
            "SELECT id, persona_id, platform, display_name, status, proxy_endpoint_id,
                    is_dev_direct, quarantine_reason, last_canary_at, last_canary_ok,
                    last_canary_details, created_at, updated_at
             FROM channel_accounts WHERE id = ?1",
            params![id],
            map_account_row,
        )
        .optional()?
        .transpose()?
        .ok_or_else(|| CoreError::NotFound(format!("channel account '{id}' not found")))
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

        let proxy_id = req.proxy_endpoint_id.filter(|s| !s.trim().is_empty());
        if req.is_dev_direct && proxy_id.is_some() {
            return Err(CoreError::Validation(
                "dev_direct account must not specify a proxy_endpoint_id".to_string(),
            ));
        }
        if !req.is_dev_direct && proxy_id.is_none() {
            return Err(CoreError::Validation(
                "non-dev_direct channel account requires an exclusive proxy_endpoint_id (ADR-0003)"
                    .to_string(),
            ));
        }

        let id = Uuid::new_v4().to_string();
        let now_str = now.to_rfc3339();
        let mut conn = self.conn.lock().expect("sqlite mutex poisoned");
        let tx = conn.transaction()?;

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

        if req.is_dev_direct {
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

        let insert_res = tx.execute(
            "INSERT INTO channel_accounts
             (id, persona_id, platform, display_name, status, proxy_endpoint_id,
              is_dev_direct, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id,
                req.persona_id,
                req.platform.as_str(),
                req.display_name.trim(),
                ChannelAccountStatus::PendingAuth.as_str(),
                proxy_id,
                req.is_dev_direct as i32,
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
                    "exclusive proxy or single dev_direct constraint violated".to_string(),
                ));
            }
            Err(e) => return Err(CoreError::from(e)),
        }

        tx.commit()?;
        drop(conn);
        self.get_account(&id)
    }

    pub fn get_account_storage_state(&self, account_id: &str) -> Result<Option<Value>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let blob: Option<Option<Vec<u8>>> = conn
            .query_row(
                "SELECT storage_state_ciphertext FROM channel_accounts WHERE id = ?1",
                params![account_id],
                |row| row.get(0),
            )
            .optional()?;
        match blob {
            None => Err(CoreError::NotFound(format!(
                "channel account '{account_id}' not found"
            ))),
            Some(None) => Ok(None),
            Some(Some(bytes)) => Ok(Some(self.vault.decrypt_json(&bytes)?)),
        }
    }

    pub fn save_account_storage_state(
        &self,
        account_id: &str,
        storage_state: &Value,
        now: DateTime<Utc>,
    ) -> Result<(), CoreError> {
        let ciphertext = self.vault.encrypt_json(storage_state)?;
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let affected = conn.execute(
            "UPDATE channel_accounts SET storage_state_ciphertext = ?1, updated_at = ?2 WHERE id = ?3",
            params![ciphertext, now.to_rfc3339(), account_id],
        )?;
        if affected == 0 {
            return Err(CoreError::NotFound(format!(
                "channel account '{account_id}' not found"
            )));
        }
        Ok(())
    }

    pub fn transition_account_status(
        &self,
        account_id: &str,
        next: ChannelAccountStatus,
        quarantine_reason: Option<String>,
        now: DateTime<Utc>,
    ) -> Result<ChannelAccount, CoreError> {
        let account = self.get_account(account_id)?;
        let validated = account.status.transition_to(next)?;
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.execute(
            "UPDATE channel_accounts SET status = ?1, quarantine_reason = ?2, updated_at = ?3
             WHERE id = ?4",
            params![
                validated.as_str(),
                quarantine_reason,
                now.to_rfc3339(),
                account_id,
            ],
        )?;
        drop(conn);
        self.get_account(account_id)
    }

    pub fn record_canary_result(
        &self,
        account_id: &str,
        ok: bool,
        details: &str,
        now: DateTime<Utc>,
    ) -> Result<ChannelAccount, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.execute(
            "UPDATE channel_accounts
             SET last_canary_at = ?1, last_canary_ok = ?2, last_canary_details = ?3, updated_at = ?4
             WHERE id = ?5",
            params![
                now.to_rfc3339(),
                ok as i32,
                details,
                now.to_rfc3339(),
                account_id,
            ],
        )?;
        drop(conn);
        self.get_account(account_id)
    }

    pub fn list_active_accounts_due_for_canary(
        &self,
        cutoff: DateTime<Utc>,
    ) -> Result<Vec<ChannelAccount>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, persona_id, platform, display_name, status, proxy_endpoint_id,
                    is_dev_direct, quarantine_reason, last_canary_at, last_canary_ok,
                    last_canary_details, created_at, updated_at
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
        embedding: Option<&[f32]>,
        now: DateTime<Utc>,
    ) -> Result<AccountVariant, CoreError> {
        let now_str = now.to_rfc3339();
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.execute(
            "INSERT INTO account_variants
             (id, brief_id, account_id, status, title, body, hashtags_json, template_id,
              cards_json, ai_disclosure_enabled, retry_count, compliance_report_json,
              deduplication_report_json, embedding_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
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
                embedding.map(serde_json::to_string).transpose()?,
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
        let variants = self.list_variants_for_brief(brief_id)?;
        let mut refs = Vec::new();
        for v in variants {
            if v.id == exclude_variant_id {
                continue;
            }
            if let Some(embedding) = v.embedding {
                let phashes = v
                    .rendition
                    .map(|r| r.image_phashes)
                    .unwrap_or_default();
                refs.push(DedupReference {
                    target_id: v.id,
                    scope: "sibling".to_string(),
                    embedding,
                    phashes,
                });
            }
        }
        Ok(refs)
    }

    pub fn list_account_history_dedup_refs(
        &self,
        account_id: &str,
        since: DateTime<Utc>,
        exclude_variant_id: Option<&str>,
    ) -> Result<Vec<DedupReference>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT d.id, d.variant_id, v.embedding_json, r.image_phashes_json
             FROM draft_deliveries d
             JOIN account_variants v ON v.id = d.variant_id
             JOIN platform_renditions r ON r.id = d.rendition_id
             WHERE d.account_id = ?1
               AND d.status = 'delivered'
               AND d.delivered_at IS NOT NULL
               AND d.delivered_at >= ?2",
        )?;
        let rows = stmt.query_map(params![account_id, since.to_rfc3339()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?;
        let mut refs = Vec::new();
        for row in rows {
            let (delivery_id, variant_id, emb_json, phashes_json) = row?;
            if exclude_variant_id == Some(variant_id.as_str()) {
                continue;
            }
            if let Some(emb_str) = emb_json {
                let embedding: Vec<f32> = serde_json::from_str(&emb_str)?;
                let phashes: Vec<u64> = serde_json::from_str(&phashes_json)?;
                refs.push(DedupReference {
                    target_id: delivery_id,
                    scope: "history".to_string(),
                    embedding,
                    phashes,
                });
            }
        }
        Ok(refs)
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
        let mut conn = self.conn.lock().expect("sqlite mutex poisoned");
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let now_str = now.to_rfc3339();
        let lease_expires = (now + Duration::seconds(lease_duration_secs)).to_rfc3339();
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

        let candidates: Vec<(String, String)> = {
            let mut stmt = tx.prepare(
                "SELECT d.id, d.account_id
                 FROM draft_deliveries d
                 JOIN channel_accounts ca ON ca.id = d.account_id
                 WHERE d.status = 'scheduled'
                   AND ca.status = 'active'
                   AND d.scheduled_at <= ?1
                 ORDER BY d.scheduled_at ASC, d.created_at ASC",
            )?;
            let rows = stmt
                .query_map(params![now_str], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };

        let mut acquired_ids = Vec::new();
        for (delivery_id, account_id) in candidates {
            if acquired_ids.len() >= remaining_slots {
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

            tx.execute(
                "UPDATE draft_deliveries
                 SET status = 'leased', lease_owner = ?1, lease_expires_at = ?2, updated_at = ?3
                 WHERE id = ?4 AND status = 'scheduled'",
                params![lease_owner, lease_expires, now_str, delivery_id],
            )?;
            acquired_ids.push(delivery_id);
        }

        tx.commit()?;
        drop(conn);

        let mut out = Vec::with_capacity(acquired_ids.len());
        for id in acquired_ids {
            out.push(self.get_delivery(&id)?);
        }
        Ok(out)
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
        let current = self.get_delivery(delivery_id)?;
        let validated = current.status.transition_to(next)?;
        let attempt_count = if increment_attempt {
            current.attempt_count + 1
        } else {
            current.attempt_count
        };
        let reconcile_attempts = if increment_reconcile {
            current.reconcile_attempts + 1
        } else {
            current.reconcile_attempts
        };
        let scheduled_at = new_scheduled_at.unwrap_or(current.scheduled_at);
        let delivered_at = if validated == DraftDeliveryStatus::Delivered {
            Some(now.to_rfc3339())
        } else {
            current.delivered_at.map(|d| d.to_rfc3339())
        };
        let final_remote_id = remote_draft_id.or(current.remote_draft_id);

        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        if clear_lease {
            conn.execute(
                "UPDATE draft_deliveries
                 SET status = ?1, remote_draft_id = ?2, attempt_count = ?3,
                     reconcile_attempts = ?4, last_error = ?5, scheduled_at = ?6,
                     delivered_at = ?7, lease_owner = NULL, lease_expires_at = NULL,
                     updated_at = ?8
                 WHERE id = ?9",
                params![
                    validated.as_str(),
                    final_remote_id,
                    attempt_count,
                    reconcile_attempts,
                    last_error,
                    scheduled_at.to_rfc3339(),
                    delivered_at,
                    now.to_rfc3339(),
                    delivery_id,
                ],
            )?;
        } else {
            conn.execute(
                "UPDATE draft_deliveries
                 SET status = ?1, remote_draft_id = ?2, attempt_count = ?3,
                     reconcile_attempts = ?4, last_error = ?5, scheduled_at = ?6,
                     delivered_at = ?7, updated_at = ?8
                 WHERE id = ?9",
                params![
                    validated.as_str(),
                    final_remote_id,
                    attempt_count,
                    reconcile_attempts,
                    last_error,
                    scheduled_at.to_rfc3339(),
                    delivered_at,
                    now.to_rfc3339(),
                    delivery_id,
                ],
            )?;
        }
        drop(conn);
        self.get_delivery(delivery_id)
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
        Ok(event)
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

fn map_account_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<ChannelAccount, CoreError>> {
    let id: String = row.get(0)?;
    let persona_id: String = row.get(1)?;
    let platform: String = row.get(2)?;
    let display_name: String = row.get(3)?;
    let status: String = row.get(4)?;
    let proxy_endpoint_id: Option<String> = row.get(5)?;
    let is_dev_direct: i32 = row.get(6)?;
    let quarantine_reason: Option<String> = row.get(7)?;
    let last_canary_at: Option<String> = row.get(8)?;
    let last_canary_ok: Option<i32> = row.get(9)?;
    let last_canary_details: Option<String> = row.get(10)?;
    let created_at: String = row.get(11)?;
    let updated_at: String = row.get(12)?;

    Ok((|| {
        Ok(ChannelAccount {
            id,
            persona_id,
            platform: Platform::from_str(&platform)?,
            display_name,
            status: ChannelAccountStatus::from_str(&status)?,
            proxy_endpoint_id,
            is_dev_direct: is_dev_direct != 0,
            quarantine_reason,
            last_canary_at: last_canary_at.as_deref().map(parse_dt).transpose()?,
            last_canary_ok: last_canary_ok.map(|v| v != 0),
            last_canary_details,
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
