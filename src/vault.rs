//! Thread-safe encrypted multi-account credential vault with atomic switching,
//! rolling DPAPI backups, and live token rotation sync.
//!
//! 100% compatible with the existing Python `codex-switcher` vault directory.

use crate::jwt_meta::{extract_auth_identity, mask_email, validate_auth_value, AuthIdentity};
use crate::models::{
    AccountRecord, AccountView, DashboardState, DesktopAppStatus, LiveAuthStatus, QuotaSnapshot,
    VaultIndex, VaultSettings,
};
use crate::paths::{get_codex_auth_path, get_vault_dir};
use crate::subscription::{CachedSubscription, Subscription};
use crate::win32::{is_dpapi_active, seal_auth_payload, unseal_auth_payload};
use chrono::{DateTime, Local, Utc};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_BACKUPS: usize = 20;

pub fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn utc_now_iso() -> String {
    Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn parse_iso_ts(value: Option<&str>) -> Option<f64> {
    let raw = value?.trim();
    if raw.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        return Some(dt.timestamp() as f64 + (dt.timestamp_subsec_nanos() as f64 / 1e9));
    }
    // Fallback if trailing Z was missing
    let with_z = if raw.ends_with('Z') || raw.contains('+') {
        raw.to_string()
    } else {
        format!("{raw}Z")
    };
    DateTime::parse_from_rfc3339(&with_z)
        .ok()
        .map(|dt| dt.timestamp() as f64 + (dt.timestamp_subsec_nanos() as f64 / 1e9))
}

fn atomic_write_bytes(path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建目录失败 {}: {e}", parent.display()))?;
    }
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let fname = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("data");
    let tmp_path = path.with_file_name(format!(".{fname}.tmp.{pid}.{nanos}"));

    let write_res = (|| -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp_path)?;
        f.write_all(data)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("写入临时文件失败 {}: {e}", tmp_path.display()));
    }

    // On Windows, `fs::rename` fails if destination already exists; use rename-with-fallback.
    if let Err(first_err) = fs::rename(&tmp_path, path) {
        if path.exists() {
            // Best-effort replace on Windows via Win32 MoveFileExW or remove+rename
            #[cfg(windows)]
            {
                let replaced = replace_file_windows(&tmp_path, path);
                if replaced.is_ok() {
                    return Ok(());
                }
            }
            let _ = fs::remove_file(path);
            if let Err(second_err) = fs::rename(&tmp_path, path) {
                let _ = fs::remove_file(&tmp_path);
                return Err(format!(
                    "原子替换文件失败 {} ({first_err}; {second_err})",
                    path.display()
                ));
            }
        } else {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!("替换文件失败 {}: {first_err}", path.display()));
        }
    }
    Ok(())
}

#[cfg(windows)]
fn replace_file_windows(src: &Path, dst: &Path) -> Result<(), String> {
    use crate::win32::to_wide_null;
    // MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)
    extern "system" {
        fn MoveFileExW(lpExistingFileName: *const u16, lpNewFileName: *const u16, dwFlags: u32) -> i32;
    }
    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
    let s = to_wide_null(&src.to_string_lossy());
    let d = to_wide_null(&dst.to_string_lossy());
    let ok = unsafe { MoveFileExW(s.as_ptr(), d.as_ptr(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) };
    if ok != 0 {
        Ok(())
    } else {
        Err("MoveFileExW failed".to_string())
    }
}

fn atomic_write_json<T: serde::Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let mut raw = serde_json::to_string_pretty(value)
        .map_err(|e| format!("序列化 JSON 失败: {e}"))?;
    raw.push('\n');
    atomic_write_bytes(path, raw.as_bytes())
}

fn is_live_auth_newer(
    live_id: &AuthIdentity,
    stored_fp: Option<&str>,
    stored_last_refresh: Option<&str>,
    stored_exp: Option<i64>,
) -> bool {
    if stored_fp == Some(live_id.token_fingerprint.as_str()) {
        return false;
    }
    let live_ref = parse_iso_ts(live_id.last_refresh.as_deref());
    let stored_ref = parse_iso_ts(stored_last_refresh);
    if let (Some(lr), Some(sr)) = (live_ref, stored_ref) {
        return lr >= sr;
    }
    if let (Some(le), Some(se)) = (live_id.access_token_exp, stored_exp) {
        return le >= se;
    }
    true
}

