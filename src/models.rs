//! Strongly-typed data models matching `%USERPROFILE%\.codex-switcher\accounts.json` (schema v1).
//! Unknown fields are preserved via `#[serde(flatten)]` to guarantee lossless interoperability
//! with the existing Python Codex Switcher vault.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultIndex {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub accounts: Vec<AccountRecord>,
    #[serde(default)]
    pub settings: VaultSettings,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn default_schema_version() -> u32 {
    1
}

impl Default for VaultIndex {
    fn default() -> Self {
        Self {
            schema_version: 1,
            accounts: Vec::new(),
            settings: VaultSettings::default(),
            extra: Map::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultSettings {
    #[serde(default)]
    pub auto_refresh_mins: u32,
    #[serde(default)]
    pub restart_desktop_on_switch: bool,
    #[serde(default)]
    pub mask_emails: bool,
    /// Theme preference ("dark" or "light"); preserved safely in settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    /// Whether closing the main window destroys WebView and keeps pure-Rust tray resident.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimize_to_tray: Option<bool>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for VaultSettings {
    fn default() -> Self {
        Self {
            auto_refresh_mins: 0,
            restart_desktop_on_switch: false,
            mask_emails: false,
            theme: Some("dark".to_string()),
            minimize_to_tray: Some(true),
            extra: Map::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountRecord {
    pub id: String,
    #[serde(default)]
    pub alias: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub user_id: Option<String>,
    #[serde(default = "default_auth_mode")]
    pub auth_mode: String,
    #[serde(default)]
    pub plan_type: Option<String>,
    #[serde(default)]
    pub access_token_exp: Option<i64>,
    #[serde(default)]
    pub last_refresh: Option<String>,
    #[serde(default)]
    pub token_fingerprint: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub last_switched_at: Option<String>,
    #[serde(default)]
    pub quota: Option<QuotaSnapshot>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn default_auth_mode() -> String {
    "chatgpt".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RateWindow {
    pub used_percent: i32,
    pub remaining_percent: i32,
    #[serde(default)]
    pub window_mins: Option<i64>,
    #[serde(default)]
    pub resets_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtraBucket {
    pub limit_id: String,
    pub label: String,
    #[serde(default)]
    pub primary: Option<RateWindow>,
    #[serde(default)]
    pub secondary: Option<RateWindow>,
    #[serde(default)]
    pub rate_limit_reached_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreditsInfo {
    #[serde(default)]
    pub has_credits: bool,
    #[serde(default)]
    pub unlimited: bool,
    #[serde(default)]
    pub balance: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResetCreditItem {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub expires_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResetCreditsInfo {
    #[serde(default)]
    pub available_count: usize,
    #[serde(default)]
    pub items: Vec<ResetCreditItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuotaSnapshot {
    pub fetched_at: i64,
    pub ok: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub error_kind: Option<String>,
    #[serde(default)]
    pub ordinary_usage_allowed: Option<bool>,
    #[serde(default)]
    pub plan_type: Option<String>,
    #[serde(default)]
    pub limit_id: Option<String>,
    #[serde(default)]
    pub primary: Option<RateWindow>,
    #[serde(default)]
    pub secondary: Option<RateWindow>,
    #[serde(default)]
    pub extra_buckets: Vec<ExtraBucket>,
    #[serde(default)]
    pub credits: Option<CreditsInfo>,
    #[serde(default)]
    pub reset_credits: Option<ResetCreditsInfo>,
    #[serde(default)]
    pub rate_limit_reached_type: Option<String>,
    #[serde(default)]
    pub spend_control_reached: Option<bool>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Non-secret live `~/.codex/auth.json` status.
#[derive(Debug, Clone, Default, Serialize)]
#[allow(dead_code)]
pub struct LiveAuthStatus {
    pub present: bool,
    pub matched_id: Option<String>,
    pub unsaved: bool,
    pub synced_newer: bool,
    pub email: Option<String>,
    pub masked_email: Option<String>,
    pub plan_type: Option<String>,
    pub account_id_short: Option<String>,
    pub auth_mode: Option<String>,
}

/// View model rendered for each account row in the dashboard.
#[derive(Debug, Clone, Serialize)]
#[allow(dead_code)]
pub struct AccountView {
    pub id: String,
    pub alias: String,
    pub notes: String,
    pub email: Option<String>,
    pub masked_email: String,
    pub plan_type: String,
    pub auth_mode: String,
    pub is_active: bool,
    pub subscription: crate::subscription::Subscription,
    pub quota: Option<QuotaSnapshot>,
    pub status: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[allow(dead_code)]
pub struct DesktopAppStatus {
    pub installed: bool,
    pub running: bool,
    pub process_count: usize,
    pub app_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[allow(dead_code)]
pub struct SwitchOutcome {
    pub switched_to_id: String,
    pub switched_to_alias: String,
    pub backup_created: Option<String>,
    pub auth_path: String,
    pub desktop_was_running: bool,
    pub desktop_restarted: bool,
    pub desktop_needs_manual_restart: bool,
}

#[derive(Debug, Clone, Serialize)]
#[allow(dead_code)]
pub struct DashboardState {
    pub accounts: Vec<AccountView>,
    pub active_id: Option<String>,
    pub recommended_id: Option<String>,
    pub best_any_id: Option<String>,
    pub live_auth: LiveAuthStatus,
    pub settings: VaultSettings,
    pub dpapi_enabled: bool,
    pub vault_dir: String,
    pub codex_auth_path: String,
    pub desktop: DesktopAppStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LoginPhase {
    Idle,
    Starting,
    Pending,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize)]
pub struct LoginSessionView {
    pub session_id: String,
    pub mode: String,
    pub phase: LoginPhase,
    pub login_id: Option<String>,
    pub auth_url: Option<String>,
    pub verification_url: Option<String>,
    pub user_code: Option<String>,
    pub error: Option<String>,
    pub completed_alias: Option<String>,
    pub completed_email: Option<String>,
    pub created: bool,
}

impl Default for LoginSessionView {
    fn default() -> Self {
        Self {
            session_id: String::new(),
            mode: "chatgpt".to_string(),
            phase: LoginPhase::Idle,
            login_id: None,
            auth_url: None,
            verification_url: None,
            user_code: None,
            error: None,
            completed_alias: None,
            completed_email: None,
            created: false,
        }
    }
}
