//! Update manifest fetching, version comparison and self-replacement for the
//! portable Windows executable.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr;

use serde::Deserialize;
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
};

/// JSON manifest published by the update server.
///
/// ```json
/// {
///   "version": "0.2.0",
///   "url": "https://example.com/craftdb-0.2.0.exe",
///   "notes": "本次更新…",
///   "page_url": "https://example.com/releases/0.2.0"
/// }
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct UpdateManifest {
    pub version: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default, alias = "release_notes")]
    pub notes: String,
    #[serde(default, alias = "release_url")]
    pub page_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UrlParts {
    pub secure: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
}

pub fn parse_manifest(text: &str) -> Result<UpdateManifest, String> {
    let text = text.trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        return Err("更新清单为空".into());
    }
    let manifest: UpdateManifest =
        serde_json::from_str(text).map_err(|error| format!("解析更新清单失败：{error}"))?;
    if manifest.version.trim().is_empty() {
        return Err("更新清单缺少 version".into());
    }
    Ok(manifest)
}

/// Parses `version` into numeric components, ignoring a leading `v` and any
/// suffix after the numeric parts (`0.2.0-beta` -> `[0, 2, 0]`).
fn version_parts(version: &str) -> Vec<u64> {
    let version = version.trim();
    let version = version
        .strip_prefix('v')
        .or_else(|| version.strip_prefix('V'))
        .unwrap_or(version);
    version
        .split('.')
        .map(|part| {
            let digits: String = part.chars().take_while(|character| character.is_ascii_digit()).collect();
            digits.parse::<u64>().unwrap_or(0)
        })
        .collect()
}

/// Returns true when `latest` is a strictly higher version than `current`.
pub fn is_newer(latest: &str, current: &str) -> bool {
    let latest = version_parts(latest);
    let current = version_parts(current);
    let length = latest.len().max(current.len());
    for index in 0..length {
        let left = latest.get(index).copied().unwrap_or(0);
        let right = current.get(index).copied().unwrap_or(0);
        if left != right {
            return left > right;
        }
    }
    false
}

