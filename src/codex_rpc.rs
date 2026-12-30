//! Official Codex `app-server --stdio` JSON-RPC client for concurrent quota polling
//! and isolated OAuth / Device-Code login flows.

use crate::jwt_meta::extract_auth_identity;
use crate::models::{
    CreditsInfo, ExtraBucket, LoginPhase, LoginSessionView, QuotaSnapshot, RateWindow,
    ResetCreditItem, ResetCreditsInfo,
};
use crate::paths::{extract_minimal_codex_config, find_codex_executable};
use crate::vault::{compute_quota_status, now_unix_secs, AccountVault};
use serde_json::{json, Map, Value};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn make_temp_dir(prefix: &str) -> Result<PathBuf, String> {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let ts = now_unix_secs();
    let dir = std::env::temp_dir().join(format!("{prefix}{pid}_{ts}_{seq}"));
    fs::create_dir_all(&dir).map_err(|e| format!("创建临时隔离目录失败: {e}"))?;
    Ok(dir)
}

fn normalize_window(raw: Option<&Value>) -> Option<RateWindow> {
    let obj = raw?.as_object()?;
    let used = obj.get("usedPercent")?.as_f64()?;
    let used_int = (used.round() as i32).clamp(0, 100);
    let rem_int = (100 - used_int).clamp(0, 100);
    let window_mins = obj
        .get("windowDurationMins")
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)));
    let resets_at = obj
        .get("resetsAt")
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)));
    Some(RateWindow {
        used_percent: used_int,
        remaining_percent: rem_int,
        window_mins,
        resets_at,
    })
}

pub fn normalize_rate_limits_response(result: &Value, fetched_at: Option<i64>) -> QuotaSnapshot {
    let ts = fetched_at.unwrap_or_else(now_unix_secs);
    let rl = result.get("rateLimits").and_then(Value::as_object);
    let primary = normalize_window(rl.and_then(|m| m.get("primary")));
    let secondary = normalize_window(rl.and_then(|m| m.get("secondary")));
    let main_limit_id = rl
        .and_then(|m| m.get("limitId"))
        .and_then(Value::as_str)
        .unwrap_or("codex")
        .to_string();

    let mut extra_buckets = Vec::new();
    if let Some(by_id) = result.get("rateLimitsByLimitId").and_then(Value::as_object) {
        for (bucket_key, snap_val) in by_id {
            let Some(snap) = snap_val.as_object() else {
                continue;
            };
            let lid = snap
                .get("limitId")
                .and_then(Value::as_str)
                .unwrap_or(bucket_key.as_str());
            if lid == main_limit_id {
                continue;
            }
            let label = snap
                .get("limitName")
                .and_then(Value::as_str)
                .or_else(|| snap.get("normalModelSlug").and_then(Value::as_str))
                .unwrap_or(lid)
                .to_string();
            extra_buckets.push(ExtraBucket {
                limit_id: lid.to_string(),
                label,
                primary: normalize_window(snap.get("primary")),
                secondary: normalize_window(snap.get("secondary")),
                rate_limit_reached_type: snap
                    .get("rateLimitReachedType")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            });
        }
    }

    let credits = rl
        .and_then(|m| m.get("credits"))
        .and_then(Value::as_object)
        .map(|c| CreditsInfo {
            has_credits: c.get("hasCredits").and_then(Value::as_bool).unwrap_or(false),
            unlimited: c.get("unlimited").and_then(Value::as_bool).unwrap_or(false),
            balance: c.get("balance").cloned(),
        });

    let reset_credits = result
        .get("rateLimitResetCredits")
        .and_then(Value::as_object)
        .map(|rc| {
            let avail = rc
                .get("availableCount")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            let mut items = Vec::new();
            if let Some(arr) = rc.get("credits").and_then(Value::as_array) {
                for item in arr {
                    if let Some(obj) = item.as_object() {
                        if obj.get("status").and_then(Value::as_str) == Some("available") {
                            items.push(ResetCreditItem {
                                id: obj.get("id").and_then(Value::as_str).map(str::to_string),
                                title: obj.get("title").and_then(Value::as_str).map(str::to_string),
                                description: obj
                                    .get("description")
                                    .and_then(Value::as_str)
                                    .map(str::to_string),
                                expires_at: obj.get("expiresAt").and_then(Value::as_i64),
                            });
                        }
                    }
                }
            }
            ResetCreditsInfo {
                available_count: avail,
                items,
            }
        });

    let plan_type = rl
        .and_then(|m| m.get("planType"))
        .and_then(Value::as_str)
        .map(|s| s.to_lowercase());

    let mut snap = QuotaSnapshot {
        fetched_at: ts,
        ok: true,
        error: None,
        error_kind: None,
        ordinary_usage_allowed: result.get("ordinaryUsageAllowed").and_then(Value::as_bool),
        plan_type,
        limit_id: Some(main_limit_id),
        primary,
        secondary,
        extra_buckets,
        credits,
        reset_credits,
        rate_limit_reached_type: rl
            .and_then(|m| m.get("rateLimitReachedType"))
            .and_then(Value::as_str)
            .map(str::to_string),
        spend_control_reached: rl
            .and_then(|m| m.get("spendControlReached"))
            .and_then(Value::as_bool),
        status: None,
        extra: Map::new(),
    };
    snap.status = Some(compute_quota_status(Some(&snap), Some(ts)));
    snap
}

