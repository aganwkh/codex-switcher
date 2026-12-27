//! Fast native CLI interface compatible with `csw` subcommands:
//! `status`, `refresh`, `use <target>`, `best`, `import`, `restart-desktop`.

use crate::codex_rpc::{refresh_account_quota, refresh_all_accounts_streaming};
use crate::desktop_app::{get_desktop_app_status, restart_desktop_app, switch_with_desktop_support};
use crate::vault::AccountVault;
use std::path::PathBuf;
use std::sync::Arc;

pub fn run_cli(args: &[String]) -> i32 {
    let cmd = args[0].as_str();
    let rest = &args[1..];

    if matches!(cmd, "-h" | "--help" | "help") {
        print_help();
        return 0;
    }

    let vault = match AccountVault::new(None, None) {
        Ok(v) => Arc::new(v),
        Err(e) => {
            eprintln!("初始化凭证库失败: {e}");
            return 1;
        }
    };

    match cmd {
        "status" | "ls" | "list" => cmd_status(&vault),
        "refresh" => cmd_refresh(vault, rest),
        "use" | "switch" => cmd_use(&vault, rest),
        "best" => cmd_best(vault, rest),
        "import" => cmd_import(&vault, rest),
        "restart-desktop" => match restart_desktop_app() {
            Ok(_) => {
                println!("Codex 桌面端已重新启动。");
                0
            }
            Err(e) => {
                eprintln!("重启失败: {e}");
                1
            }
        },
        other => {
            eprintln!("未知子命令: {other}");
            print_help();
            2
        }
    }
}

fn print_help() {
    println!(
        "Codex 凭证切换台 (Rust 原生版 v{})\n\
        \n用法:\n\
        \x20 codex-switcher                  直接启动原生 GPU 图形界面（无黑框）\n\
        \x20 codex-switcher status           查看所有账号、订阅周期与 5h / 每周剩余额度\n\
        \x20 codex-switcher refresh [目标]    并发刷新全部（或指定）账号实时额度\n\
        \x20 codex-switcher use <目标> [--restart-desktop]   切换到指定账号（序号/别名/邮箱）\n\
        \x20 codex-switcher best [--refresh] [--restart-desktop]  切换到余量最充裕账号\n\
        \x20 codex-switcher import [--alias 别名] [--file 路径]   导入当前登录或指定 auth.json\n\
        \x20 codex-switcher restart-desktop  重启 Windows 版 Codex 桌面端",
        env!("CARGO_PKG_VERSION")
    );
}

fn cmd_status(vault: &AccountVault) -> i32 {
    let desktop = get_desktop_app_status();
    let state = match vault.build_dashboard_state(desktop) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("读取状态失败: {e}");
            return 1;
        }
    };
    if state.accounts.is_empty() {
        println!("凭证库暂无账号。运行 `codex-switcher import` 或双击打开图形界面添加账号。");
        return 0;
    }
    println!(
        "{:<4} {:<16} {:<10} {:<8} {:<8} {:<12} {}",
        "#", "别名", "套餐", "5h剩余", "周剩余", "状态", "邮箱"
    );
    println!("{}", "-".repeat(78));
    let now = crate::vault::now_unix_secs();
    for (idx, acc) in state.accounts.iter().enumerate() {
        let marker = if acc.is_active { "*" } else { " " };
        let p5 = acc
            .quota
            .as_ref()
            .and_then(|q| q.primary.as_ref())
            .map(|w| format!("{}%", w.remaining_percent))
            .unwrap_or_else(|| "--".to_string());
        let p7 = acc
            .quota
            .as_ref()
            .and_then(|q| q.secondary.as_ref())
            .map(|w| format!("{}%", w.remaining_percent))
            .unwrap_or_else(|| "--".to_string());
        let email = if state.settings.mask_emails {
            acc.masked_email.as_str()
        } else {
            acc.email.as_deref().unwrap_or("--")
        };
        println!(
            "{marker}{:<3} {:<16} {:<10} {:<8} {:<8} {:<12} {}",
            idx + 1,
            acc.alias,
            acc.plan_type,
            p5,
            p7,
            acc.status,
            email
        );
        println!("     订阅  {}", acc.subscription.summary(now));
    }
    0
}