pub fn compute_quota_status(quota: Option<&QuotaSnapshot>, now_ts: Option<i64>) -> String {
    let Some(q) = quota else {
        return "unknown".to_string();
    };
    if !q.ok {
        if q.error_kind.as_deref() == Some("auth") {
            return "auth_error".to_string();
        }
        return "error".to_string();
    }

    let now = now_ts.unwrap_or_else(now_unix_secs);
    let p_rem = q.primary.as_ref().map(|w| w.remaining_percent);
    let s_rem = q.secondary.as_ref().map(|w| w.remaining_percent);
    let p_reset = q.primary.as_ref().and_then(|w| w.resets_at);
    let s_reset = q.secondary.as_ref().and_then(|w| w.resets_at);

    let p_exhausted = matches!(p_rem, Some(v) if v <= 0);
    let s_exhausted = matches!(s_rem, Some(v) if v <= 0);

    if q.ordinary_usage_allowed == Some(false) {
        if s_exhausted && s_reset.map(|r| r > now).unwrap_or(true) {
            return "limited_7d".to_string();
        }
        if p_exhausted && p_reset.map(|r| r > now).unwrap_or(true) {
            return "limited_5h".to_string();
        }
        return "limited".to_string();
    }

    if s_exhausted {
        return if matches!(s_reset, Some(r) if r <= now) {
            "reset_due".to_string()
        } else {
            "limited_7d".to_string()
        };
    }
    if p_exhausted {
        return if matches!(p_reset, Some(r) if r <= now) {
            "reset_due".to_string()
        } else {
            "limited_5h".to_string()
        };
    }

    let min_rem = match (p_rem, s_rem) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };
    if matches!(min_rem, Some(v) if v <= 15) {
        return "low".to_string();
    }
    "ready".to_string()
}

pub fn rank_account_view(item: &AccountView) -> (i32, i32, i32, i32) {
    let p_val = item
        .quota
        .as_ref()
        .and_then(|q| q.primary.as_ref())
        .map(|w| w.remaining_percent)
        .unwrap_or(-1);
    let s_val = item
        .quota
        .as_ref()
        .and_then(|q| q.secondary.as_ref())
        .map(|w| w.remaining_percent)
        .unwrap_or(-1);

    match item.status.as_str() {
        "ready" => {
            let bottleneck = match (p_val >= 0, s_val >= 0) {
                (true, true) => p_val.min(s_val),
                (true, false) => p_val,
                (false, true) => s_val,
                (false, false) => 50,
            };
            (3, bottleneck, p_val, s_val)
        }
        "low" => {
            let bottleneck = match (p_val >= 0, s_val >= 0) {
                (true, true) => p_val.min(s_val),
                (true, false) => p_val,
                (false, true) => s_val,
                (false, false) => 5,
            };
            (2, bottleneck, p_val, s_val)
        }
        "reset_due" | "unknown" => (1, 0, p_val, s_val),
        _ => (0, -1, p_val, s_val),
    }
}

pub fn select_best_from_views(items: &[AccountView], exclude_active: bool) -> Option<AccountView> {
    let mut candidates: Vec<&AccountView> = items
        .iter()
        .filter(|i| !(exclude_active && i.is_active))
        .collect();
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_by_key(|a| std::cmp::Reverse(rank_account_view(a)));
    let top = candidates[0];
    if rank_account_view(top).0 <= 0 {
        return None;
    }
    Some(top.clone())
}

pub struct AccountVault {
    pub vault_dir: PathBuf,
    pub codex_home: Option<PathBuf>,
    index_path: PathBuf,
    creds_dir: PathBuf,
    backups_dir: PathBuf,
    // The same vault lock protects both file operations and the display-only date cache.
    lock: Mutex<HashMap<String, CachedSubscription>>,
}

impl AccountVault {
    pub fn new(vault_dir: Option<PathBuf>, codex_home: Option<PathBuf>) -> Result<Self, String> {
        let dir = vault_dir.unwrap_or_else(get_vault_dir);
        let index_path = dir.join("accounts.json");
        let creds_dir = dir.join("credentials");
        let backups_dir = dir.join("backups");
        fs::create_dir_all(&dir).map_err(|e| format!("无法创建凭证库目录: {e}"))?;
        fs::create_dir_all(&creds_dir).map_err(|e| format!("无法创建 credentials 目录: {e}"))?;
        fs::create_dir_all(&backups_dir).map_err(|e| format!("无法创建 backups 目录: {e}"))?;
        Ok(Self {
            vault_dir: dir,
            codex_home,
            index_path,
            creds_dir,
            backups_dir,
            lock: Mutex::new(HashMap::new()),
        })
    }