pub fn make_error_quota(message: &str, error_kind: &str) -> QuotaSnapshot {
    let ts = now_unix_secs();
    let mut snap = QuotaSnapshot {
        fetched_at: ts,
        ok: false,
        error: Some(message.to_string()),
        error_kind: Some(error_kind.to_string()),
        ordinary_usage_allowed: None,
        plan_type: None,
        limit_id: None,
        primary: None,
        secondary: None,
        extra_buckets: Vec::new(),
        credits: None,
        reset_credits: None,
        rate_limit_reached_type: None,
        spend_control_reached: None,
        status: None,
        extra: Map::new(),
    };
    snap.status = Some(compute_quota_status(Some(&snap), Some(ts)));
    snap
}

pub fn classify_error_kind(msg: &str) -> &'static str {
    let low = msg.to_lowercase();
    for k in [
        "401",
        "403",
        "unauthorized",
        "unauthenticated",
        "login",
        "token",
        "refresh",
        "expired",
        "revoked",
    ] {
        if low.contains(k) {
            return "auth";
        }
    }
    for k in [
        "timeout", "timed out", "connect", "dns", "network", "proxy", "tls", "ssl", "eof",
    ] {
        if low.contains(k) {
            return "network";
        }
    }
    "other"
}

struct AppServerProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: Receiver<Option<Value>>,
    stderr_lines: Arc<Mutex<Vec<String>>>,
    next_id: u64,
}

