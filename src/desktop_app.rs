//! Detection and graceful restart helpers for OpenAI Codex Desktop App (`OpenAI.Codex`) on Windows.

use crate::models::{DesktopAppStatus, SwitchOutcome};
use crate::vault::AccountVault;
use serde_json::Value;
use std::process::Command;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

static CACHED_APP_ID: Mutex<(bool, Option<String>)> = Mutex::new((false, None));

fn run_ps(script: &str) -> String {
    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        script,
    ]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    match cmd.output() {
        Ok(out) => String::from_utf8_lossy(&out.stdout).trim().to_string(),
        Err(_) => String::new(),
    }
}

pub fn discover_desktop_app_id(force: bool) -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    if !force {
        if let Ok(guard) = CACHED_APP_ID.lock() {
            if guard.0 {
                return guard.1.clone();
            }
        }
    }

    let out = run_ps(
        "Get-StartApps | Where-Object { $_.AppID -like '*OpenAI.Codex*' } \
         | Select-Object -First 1 -ExpandProperty AppID",
    );
    let app_id = out
        .lines()
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    if let Ok(mut guard) = CACHED_APP_ID.lock() {
        *guard = (true, app_id.clone());
    }
    app_id
}

pub fn get_desktop_app_status() -> DesktopAppStatus {
    if !cfg!(windows) {
        return DesktopAppStatus::default();
    }
    let app_id = discover_desktop_app_id(false);
    let out = run_ps(
        "$p = @(Get-Process -ErrorAction SilentlyContinue \
         | Where-Object { $_.Path -like '*OpenAI.Codex*' }); \
         [PSCustomObject]@{ count = $p.Count } | ConvertTo-Json -Compress",
    );
    let count = serde_json::from_str::<Value>(&out)
        .ok()
        .and_then(|v| v.get("count").and_then(Value::as_u64))
        .unwrap_or(0) as usize;
    let running = count > 0;

    DesktopAppStatus {
        installed: app_id.is_some() || running,
        running,
        process_count: count,
        app_id,
    }
}

pub fn stop_desktop_app() -> bool {
    if !cfg!(windows) {
        return false;
    }
    let _ = run_ps(
        "$p = @(Get-Process -ErrorAction SilentlyContinue \
         | Where-Object { $_.Path -like '*OpenAI.Codex*' }); \
         foreach ($proc in $p) { if ($proc.MainWindowHandle -ne 0) { $null = $proc.CloseMainWindow() } }",
    );

    let deadline = Instant::now() + Duration::from_millis(2500);
    while Instant::now() < deadline {
        if !get_desktop_app_status().running {
            return true;
        }
        thread::sleep(Duration::from_millis(300));
    }

    let _ = run_ps(
        "Get-Process -ErrorAction SilentlyContinue \
         | Where-Object { $_.Path -like '*OpenAI.Codex*' } \
         | Stop-Process -Force -ErrorAction SilentlyContinue",
    );

    let deadline2 = Instant::now() + Duration::from_millis(3000);
    while Instant::now() < deadline2 {
        if !get_desktop_app_status().running {
            return true;
        }
        thread::sleep(Duration::from_millis(300));
    }
    !get_desktop_app_status().running
}

pub fn launch_desktop_app() -> bool {
    if !cfg!(windows) {
        return false;
    }
    let Some(app_id) = discover_desktop_app_id(true) else {
        return false;
    };
    let mut cmd = Command::new("explorer.exe");
    cmd.arg(format!("shell:AppsFolder\\{app_id}"));
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.spawn().is_ok()
}

pub fn restart_desktop_app() -> Result<bool, String> {
    stop_desktop_app();
    thread::sleep(Duration::from_millis(400));
    if launch_desktop_app() {
        Ok(true)
    } else {
        Err("未检测到可启动的 Codex 桌面端 (OpenAI.Codex)".to_string())
    }
}

pub fn switch_with_desktop_support(
    vault: &AccountVault,
    profile_id: &str,
    restart_desktop: bool,
) -> Result<SwitchOutcome, String> {
    let _ = vault.sync_live_auth();
    let desktop_before = get_desktop_app_status();
    let mut restarted = false;

    let (switched, backup, auth_path) = if restart_desktop && desktop_before.running {
        stop_desktop_app();
        thread::sleep(Duration::from_millis(300));
        let res = vault.switch_to(profile_id)?;
        restarted = launch_desktop_app();
        res
    } else {
        vault.switch_to(profile_id)?
    };

    Ok(SwitchOutcome {
        switched_to_id: switched.id,
        switched_to_alias: switched.alias,
        backup_created: backup,
        auth_path,
        desktop_was_running: desktop_before.running,
        desktop_restarted: restarted,
        desktop_needs_manual_restart: desktop_before.running && !restarted,
    })
}
