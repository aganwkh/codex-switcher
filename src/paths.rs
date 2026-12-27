//! Path resolution, Codex CLI discovery, and minimal isolated `config.toml` extraction.
//!
//! 100% compatible with the Python `codex-switcher` vault directory layout:
//! `%USERPROFILE%\.codex-switcher\` and `%USERPROFILE%\.codex\`.

use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

pub fn home_dir() -> PathBuf {
    if let Ok(profile) = env::var("USERPROFILE") {
        if !profile.trim().is_empty() {
            return PathBuf::from(profile);
        }
    }
    if let Ok(home) = env::var("HOME") {
        if !home.trim().is_empty() {
            return PathBuf::from(home);
        }
    }
    PathBuf::from(".")
}

pub fn expand_tilde(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        return home_dir();
    }
    if let Some(rest) = trimmed.strip_prefix("~/").or_else(|| trimmed.strip_prefix("~\\")) {
        return home_dir().join(rest);
    }
    PathBuf::from(trimmed)
}

/// Active Codex home directory (respects `CODEX_HOME`).
pub fn get_codex_home() -> PathBuf {
    if let Ok(env_home) = env::var("CODEX_HOME") {
        if !env_home.trim().is_empty() {
            return expand_tilde(&env_home);
        }
    }
    home_dir().join(".codex")
}

pub fn get_codex_auth_path(codex_home: Option<&Path>) -> PathBuf {
    match codex_home {
        Some(p) => p.join("auth.json"),
        None => get_codex_home().join("auth.json"),
    }
}

pub fn get_codex_config_path(codex_home: Option<&Path>) -> PathBuf {
    match codex_home {
        Some(p) => p.join("config.toml"),
        None => get_codex_home().join("config.toml"),
    }
}

/// Codex Switcher encrypted vault directory (respects `CODEX_SWITCHER_HOME`).
pub fn get_vault_dir() -> PathBuf {
    if let Ok(env_vault) = env::var("CODEX_SWITCHER_HOME") {
        if !env_vault.trim().is_empty() {
            return expand_tilde(&env_vault);
        }
    }
    home_dir().join(".codex-switcher")
}

/// Locate `codex.cmd` / `codex.exe` / `codex` on PATH or npm global bin.
pub fn find_codex_executable() -> Option<PathBuf> {
    let candidates = ["codex.cmd", "codex.exe", "codex"];
    if let Ok(path_var) = env::var("PATH") {
        for dir in env::split_paths(&path_var) {
            for name in &candidates {
                let p = dir.join(name);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }

    if let Ok(appdata) = env::var("APPDATA") {
        let npm_dir = PathBuf::from(appdata).join("npm");
        for name in ["codex.cmd", "codex.exe"] {
            let p = npm_dir.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// Extract only safe network/base_url top-level keys from user's `config.toml`.
/// Excludes MCP servers, hooks, plugins, and profiles so isolated probes start rapidly.
pub fn extract_minimal_codex_config(codex_home: Option<&Path>) -> String {
    let mut lines = vec![r#"cli_auth_credentials_store = "file""#.to_string()];
    let cfg_path = get_codex_config_path(codex_home);
    let preserved: HashSet<&str> = [
        "respect_system_proxy",
        "chatgpt_base_url",
        "openai_base_url",
    ]
    .into_iter()
    .collect();
    let mut found: HashSet<String> = HashSet::new();

    if let Ok(text) = fs::read_to_string(&cfg_path) {
        for raw_line in text.lines() {
            let stripped = raw_line.trim();
            if stripped.is_empty() || stripped.starts_with('#') {
                continue;
            }
            if stripped.starts_with('[') {
                break;
            }
            if let Some((lhs, _)) = stripped.split_once('=') {
                let key = lhs.trim();
                if preserved.contains(key) && !found.contains(key) {
                    lines.push(stripped.to_string());
                    found.insert(key.to_string());
                }
            }
        }
    }

    if !found.contains("respect_system_proxy") {
        lines.push("respect_system_proxy = true".to_string());
    }

    lines.push(String::new());
    lines.join("\n")
}