impl AppServerProcess {
    fn spawn(codex_home: &Path) -> Result<Self, String> {
        let exe = find_codex_executable().ok_or_else(|| {
            "未找到 Codex 桌面端自带的 CLI 或独立 CLI。请安装或更新 Windows 版 Codex 桌面端，或将独立 Codex CLI 加入 PATH。".to_string()
        })?;

        let is_cmd = exe
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"));

        let mut cmd = if cfg!(windows) && is_cmd {
            let mut c = Command::new("cmd.exe");
            c.args(["/C", &exe.to_string_lossy(), "app-server", "--stdio"]);
            c
        } else {
            let mut c = Command::new(&exe);
            c.args(["app-server", "--stdio"]);
            c
        };

        cmd.env("CODEX_HOME", codex_home)
            .env("NO_COLOR", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("启动 codex app-server 失败: {e}"))?;

        let stdin = child.stdin.take();
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "无法获取 codex app-server stdout".to_string())?;
        let stderr = child.stderr.take();

        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                let s = line.trim();
                if s.is_empty() {
                    continue;
                }
                if let Ok(val) = serde_json::from_str::<Value>(s) {
                    if val.is_object() && tx.send(Some(val)).is_err() {
                        break;
                    }
                }
            }
            let _ = tx.send(None);
        });

        let stderr_lines = Arc::new(Mutex::new(Vec::new()));
        if let Some(se) = stderr {
            let buf = Arc::clone(&stderr_lines);
            thread::spawn(move || {
                let reader = BufReader::new(se);
                for line in reader.lines().map_while(Result::ok) {
                    let s = line.trim().to_string();
                    if !s.is_empty() {
                        if let Ok(mut guard) = buf.lock() {
                            if guard.len() < 40 {
                                guard.push(s);
                            }
                        }
                    }
                }
            });
        }

        Ok(Self {
            child,
            stdin,
            rx,
            stderr_lines,
            next_id: 1,
        })
    }

    fn stderr_tail(&self) -> String {
        if let Ok(guard) = self.stderr_lines.lock() {
            let start = guard.len().saturating_sub(3);
            return guard[start..].join("; ");
        }
        String::new()
    }

    fn send_json(&mut self, payload: &Value) -> Result<(), String> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| "Codex app-server 连接已关闭".to_string())?;
        let line = serde_json::to_string(payload).map_err(|e| e.to_string())?;
        writeln!(stdin, "{line}").map_err(|e| format!("发送 RPC 失败: {e}"))?;
        stdin.flush().map_err(|e| format!("刷新 RPC 缓冲失败: {e}"))?;
        Ok(())
    }

    fn send_notification(&mut self, method: &str, params: Value) -> Result<(), String> {
        self.send_json(&json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        }))
    }

    fn request(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let req_id = self.next_id;
        self.next_id += 1;
        self.send_json(&json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "method": method,
            "params": params,
        }))?;

        let deadline = Instant::now() + timeout;
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err(format!("请求 `{method}` 超时（{}s）", timeout.as_secs()));
            }
            let wait = (deadline - now).min(Duration::from_millis(400));
            match self.rx.recv_timeout(wait) {
                Ok(Some(msg)) => {
                    if msg.get("id").and_then(Value::as_u64) == Some(req_id) {
                        if let Some(err) = msg.get("error").filter(|v| !v.is_null()) {
                            let err_msg = err
                                .get("message")
                                .and_then(Value::as_str)
                                .map(str::to_string)
                                .unwrap_or_else(|| err.to_string());
                            return Err(err_msg);
                        }
                        return Ok(msg.get("result").cloned().unwrap_or_else(|| json!({})));
                    }
                }
                Ok(None) => {
                    let detail = self.stderr_tail();
                    return Err(format!(
                        "Codex app-server 连接中断: {}",
                        if detail.is_empty() { "EOF" } else { &detail }
                    ));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if let Ok(Some(status)) = self.child.try_wait() {
                        let detail = self.stderr_tail();
                        return Err(format!(
                            "Codex app-server 异常退出: {}",
                            if detail.is_empty() {
                                status.to_string()
                            } else {
                                detail
                            }
                        ));
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("Codex app-server 通道已断开".to_string());
                }
            }
        }
    }

    fn wait_notification(
        &mut self,
        method: &str,
        timeout: Duration,
        cancel_flag: &AtomicBool,
    ) -> Result<Value, String> {
        let deadline = Instant::now() + timeout;
        loop {
            if cancel_flag.load(Ordering::Relaxed) {
                return Err("登录已取消".to_string());
            }
            let now = Instant::now();
            if now >= deadline {
                return Err("等待登录超时，请重试".to_string());
            }
            let wait = (deadline - now).min(Duration::from_millis(350));
            match self.rx.recv_timeout(wait) {
                Ok(Some(msg)) => {
                    if msg.get("method").and_then(Value::as_str) == Some(method) {
                        return Ok(msg.get("params").cloned().unwrap_or_else(|| json!({})));
                    }
                }
                Ok(None) => {
                    let detail = self.stderr_tail();
                    return Err(format!(
                        "登录进程连接中断: {}",
                        if detail.is_empty() { "EOF" } else { &detail }
                    ));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if let Ok(Some(status)) = self.child.try_wait() {
                        let detail = self.stderr_tail();
                        return Err(format!(
                            "登录进程提前退出: {}",
                            if detail.is_empty() {
                                status.to_string()
                            } else {
                                detail
                            }
                        ));
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("登录进程通道已断开".to_string());
                }
            }
        }
    }

    fn initialize(&mut self) -> Result<(), String> {
        self.request(
            "initialize",
            json!({
                "clientInfo": {
                    "name": "codex-switcher-rs",
                    "title": "Codex Switcher (Rust Native)",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "capabilities": { "experimentalApi": true }
            }),
            Duration::from_secs(15),
        )?;
        self.send_notification("initialized", json!({}))
    }

    fn close(&mut self) {
        self.stdin = None;
        let deadline = Instant::now() + Duration::from_millis(1200);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            thread::sleep(Duration::from_millis(80));
        }
        let pid = self.child.id();
        let _ = self.child.kill();
        #[cfg(windows)]
        {
            // Ensure cmd.exe child tree (node/codex) is fully cleaned up on Windows
            let mut tk = Command::new("taskkill");
            tk.args(["/PID", &pid.to_string(), "/T", "/F"]);
            tk.creation_flags(CREATE_NO_WINDOW);
            let _ = tk.output();
        }
        let _ = self.child.wait();
    }
}

