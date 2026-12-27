//! Codex Switcher v3 — Rust + Tauri v2 Unified Native Desktop & CLI Binary.
//!
//! - Zero Python, zero localhost HTTP server, zero Edge profile pollution.
//! - Frameless integrated Windows 11 window (DWM native rounded corners + shadow).
//! - Closing to tray releases WebView2 while the native tray stays available.
//! - CLI subcommands run directly in the parent terminal with zero GUI overhead.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(windows))]
compile_error!("Codex Switcher requires Windows and DPAPI.");

mod cli;
mod codex_rpc;
mod commands;
mod desktop_app;
mod jwt_meta;
mod models;
mod paths;
mod subscription;
mod vault;
mod win32;

use crate::codex_rpc::{refresh_all_accounts_streaming, LoginSessionManager};
use crate::commands::{build_and_sync_state, SharedAppState};
use crate::desktop_app::{restart_desktop_app, switch_with_desktop_support};
use crate::models::DashboardState;
use crate::vault::{now_unix_secs, AccountVault};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::window::Color;
use tauri::{AppHandle, Emitter, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder};

const MAIN_TRAY_ID: &str = "codex-switcher-tray";
const APP_TITLE: &str = "Codex 凭证切换台";

fn build_tray_menu(app: &AppHandle, status_label: &str) -> tauri::Result<Menu<tauri::Wry>> {
    let status_item = MenuItem::with_id(app, "status", status_label, false, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let show_item = MenuItem::with_id(app, "show", "显示主窗口", true, None::<&str>)?;
    let best_item = MenuItem::with_id(app, "best", "一键切至最佳账号", true, None::<&str>)?;
    let refresh_item = MenuItem::with_id(app, "refresh", "并发刷新全部额度", true, None::<&str>)?;
    let restart_item = MenuItem::with_id(app, "restart", "重启 Codex 桌面端", true, None::<&str>)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "退出程序", true, None::<&str>)?;

    Menu::with_items(
        app,
        &[
            &status_item,
            &sep1,
            &show_item,
            &best_item,
            &refresh_item,
            &restart_item,
            &sep2,
            &quit_item,
        ],
    )
}

pub fn refresh_tray_status(app: &AppHandle, state: &DashboardState) {
    let status_text = if let Some(active) = state.accounts.iter().find(|a| a.is_active) {
        let p5 = active
            .quota
            .as_ref()
            .and_then(|q| q.primary.as_ref())
            .map(|w| format!("{}%", w.remaining_percent))
            .unwrap_or_else(|| "--".to_string());
        let p7 = active
            .quota
            .as_ref()
            .and_then(|q| q.secondary.as_ref())
            .map(|w| format!("{}%", w.remaining_percent))
            .unwrap_or_else(|| "--".to_string());
        format!("当前: {}  (5h {} · 周 {})", active.alias, p5, p7)
    } else {
        format!("凭证库: {} 个账号", state.accounts.len())
    };

    if let Some(tray) = app.tray_by_id(MAIN_TRAY_ID) {
        let tooltip = format!("{APP_TITLE} — {status_text}");
        let _ = tray.set_tooltip(Some(tooltip));
        if let Ok(menu) = build_tray_menu(app, &status_text) {
            let _ = tray.set_menu(Some(menu));
        }
    }
}

pub fn open_or_focus_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        return;
    }

    let is_light = app
        .try_state::<SharedAppState>()
        .and_then(|s| s.vault.get_settings().ok())
        .and_then(|cfg| cfg.theme)
        .as_deref()
        == Some("light");

    let bg = if is_light {
        Color(243, 245, 248, 255) // #f3f5f8
    } else {
        Color(8, 10, 14, 255) // #080a0e
    };

    let builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title(APP_TITLE)
        .inner_size(1140.0, 680.0)
        .min_inner_size(900.0, 520.0)
        .center()
        .decorations(false)
        .shadow(true)
        .transparent(false)
        .background_color(bg)
        .visible(false);

    if let Ok(win) = builder.build() {
        #[cfg(windows)]
        if let Ok(hwnd) = win.hwnd() {
            win32::apply_win11_window_chrome(hwnd.0 as isize, !is_light);
        }
        // Fallback safety show in case frontend JS takes longer than expected
        let win_clone = win.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(650));
            if !win_clone.is_visible().unwrap_or(true) {
                let _ = win_clone.show();
                let _ = win_clone.set_focus();
            }
        });
    }
}

