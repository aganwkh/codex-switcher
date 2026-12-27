//! Native Windows API wrappers (DPAPI, memory metrics, Win11 DWM rounded corners & theme,
//! native file dialog, clipboard, incognito/default browser launch, CLI console attach).

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde_json::{json, Value};
use std::path::PathBuf;

const DPAPI_ENTROPY: &[u8] = b"codex-switcher-dpapi-v1";

#[cfg(windows)]
mod imp {
    use super::*;
    use std::ffi::{OsStr, OsString};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use std::ptr;
    use windows_sys::Win32::Foundation::{GetLastError, LocalFree, BOOL, HANDLE, HWND};
    use windows_sys::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_ROUND,
    };
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows_sys::Win32::System::ProcessStatus::{
        EmptyWorkingSet, GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, CREATE_NO_WINDOW};
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOW;

    const CF_UNICODETEXT: u32 = 13;

    pub fn to_wide_null(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    pub fn notify_subscription(hwnd: HWND, message: &str) {
        use windows_sys::Win32::UI::Shell::{
            Shell_NotifyIconW, NIF_INFO, NIIF_INFO, NIIF_RESPECT_QUIET_TIME, NIM_MODIFY,
            NOTIFYICONDATAW,
        };
        // Tauri owns the icon and HWND. Only modify its notification text.
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uFlags: NIF_INFO,
            dwInfoFlags: NIIF_INFO | NIIF_RESPECT_QUIET_TIME,
            ..unsafe { std::mem::zeroed() }
        };
        let title = to_wide_null("Codex 凭证切换台 · 订阅提醒");
        data.szInfoTitle[..title.len()].copy_from_slice(&title);
        for (dst, src) in data.szInfo[..255].iter_mut().zip(message.encode_utf16()) {
            *dst = src;
        }
        // tray-icon 0.27 assigns the first icon ID 1 or 2 depending on builder ID allocation.
        for id in [2, 1] {
            data.uID = id;
            if unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) } != 0 {
                break;
            }
        }
    }

    /// Query the current user's registered main package, even when the desktop app is closed.
    pub fn codex_desktop_dir() -> Option<PathBuf> {
        use windows_sys::core::w;
        use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS};
        use windows_sys::Win32::Storage::Packaging::Appx::{
            FindPackagesByPackageFamily, GetPackagePathByFullName, PACKAGE_FILTER_HEAD,
        };

        let family = w!("OpenAI.Codex_2p2nqsd0c76g0");
        let (mut count, mut len) = (0, 0);
        // The returned name pointers refer to the UTF-16 buffer, which stays alive through lookup.
        unsafe {
            if FindPackagesByPackageFamily(
                family,
                PACKAGE_FILTER_HEAD,
                &mut count,
                ptr::null_mut(),
                &mut len,
                ptr::null_mut(),
                ptr::null_mut(),
            ) != ERROR_INSUFFICIENT_BUFFER
            {
                return None;
            }
            let mut names = vec![ptr::null_mut(); count as usize];
            let mut buffer = vec![0u16; len as usize];
            if FindPackagesByPackageFamily(
                family,
                PACKAGE_FILTER_HEAD,
                &mut count,
                names.as_mut_ptr(),
                &mut len,
                buffer.as_mut_ptr(),
                ptr::null_mut(),
            ) != ERROR_SUCCESS
            {
                return None;
            }
            for name in names.into_iter().take(count as usize) {
                let mut size = 0;
                if GetPackagePathByFullName(name, &mut size, ptr::null_mut())
                    != ERROR_INSUFFICIENT_BUFFER
                {
                    continue;
                }
                let mut path = vec![0u16; size as usize];
                if GetPackagePathByFullName(name, &mut size, path.as_mut_ptr()) == ERROR_SUCCESS {
                    let end = path.iter().position(|&c| c == 0)?;
                    return Some(PathBuf::from(OsString::from_wide(&path[..end])));
                }
            }
        }
        None
    }

    pub fn protect_bytes(plaintext: &[u8]) -> Result<Vec<u8>, String> {
        let mut in_buf = plaintext.to_vec();
        let mut ent_buf = DPAPI_ENTROPY.to_vec();
        let desc = to_wide_null("CodexSwitcherCredential");

        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: in_buf.len() as u32,
            pbData: in_buf.as_mut_ptr(),
        };
        let ent_blob = CRYPT_INTEGER_BLOB {
            cbData: ent_buf.len() as u32,
            pbData: ent_buf.as_mut_ptr(),
        };
        let mut out_blob = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        };

        let ok = unsafe {
            CryptProtectData(
                &in_blob,
                desc.as_ptr(),
                &ent_blob,
                ptr::null_mut(),
                ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            return Err(format!("CryptProtectData 失败 (Win32 error {err})"));
        }

        let result = unsafe {
            let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
            let vec = slice.to_vec();
            if !out_blob.pbData.is_null() {
                LocalFree(out_blob.pbData as _);
            }
            vec
        };
        Ok(result)
    }

    pub fn unprotect_bytes(ciphertext: &[u8]) -> Result<Vec<u8>, String> {
        let mut in_buf = ciphertext.to_vec();
        let mut ent_buf = DPAPI_ENTROPY.to_vec();

        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: in_buf.len() as u32,
            pbData: in_buf.as_mut_ptr(),
        };
        let ent_blob = CRYPT_INTEGER_BLOB {
            cbData: ent_buf.len() as u32,
            pbData: ent_buf.as_mut_ptr(),
        };
        let mut out_blob = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        };

        let ok = unsafe {
            CryptUnprotectData(
                &in_blob,
                ptr::null_mut(),
                &ent_blob,
                ptr::null_mut(),
                ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            return Err(format!("CryptUnprotectData 失败 (Win32 error {err})"));
        }

        let result = unsafe {
            let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
            let vec = slice.to_vec();
            if !out_blob.pbData.is_null() {
                LocalFree(out_blob.pbData as _);
            }
            vec
        };
        Ok(result)
    }

    #[allow(dead_code)]
    pub fn current_process_memory_mb() -> f64 {
        unsafe {
            let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            let ok = GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb);
            if ok != 0 {
                counters.WorkingSetSize as f64 / (1024.0 * 1024.0)
            } else {
                0.0
            }
        }
    }

    pub fn trim_working_set() {
        unsafe {
            let _ = EmptyWorkingSet(GetCurrentProcess());
        }
    }

    pub fn attach_parent_console() {
        unsafe {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }

    pub fn apply_win11_window_chrome(hwnd_raw: isize, dark: bool) {
        let hwnd = hwnd_raw as HWND;
        if hwnd.is_null() {
            return;
        }
        let dark_val: BOOL = if dark { 1 } else { 0 };
        let corner_pref: u32 = DWMWCP_ROUND as u32;
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                &dark_val as *const BOOL as *const _,
                std::mem::size_of::<BOOL>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                &corner_pref as *const u32 as *const _,
                std::mem::size_of::<u32>() as u32,
            );
        }
    }

    pub fn set_clipboard_text(text: &str) -> Result<(), String> {
        let wide = to_wide_null(text);
        let bytes = wide.len() * std::mem::size_of::<u16>();
        unsafe {
            if OpenClipboard(ptr::null_mut()) == 0 {
                return Err("无法打开系统剪贴板".to_string());
            }
            EmptyClipboard();
            let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if hmem.is_null() {
                CloseClipboard();
                return Err("剪贴板内存分配失败".to_string());
            }
            let ptr_dst = GlobalLock(hmem) as *mut u16;
            if ptr_dst.is_null() {
                CloseClipboard();
                return Err("剪贴板锁定失败".to_string());
            }
            ptr::copy_nonoverlapping(wide.as_ptr(), ptr_dst, wide.len());
            GlobalUnlock(hmem);
            let res = SetClipboardData(CF_UNICODETEXT, hmem as HANDLE);
            CloseClipboard();
            if res.is_null() {
                return Err("写入剪贴板失败".to_string());
            }
        }
        Ok(())
    }

    pub fn open_json_file_dialog() -> Option<PathBuf> {
        let mut buf = vec![0u16; 1024];
        let filter: Vec<u16> = "JSON 凭证文件 (*.json)\0*.json\0所有文件 (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
        let title = to_wide_null("选择 Codex auth.json 文件");

        let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = buf.as_mut_ptr();
        ofn.nMaxFile = buf.len() as u32;
        ofn.lpstrTitle = title.as_ptr();
        ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;

        let ok = unsafe { GetOpenFileNameW(&mut ofn) };
        if ok == 0 {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let path_str = String::from_utf16_lossy(&buf[..end]);
        if path_str.is_empty() {
            None
        } else {
            Some(PathBuf::from(path_str))
        }
    }

    pub fn open_url_default_browser(url: &str) -> Result<(), String> {
        validate_safe_openai_url(url)?;
        let op = to_wide_null("open");
        let target = to_wide_null(url);
        let res = unsafe {
            ShellExecuteW(
                ptr::null_mut(),
                op.as_ptr(),
                target.as_ptr(),
                ptr::null(),
                ptr::null(),
                SW_SHOW,
            )
        };
        if (res as isize) <= 32 {
            return Err("无法调用默认浏览器打开链接".to_string());
        }
        Ok(())
    }

    pub fn open_url_incognito(url: &str) -> Result<String, String> {
        validate_safe_openai_url(url)?;

        let chrome_candidates = [
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        ];
        for path in chrome_candidates {
            if std::path::Path::new(path).is_file() {
                Command::new(path)
                    .args(["--incognito", url])
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                    .map_err(|e| format!("启动 Chrome 无痕窗口失败: {e}"))?;
                return Ok("Chrome 无痕窗口".to_string());
            }
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let p = PathBuf::from(local).join(r"Google\Chrome\Application\chrome.exe");
            if p.is_file() {
                Command::new(&p)
                    .args(["--incognito", url])
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                    .map_err(|e| format!("启动 Chrome 无痕窗口失败: {e}"))?;
                return Ok("Chrome 无痕窗口".to_string());
            }
        }

        let edge_candidates = [
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        ];
        for path in edge_candidates {
            if std::path::Path::new(path).is_file() {
                Command::new(path)
                    .args(["-inprivate", url])
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                    .map_err(|e| format!("启动 Edge 隐私窗口失败: {e}"))?;
                return Ok("Edge 隐私窗口".to_string());
            }
        }

        open_url_default_browser(url)?;
        Ok("默认浏览器".to_string())
    }
}

