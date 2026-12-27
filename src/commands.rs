//! Tauri v2 IPC command handlers bridging the frontend with our pure-Rust vault,
//! streaming quota refresher, isolated OAuth manager, Codex Desktop controller, and native tray.

use crate::codex_rpc::{
    refresh_account_quota, refresh_all_accounts_streaming, LoginSessionManager,
};
use crate::desktop_app::{get_desktop_app_status, restart_desktop_app, switch_with_desktop_support};
use crate::models::{DashboardState, LoginPhase, LoginSessionView, SwitchOutcome};
use crate::vault::AccountVault;
use crate::win32;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};

pub struct SharedAppState {
    pub vault: Arc<AccountVault>,
    pub login_mgr: Arc<LoginSessionManager>,
    pub refresh_all_running: Arc<AtomicBool>,
    pub allow_exit: Arc<AtomicBool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RefreshProgressEvent {
    pub profile_id: String,
    pub done: usize,
    pub total: usize,
    pub state: DashboardState,
}

#[derive(Debug, Clone, Serialize)]
pub struct SwitchCommandResult {
    pub outcome: SwitchOutcome,
    pub state: DashboardState,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportCommandResult {
    pub alias: String,
    pub created: bool,
    pub state: DashboardState,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SettingsPatch {
    pub auto_refresh_mins: Option<u32>,
    pub restart_desktop_on_switch: Option<bool>,
    pub mask_emails: Option<bool>,
    pub theme: Option<String>,
    pub minimize_to_tray: Option<bool>,
}

pub fn build_and_sync_state(app: &AppHandle, vault: &AccountVault) -> Result<DashboardState, String> {
    let desktop = get_desktop_app_status();
    let state = vault.build_dashboard_state(desktop)?;
    crate::refresh_tray_status(app, &state);
    Ok(state)
}

#[tauri::command]
pub async fn get_state(
    app: AppHandle,
    shared: State<'_, SharedAppState>,
) -> Result<DashboardState, String> {
    let vault = Arc::clone(&shared.vault);
    tauri::async_runtime::spawn_blocking(move || build_and_sync_state(&app, &vault))
        .await
        .map_err(|e| format!("后台任务异常: {e}"))?
}

#[tauri::command]
pub async fn refresh_all(
    app: AppHandle,
    shared: State<'_, SharedAppState>,
) -> Result<DashboardState, String> {
    if shared
        .refresh_all_running
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("正在并发刷新全部额度，请稍候".to_string());
    }

    let vault = Arc::clone(&shared.vault);
    let flag = Arc::clone(&shared.refresh_all_running);
    let app_for_task = app.clone();

    let res = tauri::async_runtime::spawn_blocking(move || {
        let v_cb = Arc::clone(&vault);
        let app_cb = app_for_task.clone();
        refresh_all_accounts_streaming(Arc::clone(&vault), 4, move |pid, done, total| {
            if let Ok(st) = build_and_sync_state(&app_cb, &v_cb) {
                let _ = app_cb.emit(
                    "quota-refresh-progress",
                    RefreshProgressEvent {
                        profile_id: pid.to_string(),
                        done,
                        total,
                        state: st,
                    },
                );
            }
        });
        let final_state = build_and_sync_state(&app_for_task, &vault);
        flag.store(false, Ordering::SeqCst);
        final_state
    })
    .await
    .map_err(|e| {
        shared.refresh_all_running.store(false, Ordering::SeqCst);
        format!("后台刷新异常: {e}")
    })?;

    if let Ok(ref st) = res {
        let _ = app.emit("vault-state-changed", st);
    }
    res
}

#[tauri::command]
pub async fn refresh_one(
    app: AppHandle,
    shared: State<'_, SharedAppState>,
    id: String,
) -> Result<DashboardState, String> {
    let vault = Arc::clone(&shared.vault);
    let res = tauri::async_runtime::spawn_blocking(move || {
        refresh_account_quota(&vault, &id, false)?;
        build_and_sync_state(&app, &vault)
    })
    .await
    .map_err(|e| format!("刷新任务异常: {e}"))?;
    res
}

#[tauri::command]
pub async fn switch_account(
    app: AppHandle,
    shared: State<'_, SharedAppState>,
    id: String,
) -> Result<SwitchCommandResult, String> {
    let vault = Arc::clone(&shared.vault);
    tauri::async_runtime::spawn_blocking(move || {
        let settings = vault.get_settings().unwrap_or_default();
        let outcome = switch_with_desktop_support(&vault, &id, settings.restart_desktop_on_switch)?;
        let state = build_and_sync_state(&app, &vault)?;
        Ok(SwitchCommandResult { outcome, state })
    })
    .await
    .map_err(|e| format!("切换账号任务异常: {e}"))?
}

#[tauri::command]
pub async fn switch_best(
    app: AppHandle,
    shared: State<'_, SharedAppState>,
) -> Result<SwitchCommandResult, String> {
    let vault = Arc::clone(&shared.vault);
    tauri::async_runtime::spawn_blocking(move || {
        let best = vault
            .pick_best_account(true)?
            .ok_or_else(|| "当前没有其他余量更充裕的可用账号".to_string())?;
        let settings = vault.get_settings().unwrap_or_default();
        let outcome =
            switch_with_desktop_support(&vault, &best.id, settings.restart_desktop_on_switch)?;
        let state = build_and_sync_state(&app, &vault)?;
        Ok(SwitchCommandResult { outcome, state })
    })
    .await
    .map_err(|e| format!("切换最佳账号异常: {e}"))?
}

#[tauri::command]
pub async fn restart_desktop(
    app: AppHandle,
    shared: State<'_, SharedAppState>,
) -> Result<DashboardState, String> {
    let vault = Arc::clone(&shared.vault);
    tauri::async_runtime::spawn_blocking(move || {
        restart_desktop_app()?;
        build_and_sync_state(&app, &vault)
    })
    .await
    .map_err(|e| format!("重启桌面端异常: {e}"))?
}

#[tauri::command]
pub async fn import_current(
    app: AppHandle,
    shared: State<'_, SharedAppState>,
    alias: Option<String>,
    notes: Option<String>,
) -> Result<ImportCommandResult, String> {
    let vault = Arc::clone(&shared.vault);
    tauri::async_runtime::spawn_blocking(move || {
        let (rec, created) = vault.import_current_auth(alias.as_deref(), notes.as_deref())?;
        let _ = refresh_account_quota(&vault, &rec.id, false);
        let state = build_and_sync_state(&app, &vault)?;
        Ok(ImportCommandResult {
            alias: rec.alias,
            created,
            state,
        })
    })
    .await
    .map_err(|e| format!("导入当前账号异常: {e}"))?
}

#[tauri::command]
pub async fn import_file(
    app: AppHandle,
    shared: State<'_, SharedAppState>,
    path: Option<String>,
    auth_json: Option<Value>,
    alias: Option<String>,
    notes: Option<String>,
) -> Result<ImportCommandResult, String> {
    let vault = Arc::clone(&shared.vault);
    tauri::async_runtime::spawn_blocking(move || {
        let (rec, created) = if let Some(val) = auth_json {
            let has_alias = alias.as_deref().map(str::trim).is_some_and(|s| !s.is_empty());
            vault.save_auth(&val, alias.as_deref(), notes.as_deref(), None, !has_alias)?
        } else if let Some(p) = path.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            vault.import_auth_file(&PathBuf::from(p), alias.as_deref(), notes.as_deref())?
        } else {
            return Err("请先选择 auth.json 文件或输入文件路径".to_string());
        };
        let _ = refresh_account_quota(&vault, &rec.id, false);
        let state = build_and_sync_state(&app, &vault)?;
        Ok(ImportCommandResult {
            alias: rec.alias,
            created,
            state,
        })
    })
    .await
    .map_err(|e| format!("导入文件异常: {e}"))?
}

#[tauri::command]
pub async fn pick_auth_file() -> Option<String> {
    tauri::async_runtime::spawn_blocking(|| {
        #[cfg(windows)]
        {
            win32::open_json_file_dialog().map(|p| p.to_string_lossy().to_string())
        }
        #[cfg(not(windows))]
        {
            None
        }
    })
    .await
    .ok()
    .flatten()
}

#[tauri::command]
pub async fn update_account(
    app: AppHandle,
    shared: State<'_, SharedAppState>,
    id: String,
    alias: String,
    notes: String,
) -> Result<DashboardState, String> {
    let vault = Arc::clone(&shared.vault);
    tauri::async_runtime::spawn_blocking(move || {
        vault.update_profile_meta(&id, Some(&alias), Some(&notes))?;
        build_and_sync_state(&app, &vault)
    })
    .await
    .map_err(|e| format!("更新账号信息异常: {e}"))?
}

#[tauri::command]
pub async fn delete_account(
    app: AppHandle,
    shared: State<'_, SharedAppState>,
    id: String,
) -> Result<DashboardState, String> {
    let vault = Arc::clone(&shared.vault);
    tauri::async_runtime::spawn_blocking(move || {
        vault.delete_profile(&id)?;
        build_and_sync_state(&app, &vault)
    })
    .await
    .map_err(|e| format!("移除账号异常: {e}"))?
}

#[tauri::command]
pub async fn update_settings(
    app: AppHandle,
    shared: State<'_, SharedAppState>,
    patch: SettingsPatch,
) -> Result<DashboardState, String> {
    let vault = Arc::clone(&shared.vault);
    let theme_clone = patch.theme.clone();
    let app_win = app.clone();

    let state = tauri::async_runtime::spawn_blocking(move || {
        vault.update_settings(|s| {
            if let Some(mins) = patch.auto_refresh_mins {
                s.auto_refresh_mins = mins;
            }
            if let Some(r) = patch.restart_desktop_on_switch {
                s.restart_desktop_on_switch = r;
            }
            if let Some(m) = patch.mask_emails {
                s.mask_emails = m;
            }
            if let Some(ref t) = patch.theme {
                s.theme = Some(if t == "light" {
                    "light".to_string()
                } else {
                    "dark".to_string()
                });
            }
            if let Some(mt) = patch.minimize_to_tray {
                s.minimize_to_tray = Some(mt);
            }
        })?;
        build_and_sync_state(&app, &vault)
    })
    .await
    .map_err(|e| format!("保存设置异常: {e}"))??;

    if let Some(t) = theme_clone {
        if let Some(win) = app_win.get_webview_window("main") {
            let is_dark = t != "light";
            #[cfg(windows)]
            if let Ok(hwnd) = win.hwnd() {
                win32::apply_win11_window_chrome(hwnd.0 as isize, is_dark);
            }
        }
    }

    Ok(state)
}

#[tauri::command]
pub fn login_start(
    app: AppHandle,
    shared: State<'_, SharedAppState>,
    mode: String,
    alias: Option<String>,
    notes: Option<String>,
) -> Result<LoginSessionView, String> {
    let vault = Arc::clone(&shared.vault);
    let app_cb = app.clone();
    shared.login_mgr.start(mode, alias, notes, move |view| {
        let _ = app_cb.emit("login-state-changed", &view);
        if view.phase == LoginPhase::Completed {
            if let Ok(st) = build_and_sync_state(&app_cb, &vault) {
                let _ = app_cb.emit("vault-state-changed", &st);
            }
        }
    });
    Ok(shared.login_mgr.snapshot())
}

#[tauri::command]
pub fn login_status(shared: State<'_, SharedAppState>) -> LoginSessionView {
    shared.login_mgr.snapshot()
}

#[tauri::command]
pub fn login_cancel(shared: State<'_, SharedAppState>) -> LoginSessionView {
    shared.login_mgr.cancel();
    shared.login_mgr.snapshot()
}

#[tauri::command]
pub fn login_reset(shared: State<'_, SharedAppState>) -> LoginSessionView {
    shared.login_mgr.reset_to_idle();
    shared.login_mgr.snapshot()
}

#[tauri::command]
pub fn open_url_incognito(url: String) -> Result<String, String> {
    #[cfg(windows)]
    {
        win32::open_url_incognito(&url)
    }
    #[cfg(not(windows))]
    {
        Err("仅支持 Windows 平台".to_string())
    }
}

#[tauri::command]
pub fn open_url_default(url: String) -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::open_url_default_browser(&url)
    }
    #[cfg(not(windows))]
    {
        Err("仅支持 Windows 平台".to_string())
    }
}

#[tauri::command]
pub fn copy_to_clipboard(text: String) -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::set_clipboard_text(&text)
    }
    #[cfg(not(windows))]
    {
        Err("仅支持 Windows 平台".to_string())
    }
}

#[tauri::command]
pub fn show_main_window(window: tauri::WebviewWindow) -> Result<(), String> {
    let _ = window.show();
    let _ = window.set_focus();
    Ok(())
}