fn spawn_auto_refresh_daemon(app: AppHandle, vault: Arc<AccountVault>, busy: Arc<AtomicBool>) {
    thread::spawn(move || loop {
        thread::sleep(Duration::from_secs(30));
        if let Some(message) = vault.take_subscription_reminder(now_unix_secs()) {
            if let Some(tray) = app.tray_by_id(MAIN_TRAY_ID) {
                let _ = tray.with_inner_tray_icon(move |icon| {
                    win32::notify_subscription(icon.window_handle(), &message);
                });
            }
        }
        let Ok(settings) = vault.get_settings() else {
            continue;
        };
        if settings.auto_refresh_mins == 0 {
            continue;
        }
        let interval_secs = (settings.auto_refresh_mins as i64) * 60;
        let Ok(state) = vault.build_dashboard_state(Default::default()) else {
            continue;
        };
        if state.accounts.is_empty() {
            continue;
        }
        let now = now_unix_secs();
        let oldest = state
            .accounts
            .iter()
            .filter_map(|a| a.quota.as_ref().map(|q| q.fetched_at))
            .min()
            .unwrap_or(0);
        if now - oldest < interval_secs {
            continue;
        }
        if busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            continue;
        }

        let v_cb = Arc::clone(&vault);
        let app_cb = app.clone();
        refresh_all_accounts_streaming(Arc::clone(&vault), 4, move |_, _, _| {
            if let Ok(st) = build_and_sync_state(&app_cb, &v_cb) {
                let _ = app_cb.emit("vault-state-changed", &st);
            }
        });
        if let Ok(st) = build_and_sync_state(&app, &vault) {
            let _ = app.emit("vault-state-changed", &st);
        }
        busy.store(false, Ordering::SeqCst);
    });
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // CLI mode when arguments are passed (except explicit `ui`)
    if !args.is_empty() && args[0] != "ui" {
        #[cfg(windows)]
        win32::attach_parent_console();
        let code = cli::run_cli(&args);
        std::process::exit(code);
    }

    let vault = match AccountVault::new(None, None) {
        Ok(v) => Arc::new(v),
        Err(e) => {
            eprintln!("初始化凭证库失败: {e}");
            std::process::exit(1);
        }
    };
    let login_mgr = Arc::new(LoginSessionManager::new(Arc::clone(&vault)));
    let refresh_all_running = Arc::new(AtomicBool::new(false));
    let allow_exit = Arc::new(AtomicBool::new(false));

    let shared = SharedAppState {
        vault: Arc::clone(&vault),
        login_mgr,
        refresh_all_running: Arc::clone(&refresh_all_running),
        allow_exit: Arc::clone(&allow_exit),
    };

    let vault_for_run = Arc::clone(&vault);
    let allow_exit_for_run = Arc::clone(&allow_exit);

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            open_or_focus_main_window(app);
        }))
        .manage(shared)
        .invoke_handler(tauri::generate_handler![
            commands::get_state,
            commands::refresh_all,
            commands::refresh_one,
            commands::switch_account,
            commands::switch_best,
            commands::restart_desktop,
            commands::import_current,
            commands::import_file,
            commands::pick_auth_file,
            commands::update_account,
            commands::delete_account,
            commands::update_settings,
            commands::login_start,
            commands::login_status,
            commands::login_cancel,
            commands::login_reset,
            commands::open_url_incognito,
            commands::open_url_default,
            commands::copy_to_clipboard,
            commands::show_main_window,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            let init_menu = build_tray_menu(&handle, "Codex 凭证切换台")?;
            let mut tray_builder = TrayIconBuilder::with_id(MAIN_TRAY_ID)
                .tooltip(APP_TITLE)
                .menu(&init_menu)
                .show_menu_on_left_click(false)
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        open_or_focus_main_window(tray.app_handle());
                    }
                })
                .on_menu_event(|app, event| {
                    let id = event.id().as_ref();
                    let shared = app.state::<SharedAppState>();
                    match id {
                        "show" => open_or_focus_main_window(app),
                        "best" => {
                            let vault = Arc::clone(&shared.vault);
                            let app_bg = app.clone();
                            thread::spawn(move || {
                                if let Ok(Some(best)) = vault.pick_best_account(true) {
                                    let settings = vault.get_settings().unwrap_or_default();
                                    let _ = switch_with_desktop_support(
                                        &vault,
                                        &best.id,
                                        settings.restart_desktop_on_switch,
                                    );
                                    if let Ok(st) = build_and_sync_state(&app_bg, &vault) {
                                        let _ = app_bg.emit("vault-state-changed", &st);
                                    }
                                }
                            });
                        }
                        "refresh" => {
                            if shared
                                .refresh_all_running
                                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                                .is_ok()
                            {
                                let vault = Arc::clone(&shared.vault);
                                let busy = Arc::clone(&shared.refresh_all_running);
                                let app_bg = app.clone();
                                thread::spawn(move || {
                                    let v_cb = Arc::clone(&vault);
                                    let a_cb = app_bg.clone();
                                    refresh_all_accounts_streaming(
                                        Arc::clone(&vault),
                                        4,
                                        move |_, _, _| {
                                            if let Ok(st) = build_and_sync_state(&a_cb, &v_cb) {
                                                let _ = a_cb.emit("vault-state-changed", &st);
                                            }
                                        },
                                    );
                                    if let Ok(st) = build_and_sync_state(&app_bg, &vault) {
                                        let _ = app_bg.emit("vault-state-changed", &st);
                                    }
                                    busy.store(false, Ordering::SeqCst);
                                });
                            }
                        }
                        "restart" => {
                            let vault = Arc::clone(&shared.vault);
                            let app_bg = app.clone();
                            thread::spawn(move || {
                                let _ = restart_desktop_app();
                                if let Ok(st) = build_and_sync_state(&app_bg, &vault) {
                                    let _ = app_bg.emit("vault-state-changed", &st);
                                }
                            });
                        }
                        "quit" => {
                            shared.allow_exit.store(true, Ordering::SeqCst);
                            app.exit(0);
                        }
                        _ => {}
                    }
                });

            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            let _tray = tray_builder.build(app)?;

            // Populate initial tray status asynchronously
            let v_init = Arc::clone(&vault);
            let h_init = handle.clone();
            thread::spawn(move || {
                let _ = build_and_sync_state(&h_init, &v_init);
            });

            // Background auto-refresh daemon (works even when WebView is destroyed in tray!)
            spawn_auto_refresh_daemon(
                handle.clone(),
                Arc::clone(&vault),
                Arc::clone(&refresh_all_running),
            );

            // Launch main window immediately on startup
            open_or_focus_main_window(&handle);
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("构建 Tauri 应用失败");

    app.run(move |_app_handle, event| {
        if let RunEvent::ExitRequested { api, code, .. } = event {
            if code.is_none() && !allow_exit_for_run.load(Ordering::SeqCst) {
                let keep_in_tray = vault_for_run
                    .get_settings()
                    .ok()
                    .and_then(|s| s.minimize_to_tray)
                    .unwrap_or(true);
                if keep_in_tray {
                    // Let the WebView2 window destroy completely so zero msedgewebview2.exe remains,
                    // while keeping our lightweight pure-Rust tray resident alive!
                    api.prevent_exit();
                    thread::spawn(|| {
                        thread::sleep(Duration::from_millis(350));
                        #[cfg(windows)]
                        win32::trim_working_set();
                    });
                }
            }
        }
    });
}