    pub fn live_auth_path(&self) -> PathBuf {
        get_codex_auth_path(self.codex_home.as_deref())
    }

    fn cred_path(&self, profile_id: &str) -> PathBuf {
        self.creds_dir.join(format!("{profile_id}.vault.json"))
    }

    fn load_index_unlocked(&self) -> Result<VaultIndex, String> {
        if !self.index_path.is_file() {
            return Ok(VaultIndex::default());
        }
        let text = fs::read_to_string(&self.index_path)
            .map_err(|e| format!("读取 accounts.json 失败: {e}"))?;
        let mut idx: VaultIndex =
            serde_json::from_str(&text).map_err(|e| format!("accounts.json 格式损坏: {e}"))?;
        if idx.schema_version == 0 {
            idx.schema_version = 1;
        }
        Ok(idx)
    }

    fn save_index_unlocked(&self, index: &VaultIndex) -> Result<(), String> {
        atomic_write_json(&self.index_path, index)
    }

    fn default_alias(identity: &AuthIdentity, existing: &[AccountRecord]) -> String {
        let aliases: HashSet<&str> = existing.iter().map(|a| a.alias.as_str()).collect();
        if let Some(ref email) = identity.email {
            if let Some((base, _)) = email.split_once('@') {
                if !base.is_empty() && !aliases.contains(base) {
                    return base.to_string();
                }
            }
        }
        let mut idx = existing.len() + 1;
        loop {
            let candidate = format!("账号 {idx}");
            if !aliases.contains(candidate.as_str()) {
                return candidate;
            }
            idx += 1;
        }
    }

    fn read_live_auth_unlocked(&self) -> Option<Value> {
        let p = self.live_auth_path();
        if !p.is_file() {
            return None;
        }
        let text = fs::read_to_string(&p).ok()?;
        let parsed: Value = serde_json::from_str(&text).ok()?;
        validate_auth_value(&parsed).ok()
    }

    pub fn read_sealed_auth(&self, profile_id: &str) -> Result<Value, String> {
        let _guard = self.lock.lock().map_err(|_| "凭证库锁异常".to_string())?;
        self.read_sealed_auth_unlocked(profile_id)
    }

    fn read_sealed_auth_unlocked(&self, profile_id: &str) -> Result<Value, String> {
        let p = self.cred_path(profile_id);
        if !p.is_file() {
            return Err(format!("找不到凭证文件: {profile_id}"));
        }
        let text = fs::read_to_string(&p).map_err(|e| format!("读取凭证文件失败: {e}"))?;
        let env: Value =
            serde_json::from_str(&text).map_err(|e| format!("解析凭证信封失败: {e}"))?;
        let unsealed = unseal_auth_payload(&env)?;
        validate_auth_value(&unsealed)
    }

    fn write_sealed_auth_unlocked(&self, profile_id: &str, auth_data: &Value) -> Result<(), String> {
        let envelope = seal_auth_payload(auth_data)?;
        atomic_write_json(&self.cred_path(profile_id), &envelope)
    }

    fn backup_live_auth_unlocked(&self, reason: &str) -> Result<Option<PathBuf>, String> {
        let Some(live) = self.read_live_auth_unlocked() else {
            return Ok(None);
        };
        let stamp = Local::now().format("%Y%m%d_%H%M%S").to_string();
        let target = self
            .backups_dir
            .join(format!("auth_{stamp}_{reason}.vault.json"));
        let mut envelope = seal_auth_payload(&live)?;
        if let Some(obj) = envelope.as_object_mut() {
            obj.insert("backed_up_at".to_string(), Value::String(utc_now_iso()));
            obj.insert("reason".to_string(), Value::String(reason.to_string()));
        }
        atomic_write_json(&target, &envelope)?;

        // Prune backups beyond MAX_BACKUPS
        if let Ok(entries) = fs::read_dir(&self.backups_dir) {
            let mut files: Vec<(PathBuf, SystemTime)> = entries
                .flatten()
                .filter_map(|e| {
                    let p = e.path();
                    let name = p.file_name()?.to_str()?;
                    if name.starts_with("auth_") && name.ends_with(".vault.json") {
                        let mtime = e.metadata().ok()?.modified().ok()?;
                        Some((p, mtime))
                    } else {
                        None
                    }
                })
                .collect();
            files.sort_by(|a, b| b.1.cmp(&a.1));
            for (old, _) in files.into_iter().skip(MAX_BACKUPS) {
                let _ = fs::remove_file(old);
            }
        }
        Ok(Some(target))
    }