#[cfg(windows)]
pub use imp::*;

pub fn is_dpapi_active() -> bool {
    cfg!(windows)
}

pub fn validate_safe_openai_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    let rest = trimmed
        .strip_prefix("https://")
        .ok_or_else(|| "仅允许打开官方 OpenAI / ChatGPT HTTPS 登录链接".to_string())?;
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .to_lowercase();
    const ALLOWED: &[&str] = &[
        "auth.openai.com",
        "chatgpt.com",
        "chat.openai.com",
        "platform.openai.com",
    ];
    if !ALLOWED.contains(&host.as_str()) {
        return Err(format!("拒绝打开非官方域名链接: {host}"));
    }
    Ok(())
}

pub fn seal_auth_payload(auth_data: &Value) -> Result<Value, String> {
    let raw = serde_json::to_vec(auth_data).map_err(|e| format!("序列化凭证失败: {e}"))?;
    #[cfg(windows)]
    {
        let cipher = protect_bytes(&raw)?;
        Ok(json!({
            "encoding": "dpapi-b64-v1",
            "data": B64.encode(&cipher),
        }))
    }
    #[cfg(not(windows))]
    {
        Ok(json!({
            "encoding": "plain-b64-v1",
            "data": B64.encode(&raw),
        }))
    }
}