impl Drop for AppServerProcess {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
#[test]
#[ignore = "Requires the Windows Codex desktop package"]
fn desktop_cli_initializes_with_an_empty_home() {
    let root = crate::win32::codex_desktop_dir().expect("Codex desktop package");
    assert_eq!(
        find_codex_executable(),
        Some(root.join(r"app\resources\codex.exe"))
    );
    let home = make_temp_dir("codex_sw_test_").unwrap();
    let result = AppServerProcess::spawn(&home).and_then(|mut client| client.initialize());
    fs::remove_dir_all(home).unwrap();
    result.unwrap();
}

pub struct ProbeResult {
    pub quota: QuotaSnapshot,
    pub email: Option<String>,
    pub plan_type: Option<String>,
    pub refreshed_auth: Option<Value>,
}

pub fn probe_auth_quota(
    auth_data: &Value,
    codex_home_config_source: Option<&Path>,
    force_refresh_token: bool,
) -> ProbeResult {
    let identity = match extract_auth_identity(auth_data) {
        Ok(id) => id,
        Err(e) => {
            return ProbeResult {
                quota: make_error_quota(&e, "auth"),
                email: None,
                plan_type: None,
                refreshed_auth: None,
            };
        }
    };

    if identity.auth_mode == "apikey" {
        return ProbeResult {
            quota: make_error_quota("API Key 模式无 5 小时订阅额度窗口", "other"),
            email: identity.email,
            plan_type: Some("apikey".to_string()),
            refreshed_auth: None,
        };
    }

    let tmp_dir = match make_temp_dir("codex_sw_probe_") {
        Ok(d) => d,
        Err(e) => {
            return ProbeResult {
                quota: make_error_quota(&e, "other"),
                email: None,
                plan_type: None,
                refreshed_auth: None,
            };
        }
    };

    let result = (|| -> Result<ProbeResult, String> {
        let auth_file = tmp_dir.join("auth.json");
        let auth_text = serde_json::to_string_pretty(auth_data).map_err(|e| e.to_string())?;
        fs::write(&auth_file, auth_text).map_err(|e| format!("写入隔离 auth.json 失败: {e}"))?;
        fs::write(
            tmp_dir.join("config.toml"),
            extract_minimal_codex_config(codex_home_config_source),
        )
        .map_err(|e| format!("写入隔离 config.toml 失败: {e}"))?;

        let now = now_unix_secs();
        let should_refresh = force_refresh_token
            || identity
                .access_token_exp
                .is_some_and(|exp| exp <= now + 180);

        let timeout = Duration::from_secs(25);
        let mut client = AppServerProcess::spawn(&tmp_dir)?;
        client.initialize()?;

        let mut email: Option<String> = None;
        let mut plan_type: Option<String> = None;

        let extract_acc = |resp: &Value, email: &mut Option<String>, plan: &mut Option<String>| {
            if let Some(acc) = resp.get("account").and_then(Value::as_object) {
                if acc.get("type").and_then(Value::as_str) == Some("chatgpt") {
                    if let Some(em) = acc.get("email").and_then(Value::as_str) {
                        *email = Some(em.to_string());
                    }
                    if let Some(pt) = acc.get("planType").and_then(Value::as_str) {
                        *plan = Some(pt.to_lowercase());
                    }
                }
            }
        };

        let acc_resp = client.request("account/read", json!({ "refreshToken": should_refresh }), timeout)?;
        extract_acc(&acc_resp, &mut email, &mut plan_type);

        let rl_resp = match client.request("account/rateLimits/read", Value::Null, timeout) {
            Ok(r) => r,
            Err(err) if !should_refresh && classify_error_kind(&err) == "auth" => {
                let acc2 = client.request("account/read", json!({ "refreshToken": true }), timeout)?;
                extract_acc(&acc2, &mut email, &mut plan_type);
                client.request("account/rateLimits/read", Value::Null, timeout)?
            }
            Err(err) => return Err(err),
        };

        let quota = normalize_rate_limits_response(&rl_resp, None);
        client.close();

        let mut refreshed_auth = None;
        if let Ok(updated_text) = fs::read_to_string(&auth_file) {
            if let Ok(updated_val) = serde_json::from_str::<Value>(&updated_text) {
                if let Ok(updated_id) = extract_auth_identity(&updated_val) {
                    if updated_id.token_fingerprint != identity.token_fingerprint {
                        refreshed_auth = Some(updated_val);
                    }
                }
            }
        }

        Ok(ProbeResult {
            quota,
            email,
            plan_type,
            refreshed_auth,
        })
    })();

    let _ = fs::remove_dir_all(&tmp_dir);

    match result {
        Ok(r) => r,
        Err(msg) => {
            let kind = classify_error_kind(&msg);
            ProbeResult {
                quota: make_error_quota(&msg, kind),
                email: None,
                plan_type: None,
                refreshed_auth: None,
            }
        }
    }
}

pub fn refresh_account_quota(
    vault: &AccountVault,
    profile_id: &str,
    force_refresh_token: bool,
) -> Result<QuotaSnapshot, String> {
    let _ = vault.sync_live_auth();
    let auth_data = vault.read_sealed_auth(profile_id)?;
    let probe = probe_auth_quota(
        &auth_data,
        vault.codex_home.as_deref(),
        force_refresh_token,
    );
    if let Some(ref refreshed) = probe.refreshed_auth {
        let _ = vault.update_profile_auth_if_refreshed(profile_id, refreshed, true);
    }
    vault.update_quota(
        profile_id,
        probe.quota.clone(),
        probe.email.as_deref(),
        probe.plan_type.as_deref(),
    )?;
    Ok(probe.quota)
}

/// Concurrently refresh all vaulted accounts (up to `max_workers` in parallel),
/// invoking `on_each_done(profile_id, completed_count, total_count)` immediately as each finishes
/// so the native UI updates row-by-row in real time!
pub fn refresh_all_accounts_streaming<F>(
    vault: Arc<AccountVault>,
    max_workers: usize,
    on_each_done: F,
) where
    F: Fn(&str, usize, usize) + Send + Sync + 'static,
{
    let ids = match vault.list_account_ids() {
        Ok(list) => list,
        Err(_) => return,
    };
    let total = ids.len();
    if total == 0 {
        return;
    }

    let queue = Arc::new(Mutex::new(ids));
    let done_count = Arc::new(AtomicU64::new(0));
    let callback = Arc::new(on_each_done);
    let worker_count = max_workers.max(1).min(total);

    let mut handles = Vec::with_capacity(worker_count);
    for _ in 0..worker_count {
        let q = Arc::clone(&queue);
        let v = Arc::clone(&vault);
        let dc = Arc::clone(&done_count);
        let cb = Arc::clone(&callback);
        handles.push(thread::spawn(move || loop {
            let next_id = {
                let mut guard = match q.lock() {
                    Ok(g) => g,
                    Err(_) => break,
                };
                if guard.is_empty() {
                    break;
                }
                guard.remove(0)
            };
            if let Err(err) = refresh_account_quota(&v, &next_id, false) {
                let snap = make_error_quota(&err, classify_error_kind(&err));
                let _ = v.update_quota(&next_id, snap, None, None);
            }
            let finished = dc.fetch_add(1, Ordering::SeqCst) as usize + 1;
            cb(&next_id, finished, total);
        }));
    }

    for h in handles {
        let _ = h.join();
    }
}

fn update_login_state(
    state: &Mutex<LoginSessionView>,
    session_id: &str,
    update: impl FnOnce(&mut LoginSessionView),
    notify: impl FnOnce(LoginSessionView),
) {
    let view = {
        let Ok(mut session) = state.lock() else {
            return;
        };
        if session.session_id != session_id {
            return;
        }
        update(&mut session);
        session.clone()
    };
    // Tray updates wait on the UI thread, which may already be resetting this session.
    notify(view);
}

#[test]
fn login_completion_allows_immediate_ui_reset() {
    let state = Mutex::new(LoginSessionView {
        session_id: "current".into(),
        phase: LoginPhase::Pending,
        ..Default::default()
    });
    update_login_state(
        &state,
        "previous",
        |_| panic!("stale login changed the active session"),
        |_| panic!("stale login notified the UI"),
    );
    update_login_state(
        &state,
        "current",
        |s| s.phase = LoginPhase::Completed,
        |view| {
            assert_eq!(view.phase, LoginPhase::Completed);
            let mut session = state
                .try_lock()
                .expect("UI reset blocked by login callback");
            *session = LoginSessionView::default();
        },
    );
    assert_eq!(state.lock().unwrap().phase, LoginPhase::Idle);
}

/// Manages an isolated OAuth or Device-Code login session without touching `~/.codex/auth.json`.
pub struct LoginSessionManager {
    vault: Arc<AccountVault>,
    state: Arc<Mutex<LoginSessionView>>,
    cancel_flag: Arc<Mutex<Option<Arc<AtomicBool>>>>,
}

impl LoginSessionManager {
    pub fn new(vault: Arc<AccountVault>) -> Self {
        Self {
            vault,
            state: Arc::new(Mutex::new(LoginSessionView::default())),
            cancel_flag: Arc::new(Mutex::new(None)),
        }
    }