pub fn parse_url(url: &str) -> Result<UrlParts, String> {
    let url = url.trim();
    let Some((scheme, rest)) = url.split_once("://") else {
        return Err("更新地址必须以 http:// 或 https:// 开头".into());
    };
    let secure = match scheme.to_ascii_lowercase().as_str() {
        "https" => true,
        "http" => false,
        _ => return Err(format!("不支持的更新地址协议：{scheme}")),
    };
    let (authority, path) = match rest.find(['/', '?']) {
        Some(index) if rest[index..].starts_with('?') => {
            (&rest[..index], format!("/{}", &rest[index..]))
        }
        Some(index) => (&rest[..index], rest[index..].to_string()),
        None => (rest, "/".to_string()),
    };
    if authority.is_empty() {
        return Err("更新地址缺少主机名".into());
    }
    if authority.contains('@') {
        return Err("更新地址不支持包含用户信息".into());
    }
    let (host, port) = if let Some(stripped) = authority.strip_prefix('[') {
        let Some((host, tail)) = stripped.split_once(']') else {
            return Err("更新地址的 IPv6 主机格式无效".into());
        };
        let port = if let Some(port) = tail.strip_prefix(':') {
            port.parse::<u16>()
                .map_err(|_| "更新地址的端口无效".to_string())?
        } else if tail.is_empty() {
            if secure { 443 } else { 80 }
        } else {
            return Err("更新地址的主机格式无效".into());
        };
        (format!("[{host}]"), port)
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        let port = port
            .parse::<u16>()
            .map_err(|_| "更新地址的端口无效".to_string())?;
        if host.is_empty() {
            return Err("更新地址缺少主机名".into());
        }
        (host.to_string(), port)
    } else {
        (
            authority.to_string(),
            if secure { 443 } else { 80 },
        )
    };
    if host.is_empty() || host == "[]" {
        return Err("更新地址缺少主机名".into());
    }
    Ok(UrlParts {
        secure,
        host,
        port,
        path: if path.is_empty() { "/".into() } else { path },
    })
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

struct InternetHandle(*mut c_void);

impl Drop for InternetHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                windows_sys::Win32::Networking::WinHttp::WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn winhttp_error(api: &str) -> String {
    let code = unsafe { GetLastError() };
    format!("{api} 失败（WinHTTP 错误 {code}）")
}

/// Performs a blocking HTTP(S) GET using WinHTTP with timeouts. Intended to
/// run on a background thread. Responses larger than `max_bytes` are rejected.
pub fn http_get(url: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    let parts = parse_url(url)?;
    let agent = wide("CraftDB");
    let session = unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        )
    };
    if session.is_null() {
        return Err(winhttp_error("WinHttpOpen"));
    }
    let session = InternetHandle(session);
    unsafe {
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 20_000);
    }
    let host = wide(&parts.host);
    let connect = unsafe { WinHttpConnect(session.0, host.as_ptr(), parts.port, 0) };
    if connect.is_null() {
        return Err(winhttp_error("WinHttpConnect"));
    }
    let connect = InternetHandle(connect);
    let verb = wide("GET");
    let object = wide(&parts.path);
    let flags = if parts.secure { WINHTTP_FLAG_SECURE } else { 0 };
    let request = unsafe {
        WinHttpOpenRequest(
            connect.0,
            verb.as_ptr(),
            object.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            flags,
        )
    };
    if request.is_null() {
        return Err(winhttp_error("WinHttpOpenRequest"));
    }
    let request = InternetHandle(request);
    if unsafe { WinHttpSendRequest(request.0, ptr::null(), 0, ptr::null(), 0, 0, 0) } == 0 {
        return Err(winhttp_error("WinHttpSendRequest"));
    }
    if unsafe { WinHttpReceiveResponse(request.0, ptr::null_mut()) } == 0 {
        return Err(winhttp_error("WinHttpReceiveResponse"));
    }
    let mut status: u32 = 0;
    let mut status_len = std::mem::size_of::<u32>() as u32;
    if unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&mut status as *mut u32).cast::<c_void>(),
            &mut status_len,
            ptr::null_mut(),
        )
    } == 0
    {
        return Err(winhttp_error("WinHttpQueryHeaders"));
    }
    if !(200..300).contains(&status) {
        return Err(format!("下载失败：HTTP {status}"));
    }
    let mut body = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        let mut read: u32 = 0;
        if unsafe {
            WinHttpReadData(
                request.0,
                buffer.as_mut_ptr().cast::<c_void>(),
                buffer.len() as u32,
                &mut read,
            )
        } == 0
        {
            return Err(winhttp_error("WinHttpReadData"));
        }
        if read == 0 {
            break;
        }
        if body.len() + read as usize > max_bytes {
            return Err(format!(
                "响应超过大小上限（{} 字节）",
                max_bytes
            ));
        }
        body.extend_from_slice(&buffer[..read as usize]);
    }
    Ok(body)
}

pub fn fetch_text(url: &str, max_bytes: usize) -> Result<String, String> {
    let bytes = http_get(url, max_bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(text.trim_start_matches('\u{feff}').to_string())
}

/// Downloads the installer executable to a temporary path and returns it.
pub fn download_update(url: &str, destination: &Path) -> Result<PathBuf, String> {
    let bytes = http_get(url, 256 * 1024 * 1024)?;
    if bytes.is_empty() {
        return Err("下载的更新文件为空".into());
    }
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("创建更新目录失败：{error}"))?;
    }
    let temp = destination.with_extension("download");
    std::fs::write(&temp, &bytes).map_err(|error| format!("写入更新文件失败：{error}"))?;
    if destination.exists() {
        std::fs::remove_file(destination).map_err(|error| format!("替换旧更新文件失败：{error}"))?;
    }
    std::fs::rename(&temp, destination).map_err(|error| format!("保存更新文件失败：{error}"))?;
    Ok(destination.to_path_buf())
}

fn sanitize_version(version: &str) -> String {
    let cleaned: String = version
        .trim()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "latest".into()
    } else {
        cleaned
    }
}

/// Destination file for a downloaded update under the app data directory.
pub fn download_path(data_dir: &Path, version: &str) -> PathBuf {
    data_dir
        .join("updates")
        .join(format!("craftdb-{}.exe", sanitize_version(version)))
}