pub fn unseal_auth_payload(envelope: &Value) -> Result<Value, String> {
    let encoding = envelope
        .get("encoding")
        .and_then(Value::as_str)
        .ok_or_else(|| "凭证信封格式无效：缺少 encoding".to_string())?;
    let data_b64 = envelope
        .get("data")
        .and_then(Value::as_str)
        .ok_or_else(|| "凭证信封格式无效：缺少 data".to_string())?;
    let blob = B64
        .decode(data_b64.as_bytes())
        .map_err(|e| format!("凭证 Base64 解码失败: {e}"))?;

    let raw = match encoding {
        "dpapi-b64-v1" => {
            #[cfg(windows)]
            {
                unprotect_bytes(&blob)?
            }
            #[cfg(not(windows))]
            {
                return Err("当前平台不支持 Windows DPAPI 解密".to_string());
            }
        }
        "plain-b64-v1" => blob,
        other => return Err(format!("不支持的凭证信封编码: {other}")),
    };

    let parsed: Value =
        serde_json::from_slice(&raw).map_err(|e| format!("解密后凭证 JSON 解析失败: {e}"))?;
    if !parsed.is_object() {
        return Err("解密后的凭证内容不是 JSON 对象".to_string());
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_roundtrip_matches_envelope_schema() {
        let sample = json!({
            "auth_mode": "chatgpt",
            "tokens": {
                "access_token": "test-access",
                "refresh_token": "test-refresh"
            }
        });
        let sealed = seal_auth_payload(&sample).expect("seal");
        assert_eq!(
            sealed.get("encoding").and_then(Value::as_str),
            Some("dpapi-b64-v1")
        );
        let unsealed = unseal_auth_payload(&sealed).expect("unseal");
        assert_eq!(unsealed, sample);
    }

    #[test]
    fn safe_openai_url_validation() {
        assert!(validate_safe_openai_url("https://auth.openai.com/oauth/authorize?foo=1").is_ok());
        assert!(validate_safe_openai_url("https://chatgpt.com/codex").is_ok());
        assert!(validate_safe_openai_url("http://auth.openai.com/login").is_err());
        assert!(validate_safe_openai_url("https://evil.example.com/phish").is_err());
    }
}