    pub fn snapshot(&self) -> LoginSessionView {
        self.state
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn cancel(&self) {
        if let Ok(mut guard) = self.cancel_flag.lock() {
            if let Some(flag) = guard.take() {
                flag.store(true, Ordering::SeqCst);
            }
        }
        if let Ok(mut st) = self.state.lock() {
            if matches!(st.phase, LoginPhase::Starting | LoginPhase::Pending) {
                st.phase = LoginPhase::Cancelled;
                st.error = Some("登录已取消".to_string());
            }
        }
    }

    pub fn reset_to_idle(&self) {
        self.cancel();
        if let Ok(mut st) = self.state.lock() {
            *st = LoginSessionView::default();
        }
    }

    /// Starts a new isolated login flow on a background thread and notifies `on_update` on state changes.
    pub fn start<F>(
        &self,
        mode: String,
        alias: Option<String>,
        notes: Option<String>,
        on_update: F,
    ) where
        F: Fn(LoginSessionView) + Send + Sync + 'static,
    {
        self.cancel();

        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let session_id = format!("login_{seq}");
        let cancel_flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut g) = self.cancel_flag.lock() {
            *g = Some(Arc::clone(&cancel_flag));
        }

        let initial = LoginSessionView {
            session_id: session_id.clone(),
            mode: mode.clone(),
            phase: LoginPhase::Starting,
            ..Default::default()
        };
        if let Ok(mut st) = self.state.lock() {
            *st = initial.clone();
        }
        on_update(initial);

        let vault = Arc::clone(&self.vault);
        let state = Arc::clone(&self.state);

        thread::spawn(move || {
            let update_state = |f: &dyn Fn(&mut LoginSessionView)| {
                update_login_state(&state, &session_id, f, &on_update);
            };

            let tmp_dir = match make_temp_dir("codex_sw_login_") {
                Ok(d) => d,
                Err(e) => {
                    update_state(&|s| {
                        s.phase = LoginPhase::Failed;
                        s.error = Some(e.clone());
                    });
                    return;
                }
            };

            let run = (|| -> Result<(), String> {
                fs::write(
                    tmp_dir.join("config.toml"),
                    extract_minimal_codex_config(vault.codex_home.as_deref()),
                )
                .map_err(|e| format!("写入隔离配置失败: {e}"))?;

                let mut client = AppServerProcess::spawn(&tmp_dir)?;
                client.initialize()?;

                let resp = client
                    .request(
                        "account/login/start",
                        json!({ "type": mode }),
                        Duration::from_secs(20),
                    )
                    .map_err(|err| {
                        let low = err.to_lowercase();
                        if low.contains("1455") || low.contains("address already in use") {
                            "本地 OAuth 回调端口 1455 被占用，请关闭其他正在登录的 Codex 窗口，或改用「设备码登录」。"
                                .to_string()
                        } else {
                            err
                        }
                    })?;

                let login_id = resp
                    .get("loginId")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let auth_url = resp
                    .get("authUrl")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let verification_url = resp
                    .get("verificationUrl")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let user_code = resp
                    .get("userCode")
                    .and_then(Value::as_str)
                    .map(str::to_string);

                update_state(&|s| {
                    s.phase = LoginPhase::Pending;
                    s.login_id = login_id.clone();
                    s.auth_url = auth_url.clone();
                    s.verification_url = verification_url.clone();
                    s.user_code = user_code.clone();
                });

                let notif = match client.wait_notification(
                    "account/login/completed",
                    Duration::from_secs(300),
                    &cancel_flag,
                ) {
                    Ok(n) => n,
                    Err(e) => {
                        if let Some(ref lid) = login_id {
                            let _ = client.request(
                                "account/login/cancel",
                                json!({ "loginId": lid }),
                                Duration::from_secs(2),
                            );
                        }
                        client.close();
                        return Err(e);
                    }
                };

                if !notif
                    .get("success")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    let err = notif
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("登录未成功完成")
                        .to_string();
                    client.close();
                    return Err(err);
                }

                let auth_file = tmp_dir.join("auth.json");
                let auth_text = fs::read_to_string(&auth_file)
                    .map_err(|_| "登录回调成功，但未在隔离目录生成 auth.json".to_string())?;
                let auth_val: Value = serde_json::from_str(&auth_text)
                    .map_err(|e| format!("解析新登录的 auth.json 失败: {e}"))?;

                let mut email: Option<String> = None;
                let mut plan_type: Option<String> = None;
                let quota = match (|| -> Result<QuotaSnapshot, String> {
                    let acc_resp = client.request(
                        "account/read",
                        json!({ "refreshToken": false }),
                        Duration::from_secs(15),
                    )?;
                    if let Some(acc) = acc_resp.get("account").and_then(Value::as_object) {
                        if acc.get("type").and_then(Value::as_str) == Some("chatgpt") {
                            email = acc.get("email").and_then(Value::as_str).map(str::to_string);
                            plan_type = acc
                                .get("planType")
                                .and_then(Value::as_str)
                                .map(|s| s.to_lowercase());
                        }
                    }
                    let rl_resp = client.request(
                        "account/rateLimits/read",
                        Value::Null,
                        Duration::from_secs(20),
                    )?;
                    Ok(normalize_rate_limits_response(&rl_resp, None))
                })() {
                    Ok(q) => q,
                    Err(e) => make_error_quota(&e, classify_error_kind(&e)),
                };

                client.close();

                let has_alias = alias.as_deref().map(str::trim).is_some_and(|s| !s.is_empty());
                let (saved, created) = vault.save_auth(
                    &auth_val,
                    alias.as_deref(),
                    notes.as_deref(),
                    Some(quota.clone()),
                    !has_alias,
                )?;
                let _ = vault.update_quota(
                    &saved.id,
                    quota,
                    email.as_deref(),
                    plan_type.as_deref(),
                );

                update_state(&|s| {
                    s.phase = LoginPhase::Completed;
                    s.created = created;
                    s.completed_alias = Some(saved.alias.clone());
                    s.completed_email = saved.email.clone().or(email.clone());
                    s.error = None;
                });
                Ok(())
            })();

            let _ = fs::remove_dir_all(&tmp_dir);

            if let Err(err) = run {
                update_state(&|s| {
                    if s.phase != LoginPhase::Cancelled {
                        s.phase = LoginPhase::Failed;
                        s.error = Some(err.clone());
                    }
                });
            }
        });
    }
}