    pub fn save_auth(
        &self,
        auth_data: &Value,
        alias: Option<&str>,
        notes: Option<&str>,
        quota: Option<QuotaSnapshot>,
        preserve_alias_if_exists: bool,
    ) -> Result<(AccountRecord, bool), String> {
        let validated = validate_auth_value(auth_data)?;
        let identity = extract_auth_identity(&validated)?;
        let now_iso = utc_now_iso();

        let _guard = self.lock.lock().map_err(|_| "凭证库锁异常".to_string())?;
        let mut index = self.load_index_unlocked()?;
        self.write_sealed_auth_unlocked(&identity.identity_key, &validated)?;

        let clean_alias = alias.map(str::trim).filter(|s| !s.is_empty());
        let pos = index
            .accounts
            .iter()
            .position(|a| a.id == identity.identity_key);

        let (result, created) = if let Some(i) = pos {
            let existing = &mut index.accounts[i];
            if let Some(al) = clean_alias {
                if !preserve_alias_if_exists || existing.alias.trim().is_empty() {
                    existing.alias = al.to_string();
                }
            }
            if let Some(n) = notes {
                existing.notes = n.trim().to_string();
            }
            if identity.email.is_some() {
                existing.email = identity.email;
            }
            if identity.name.is_some() {
                existing.name = identity.name;
            }
            if identity.account_id.is_some() {
                existing.account_id = identity.account_id;
            }
            if identity.user_id.is_some() {
                existing.user_id = identity.user_id;
            }
            existing.auth_mode = identity.auth_mode;
            if identity.plan_type.is_some() {
                existing.plan_type = identity.plan_type;
            }
            existing.access_token_exp = identity.access_token_exp;
            existing.last_refresh = identity.last_refresh;
            existing.token_fingerprint = Some(identity.token_fingerprint);
            existing.updated_at = Some(now_iso);
            if quota.is_some() {
                existing.quota = quota;
            }
            (existing.clone(), false)
        } else {
            let resolved_alias = clean_alias
                .map(str::to_string)
                .unwrap_or_else(|| Self::default_alias(&identity, &index.accounts));
            let entry = AccountRecord {
                id: identity.identity_key,
                alias: resolved_alias,
                notes: notes.map(str::trim).unwrap_or("").to_string(),
                email: identity.email,
                name: identity.name,
                account_id: identity.account_id,
                user_id: identity.user_id,
                auth_mode: identity.auth_mode,
                plan_type: identity.plan_type,
                access_token_exp: identity.access_token_exp,
                last_refresh: identity.last_refresh,
                token_fingerprint: Some(identity.token_fingerprint),
                created_at: Some(now_iso.clone()),
                updated_at: Some(now_iso),
                last_switched_at: None,
                quota,
                extra: Map::new(),
            };
            index.accounts.push(entry.clone());
            (entry, true)
        };

        self.save_index_unlocked(&index)?;
        Ok((result, created))
    }

    pub fn import_current_auth(
        &self,
        alias: Option<&str>,
        notes: Option<&str>,
    ) -> Result<(AccountRecord, bool), String> {
        let live = {
            let _guard = self.lock.lock().map_err(|_| "凭证库锁异常".to_string())?;
            self.read_live_auth_unlocked()
        };
        let Some(live_val) = live else {
            return Err(format!(
                "当前未检测到有效的登录凭证文件: {}",
                self.live_auth_path().display()
            ));
        };
        let has_alias = alias.map(str::trim).is_some_and(|s| !s.is_empty());
        self.save_auth(&live_val, alias, notes, None, !has_alias)
    }

    pub fn import_auth_file(
        &self,
        path: &Path,
        alias: Option<&str>,
        notes: Option<&str>,
    ) -> Result<(AccountRecord, bool), String> {
        if !path.is_file() {
            return Err(format!("文件不存在: {}", path.display()));
        }
        let text = fs::read_to_string(path).map_err(|e| format!("读取文件失败: {e}"))?;
        let val: Value =
            serde_json::from_str(&text).map_err(|e| format!("auth.json JSON 解析失败: {e}"))?;
        let has_alias = alias.map(str::trim).is_some_and(|s| !s.is_empty());
        self.save_auth(&val, alias, notes, None, !has_alias)
    }