fn powershell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// PowerShell script that waits for the current process to exit, replaces the
/// executable with the downloaded one, relaunches it and deletes itself.
pub fn installer_script(new_exe: &Path, target_exe: &Path) -> String {
    let new_exe = powershell_quote(&new_exe.display().to_string());
    let target_exe = powershell_quote(&target_exe.display().to_string());
    format!(
        "$ErrorActionPreference = 'SilentlyContinue'\r\n\
         $new = {new_exe}\r\n\
         $target = {target_exe}\r\n\
         for ($i = 0; $i -lt 120; $i++) {{\r\n\
         \x20   try {{\r\n\
         \x20       Move-Item -LiteralPath $new -Destination $target -Force -ErrorAction Stop\r\n\
         \x20       break\r\n\
         \x20   }} catch {{\r\n\
         \x20       Start-Sleep -Milliseconds 500\r\n\
         \x20   }}\r\n\
         }}\r\n\
         if (Test-Path -LiteralPath $target) {{ Start-Process -FilePath $target }}\r\n\
         Remove-Item -LiteralPath $PSCommandPath -Force\r\n"
    )
}

/// Writes the installer script (UTF-8 with BOM) and starts PowerShell hidden.
pub fn launch_installer(script_dir: &Path, new_exe: &Path, target_exe: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(script_dir).map_err(|error| format!("创建更新目录失败：{error}"))?;
    let script_path = script_dir.join("install-update.ps1");
    let script = installer_script(new_exe, target_exe);
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(script.as_bytes());
    std::fs::write(&script_path, bytes).map_err(|error| format!("写入更新脚本失败：{error}"))?;
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-File",
        ])
        .arg(&script_path)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|error| format!("启动更新脚本失败：{error}"))?;
    Ok(script_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_https_urls_and_ports() {
        let url = parse_url("https://example.com/releases/latest.json").unwrap();
        assert!(url.secure);
        assert_eq!(url.host, "example.com");
        assert_eq!(url.port, 443);
        assert_eq!(url.path, "/releases/latest.json");
        let url = parse_url("http://127.0.0.1:8080/update?x=1").unwrap();
        assert!(!url.secure);
        assert_eq!(url.host, "127.0.0.1");
        assert_eq!(url.port, 8080);
        assert_eq!(url.path, "/update?x=1");
        let url = parse_url("https://example.com?x=1").unwrap();
        assert_eq!(url.path, "/?x=1");
        assert!(parse_url("ftp://example.com/x").is_err());
        assert!(parse_url("example.com/x").is_err());
    }

    #[test]
    fn fetches_manifest_from_a_local_http_server() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request);
            let body = r#"{"version":"0.2.0","url":"http://127.0.0.1/new.exe","notes":"test"}"#;
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
        });
        let text = fetch_text(&format!("http://127.0.0.1:{port}/update.json"), 4096).unwrap();
        server.join().unwrap();
        let manifest = parse_manifest(&text).unwrap();
        assert_eq!(manifest.version, "0.2.0");
        assert_eq!(manifest.notes, "test");
    }

    #[test]
    fn compares_semantic_versions() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("v0.1.10", "0.1.9"));
        assert!(is_newer("0.1.1", "0.1"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0-beta", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
    }

    #[test]
    fn parses_update_manifest_with_aliases() {
        let manifest = parse_manifest(
            r#"{"version":"0.2.0","url":"https://example.com/craftdb.exe","release_notes":"fixes","release_url":"https://example.com/notes"}"#,
        )
        .unwrap();
        assert_eq!(manifest.version, "0.2.0");
        assert_eq!(manifest.url.as_deref(), Some("https://example.com/craftdb.exe"));
        assert_eq!(manifest.notes, "fixes");
        assert_eq!(manifest.page_url.as_deref(), Some("https://example.com/notes"));
        assert!(parse_manifest("{}").is_err());
        assert!(parse_manifest(" ").is_err());
    }

    #[test]
    fn builds_installer_script_and_download_path() {
        let script = installer_script(
            Path::new(r"C:\Temp\new'file.exe"),
            Path::new(r"C:\Apps\craftdb.exe"),
        );
        assert!(script.contains("$new = 'C:\\Temp\\new''file.exe'"));
        assert!(script.contains("$target = 'C:\\Apps\\craftdb.exe'"));
        assert!(script.contains("Move-Item -LiteralPath $new -Destination $target"));
        let path = download_path(Path::new(r"C:\data"), "0.2.0 beta");
        assert_eq!(path, Path::new(r"C:\data\updates\craftdb-0.2.0_beta.exe"));
    }
}