fn cmd_refresh(vault: Arc<AccountVault>, rest: &[String]) -> i32 {
    if let Some(target) = rest.first() {
        match vault.resolve_profile(target) {
            Ok(rec) => {
                println!("正在刷新「{}」...", rec.alias);
                match refresh_account_quota(&vault, &rec.id, false) {
                    Ok(_) => cmd_status(&vault),
                    Err(e) => {
                        eprintln!("刷新失败: {e}");
                        1
                    }
                }
            }
            Err(e) => {
                eprintln!("{e}");
                1
            }
        }
    } else {
        println!("正在并发刷新全部账号额度...");
        refresh_all_accounts_streaming(Arc::clone(&vault), 4, |_id, done, total| {
            println!("  进度: {done}/{total}");
        });
        cmd_status(&vault)
    }
}

fn cmd_use(vault: &AccountVault, rest: &[String]) -> i32 {
    let restart = rest.iter().any(|a| a == "--restart-desktop");
    let query = rest.iter().find(|a| !a.starts_with("--"));
    let Some(q) = query else {
        eprintln!("请指定要切换的目标账号（序号、别名或邮箱）。");
        return 2;
    };
    let rec = match vault.resolve_profile(q) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let settings = vault.get_settings().unwrap_or_default();
    let should_restart = restart || settings.restart_desktop_on_switch;
    match switch_with_desktop_support(vault, &rec.id, should_restart) {
        Ok(out) => {
            println!("已切换至「{}」", out.switched_to_alias);
            if out.desktop_restarted {
                println!("Codex 桌面端已自动重启生效。");
            } else if out.desktop_needs_manual_restart {
                println!("提示：Codex 桌面端正在运行，重启桌面端后生效（或加 --restart-desktop）。");
            }
            0
        }
        Err(e) => {
            eprintln!("切换失败: {e}");
            1
        }
    }
}

fn cmd_best(vault: Arc<AccountVault>, rest: &[String]) -> i32 {
    let do_refresh = rest.iter().any(|a| a == "--refresh");
    let restart = rest.iter().any(|a| a == "--restart-desktop");
    if do_refresh {
        println!("正在并发刷新全部账号额度...");
        refresh_all_accounts_streaming(Arc::clone(&vault), 4, |_, _, _| {});
    }
    let best = match vault.pick_best_account(true) {
        Ok(Some(b)) => b,
        Ok(None) => {
            eprintln!("当前没有其他余量更充裕的可用账号。");
            return 1;
        }
        Err(e) => {
            eprintln!("选择最佳账号失败: {e}");
            return 1;
        }
    };
    let settings = vault.get_settings().unwrap_or_default();
    let should_restart = restart || settings.restart_desktop_on_switch;
    match switch_with_desktop_support(&vault, &best.id, should_restart) {
        Ok(out) => {
            println!("已切至最佳账号「{}」", out.switched_to_alias);
            0
        }
        Err(e) => {
            eprintln!("切换失败: {e}");
            1
        }
    }
}

fn cmd_import(vault: &AccountVault, rest: &[String]) -> i32 {
    let mut alias: Option<String> = None;
    let mut file: Option<PathBuf> = None;
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--alias" if i + 1 < rest.len() => {
                alias = Some(rest[i + 1].clone());
                i += 2;
            }
            "--file" if i + 1 < rest.len() => {
                file = Some(PathBuf::from(&rest[i + 1]));
                i += 2;
            }
            _ => i += 1,
        }
    }

    let res = match file {
        Some(p) => vault.import_auth_file(&p, alias.as_deref(), None),
        None => vault.import_current_auth(alias.as_deref(), None),
    };
    match res {
        Ok((rec, created)) => {
            println!(
                "{}「{}」，正在拉取实时额度...",
                if created { "已导入新账号" } else { "已更新凭证" },
                rec.alias
            );
            let _ = refresh_account_quota(vault, &rec.id, false);
            cmd_status(vault)
        }
        Err(e) => {
            eprintln!("导入失败: {e}");
            1
        }
    }
}