    fn sync_live_auth_unlocked(&self) -> Result<LiveAuthStatus, String> {
        let Some(live) = self.read_live_auth_unlocked() else {
            return Ok(LiveAuthStatus::default());
        };
        let live_id = extract_auth_identity(&live)?;
        let mut index = self.load_index_unlocked()?;
        let pos = index
            .accounts
            .iter()
            .position(|a| a.id == live_id.identity_key);
        let mut synced_newer = false;

        if let Some(i) = pos {
            let matched = &mut index.accounts[i];
            if is_live_auth_newer(
                &live_id,
                matched.token_fingerprint.as_deref(),
                matched.last_refresh.as_deref(),
                matched.access_token_exp,
            ) {
                self.write_sealed_auth_unlocked(&live_id.identity_key, &live)?;
                if live_id.email.is_some() {
                    matched.email = live_id.email.clone();
                }
                if live_id.plan_type.is_some() {
                    matched.plan_type = live_id.plan_type.clone();
                }
                matched.access_token_exp = live_id.access_token_exp;
                matched.last_refresh = live_id.last_refresh.clone();
                matched.token_fingerprint = Some(live_id.token_fingerprint.clone());
                matched.updated_at = Some(utc_now_iso());
                self.save_index_unlocked(&index)?;
                synced_newer = true;
            }
        }

        let acct_short = live_id
            .account_id
            .as_deref()
            .map(|s| s.chars().take(8).collect::<String>())
            .filter(|s| !s.is_empty());

        Ok(LiveAuthStatus {
            present: true,
            matched_id: pos.map(|i| index.accounts[i].id.clone()),
            unsaved: pos.is_none(),
            synced_newer,
            masked_email: Some(mask_email(live_id.email.as_deref())),
            email: live_id.email,
            plan_type: live_id.plan_type,
            account_id_short: acct_short,
            auth_mode: Some(live_id.auth_mode),
        })
    }

    pub fn sync_live_auth(&self) -> Result<LiveAuthStatus, String> {
        let _guard = self.lock.lock().map_err(|_| "凭证库锁异常".to_string())?;
        self.sync_live_auth_unlocked()
    }

    pub fn update_profile_auth_if_refreshed(
        &self,
        profile_id: &str,
        refreshed_auth: &Value,
        also_update_live_if_active: bool,
    ) -> Result<bool, String> {
        let validated = validate_auth_value(refreshed_auth)?;
        let new_id = extract_auth_identity(&validated)?;

        let _guard = self.lock.lock().map_err(|_| "凭证库锁异常".to_string())?;
        let mut index = self.load_index_unlocked()?;
        let Some(target) = index.accounts.iter_mut().find(|a| a.id == profile_id) else {
            return Ok(false);
        };
        if target.token_fingerprint.as_deref() == Some(new_id.token_fingerprint.as_str()) {
            return Ok(false);
        }

        self.write_sealed_auth_unlocked(profile_id, &validated)?;
        if new_id.email.is_some() {
            target.email = new_id.email.clone();
        }
        if new_id.plan_type.is_some() {
            target.plan_type = new_id.plan_type.clone();
        }
        target.access_token_exp = new_id.access_token_exp;
        target.last_refresh = new_id.last_refresh.clone();
        target.token_fingerprint = Some(new_id.token_fingerprint.clone());
        target.updated_at = Some(utc_now_iso());
        self.save_index_unlocked(&index)?;

        if also_update_live_if_active {
            if let Some(live) = self.read_live_auth_unlocked() {
                if let Ok(live_id) = extract_auth_identity(&live) {
                    if live_id.identity_key == profile_id
                        && is_live_auth_newer(
                            &new_id,
                            Some(&live_id.token_fingerprint),
                            live_id.last_refresh.as_deref(),
                            live_id.access_token_exp,
                        )
                    {
                        atomic_write_json(&self.live_auth_path(), &validated)?;
                    }
                }
            }
        }
        Ok(true)
    }

    pub fn update_quota(
        &self,
        profile_id: &str,
        quota: QuotaSnapshot,
        email: Option<&str>,
        plan_type: Option<&str>,
    ) -> Result<(), String> {
        let _guard = self.lock.lock().map_err(|_| "凭证库锁异常".to_string())?;
        let mut index = self.load_index_unlocked()?;
        let Some(target) = index.accounts.iter_mut().find(|a| a.id == profile_id) else {
            return Ok(());
        };
        if let Some(em) = email.filter(|s| !s.trim().is_empty()) {
            target.email = Some(em.trim().to_string());
        }
        if let Some(pt) = plan_type
            .or(quota.plan_type.as_deref())
            .filter(|s| !s.trim().is_empty())
        {
            target.plan_type = Some(pt.trim().to_lowercase());
        }
        target.quota = Some(quota);
        target.updated_at = Some(utc_now_iso());
        self.save_index_unlocked(&index)
    }

    pub fn update_profile_meta(
        &self,
        profile_id: &str,
        alias: Option<&str>,
        notes: Option<&str>,
    ) -> Result<(), String> {
        let _guard = self.lock.lock().map_err(|_| "凭证库锁异常".to_string())?;
        let mut index = self.load_index_unlocked()?;
        let target = index
            .accounts
            .iter_mut()
            .find(|a| a.id == profile_id)
            .ok_or_else(|| format!("未找到账号: {profile_id}"))?;
        if let Some(al) = alias {
            let clean = al.trim();
            if clean.is_empty() {
                return Err("账号别名不能为空".to_string());
            }
            target.alias = clean.to_string();
        }
        if let Some(n) = notes {
            target.notes = n.trim().to_string();
        }
        target.updated_at = Some(utc_now_iso());
        self.save_index_unlocked(&index)
    }

    pub fn delete_profile(&self, profile_id: &str) -> Result<AccountRecord, String> {
        let mut cache = self.lock.lock().map_err(|_| "凭证库锁异常".to_string())?;
        let mut index = self.load_index_unlocked()?;
        let pos = index
            .accounts
            .iter()
            .position(|a| a.id == profile_id)
            .ok_or_else(|| format!("未找到账号: {profile_id}"))?;
        let removed = index.accounts.remove(pos);
        self.save_index_unlocked(&index)?;
        cache.remove(profile_id);
        let cred = self.cred_path(profile_id);
        if cred.exists() {
            let _ = fs::remove_file(cred);
        }
        Ok(removed)
    }

    pub fn get_settings(&self) -> Result<VaultSettings, String> {
        let _guard = self.lock.lock().map_err(|_| "凭证库锁异常".to_string())?;
        Ok(self.load_index_unlocked()?.settings)
    }

    pub fn update_settings(&self, mutator: impl FnOnce(&mut VaultSettings)) -> Result<VaultSettings, String> {
        let _guard = self.lock.lock().map_err(|_| "凭证库锁异常".to_string())?;
        let mut index = self.load_index_unlocked()?;
        mutator(&mut index.settings);
        self.save_index_unlocked(&index)?;
        Ok(index.settings)
    }

    pub fn resolve_profile(&self, query: &str) -> Result<AccountRecord, String> {
        let q = query.trim();
        if q.is_empty() {
            return Err("请提供账号名称、邮箱或序号".to_string());
        }
        let _guard = self.lock.lock().map_err(|_| "凭证库锁异常".to_string())?;
        let accounts = self.load_index_unlocked()?.accounts;

        if q.chars().all(|c| c.is_ascii_digit()) {
            if let Ok(num) = q.parse::<usize>() {
                if num >= 1 && num <= accounts.len() {
                    return Ok(accounts[num - 1].clone());
                }
            }
        }

        let ql = q.to_lowercase();
        for a in &accounts {
            if a.id == q
                || a.alias.to_lowercase() == ql
                || a.email.as_deref().unwrap_or("").to_lowercase() == ql
            {
                return Ok(a.clone());
            }
        }

        let matches: Vec<&AccountRecord> = accounts
            .iter()
            .filter(|a| {
                a.id.starts_with(&ql)
                    || a.alias.to_lowercase().contains(&ql)
                    || a.email.as_deref().unwrap_or("").to_lowercase().contains(&ql)
            })
            .collect();
        match matches.len() {
            1 => Ok(matches[0].clone()),
            0 => Err(format!("未找到账号: {query}")),
            _ => {
                let names: Vec<&str> = matches.iter().map(|m| m.alias.as_str()).collect();
                Err(format!("匹配到多个账号 ({})，请提供更精确的名称", names.join(", ")))
            }
        }
    }

    pub fn switch_to(&self, profile_id: &str) -> Result<(AccountRecord, Option<String>, String), String> {
        let _guard = self.lock.lock().map_err(|_| "凭证库锁异常".to_string())?;
        let _ = self.sync_live_auth_unlocked();
        let mut index = self.load_index_unlocked()?;
        let pos = index
            .accounts
            .iter()
            .position(|a| a.id == profile_id)
            .ok_or_else(|| format!("未找到账号: {profile_id}"))?;

        let auth_payload = self.read_sealed_auth_unlocked(profile_id)?;
        let backup = self.backup_live_auth_unlocked("pre_switch")?;
        let live_path = self.live_auth_path();
        atomic_write_json(&live_path, &auth_payload)?;

        index.accounts[pos].last_switched_at = Some(utc_now_iso());
        let switched = index.accounts[pos].clone();
        self.save_index_unlocked(&index)?;

        Ok((
            switched,
            backup.map(|p| p.to_string_lossy().to_string()),
            live_path.to_string_lossy().to_string(),
        ))
    }

    pub fn list_account_ids(&self) -> Result<Vec<String>, String> {
        let _guard = self.lock.lock().map_err(|_| "凭证库锁异常".to_string())?;
        Ok(self
            .load_index_unlocked()?
            .accounts
            .into_iter()
            .map(|a| a.id)
            .collect())
    }

    fn subscription_unlocked(
        &self,
        id: &str,
        cache: &mut HashMap<String, CachedSubscription>,
    ) -> Option<Subscription> {
        if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let modified = fs::metadata(self.cred_path(id))
            .and_then(|m| m.modified())
            .ok()?;
        let previous = cache.get(id);
        if let Some(entry) = previous.filter(|c| c.modified == modified) {
            return Some(entry.period);
        }
        let period = Subscription::from_auth(&self.read_sealed_auth_unlocked(id).ok()?);
        let entry = CachedSubscription::new(modified, period, previous);
        cache.insert(id.to_owned(), entry);
        Some(period)
    }

    /// The timer uses only the in-memory dates, even when automatic quota checks are off.
    pub fn take_subscription_reminder(&self, now: i64) -> Option<String> {
        let mut cache = self.lock.lock().ok()?;
        let mut due = cache.values_mut().filter_map(|c| c.take_reminder(now));
        let mut days = due.next()?;
        let mut count = 1;
        for threshold in due {
            count += 1;
            days = days.min(threshold);
        }
        let window = if days == 1 { "24 小时".into() } else { format!("{days} 天") };
        let first = if count > 1 { "，最早" } else { "" };
        Some(format!("按凭证记录，{count} 个账号的订阅{first}将在 {window}内到期。打开切换台查看详情。"))
    }

    pub fn build_dashboard_state(&self, desktop: DesktopAppStatus) -> Result<DashboardState, String> {
        let mut cache = self.lock.lock().map_err(|_| "凭证库锁异常".to_string())?;
        let live_auth = self.sync_live_auth_unlocked()?;
        let index = self.load_index_unlocked()?;
        let now_ts = now_unix_secs();
        let active_id = live_auth.matched_id.clone();

        let ids: HashSet<_> = index.accounts.iter().map(|a| a.id.as_str()).collect();
        cache.retain(|id, _| ids.contains(id.as_str()));
        let items: Vec<AccountView> = index
            .accounts
            .iter()
            .map(|a| {
                let status = compute_quota_status(a.quota.as_ref(), Some(now_ts));
                let subscription = self.subscription_unlocked(&a.id, &mut cache).unwrap_or_else(|| {
                    cache.remove(&a.id);
                    Subscription::default()
                });
                AccountView {
                    id: a.id.clone(),
                    alias: if a.alias.trim().is_empty() {
                        "未命名账号".to_string()
                    } else {
                        a.alias.clone()
                    },
                    notes: a.notes.clone(),
                    masked_email: mask_email(a.email.as_deref()),
                    email: a.email.clone(),
                    plan_type: a
                        .plan_type
                        .clone()
                        .unwrap_or_else(|| "unknown".to_string()),
                    auth_mode: a.auth_mode.clone(),
                    is_active: active_id.as_deref() == Some(a.id.as_str()),
                    subscription,
                    quota: a.quota.clone(),
                    status,
                }
            })
            .collect();

        let best_any = select_best_from_views(&items, false);
        let best_other = select_best_from_views(&items, true);
        let recommended_id = best_other
            .as_ref()
            .map(|a| a.id.clone())
            .or_else(|| best_any.as_ref().map(|a| a.id.clone()));

        Ok(DashboardState {
            accounts: items,
            active_id,
            recommended_id,
            best_any_id: best_any.map(|a| a.id),
            live_auth,
            settings: index.settings,
            dpapi_enabled: is_dpapi_active(),
            vault_dir: self.vault_dir.to_string_lossy().to_string(),
            codex_auth_path: self.live_auth_path().to_string_lossy().to_string(),
            desktop,
        })
    }

    pub fn pick_best_account(&self, exclude_active: bool) -> Result<Option<AccountView>, String> {
        let state = self.build_dashboard_state(DesktopAppStatus::default())?;
        Ok(select_best_from_views(&state.accounts, exclude_active))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn subscription_view_leaves_saved_account_untouched() {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
        let tmp = std::env::temp_dir().join(format!("csw_dates_{}", std::process::id()));
        let vault = AccountVault::new(Some(tmp.join("vault")), Some(tmp.join("codex"))).unwrap();
        let payload = json!({"https://api.openai.com/auth": {
            "chatgpt_subscription_active_start": 1797408000,
            "chatgpt_subscription_active_until": 1800000000
        }});
        let token = format!("demo.{}.invalid", URL_SAFE_NO_PAD.encode(payload.to_string()));
        let auth = json!({"auth_mode":"chatgpt","tokens":{
            "account_id":"demo", "access_token":token, "refresh_token":"demo-only"
        }});
        let (record, _) = vault.save_auth(&auth, Some("Example"), None, None, false).unwrap();
        let path = vault.cred_path(&record.id);
        let index = fs::read(&vault.index_path).unwrap();
        let sealed = fs::read(&path).unwrap();
        let read = || vault.build_dashboard_state(DesktopAppStatus::default()).unwrap();
        let state = read();
        assert_eq!(state.accounts[0].subscription.start, Some(1797408000));
        assert_eq!(state.accounts[0].subscription.until, Some(1800000000));
        let view = serde_json::to_string(&state).unwrap();
        assert!(!view.contains(&token) && !view.contains("demo-only"));
        let message = vault.take_subscription_reminder(1799900000).unwrap();
        assert!(message.contains("3 天") && !message.contains("Example"));
        assert_eq!(read().accounts[0].subscription, state.accounts[0].subscription);
        assert!(vault.take_subscription_reminder(1799900000).is_none());
        assert_eq!(index, fs::read(&vault.index_path).unwrap());
        assert_eq!(sealed, fs::read(&path).unwrap());
        assert_eq!(fs::read_dir(&vault.backups_dir).unwrap().count(), 0);

        fs::remove_file(path).unwrap();
        assert_eq!(read().accounts[0].subscription, Subscription::default());
        assert!(vault.take_subscription_reminder(1799999999).is_none());
        fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn vault_save_switch_delete_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("csw_rs_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let vault_dir = tmp.join("vault");
        let codex_home = tmp.join("codex");
        fs::create_dir_all(&codex_home).unwrap();

        let vault = AccountVault::new(Some(vault_dir), Some(codex_home.clone())).unwrap();
        let auth1 = json!({
            "auth_mode": "chatgpt",
            "tokens": {
                "access_token": "h.eyJlbWFpbCI6ImExQGV4YW1wbGUuY29tIiwiZXhwIjoxOTk5OTk5OTk5fQ.s",
                "refresh_token": "rt_1",
                "account_id": "acct_one"
            }
        });
        let auth2 = json!({
            "auth_mode": "chatgpt",
            "tokens": {
                "access_token": "h.eyJlbWFpbCI6ImEyQGV4YW1wbGUuY29tIiwiZXhwIjoxOTk5OTk5OTk5fQ.s",
                "refresh_token": "rt_2",
                "account_id": "acct_two"
            }
        });

        let (rec1, c1) = vault.save_auth(&auth1, Some("主号"), Some("测试1"), None, false).unwrap();
        let (rec2, c2) = vault.save_auth(&auth2, Some("备号"), None, None, false).unwrap();
        assert!(c1 && c2);
        assert_eq!(rec1.alias, "主号");

        let (sw, _, _) = vault.switch_to(&rec2.id).unwrap();
        assert_eq!(sw.id, rec2.id);

        let st = vault.build_dashboard_state(DesktopAppStatus::default()).unwrap();
        assert_eq!(st.active_id.as_deref(), Some(rec2.id.as_str()));
        assert_eq!(st.accounts.len(), 2);

        vault.delete_profile(&rec1.id).unwrap();
        assert_eq!(vault.list_account_ids().unwrap().len(), 1);
        let _ = fs::remove_dir_all(&tmp);
    }
}
