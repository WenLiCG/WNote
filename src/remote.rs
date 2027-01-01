//! Windows transport. Only the paired device token lives on this machine.
//! HTTP redirects are disabled so credentials stay on the approved origin.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    ffi::c_void,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Networking::WinHttp::*,
    Security::Cryptography::*,
    UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
};

type R<T> = Result<T, String>;

#[derive(Clone, Serialize, Deserialize)]
pub struct Client {
    pub origin: String,
    pub library: String,
    token: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pair {
    pub user_code: String,
    device_code: String,
    pub interval_sec: u64,
    pub expires_at: u64,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

struct Handle(*mut c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: owned synchronous WinHTTP handle, closed once in reverse creation order.
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}
fn handle(ptr: *mut c_void) -> R<Handle> {
    if ptr.is_null() {
        Err(os_error())
    } else {
        Ok(Handle(ptr))
    }
}
fn os_error() -> String {
    format!("网络连接失败，{}", std::io::Error::last_os_error())
}
fn check(ok: i32) -> R<()> {
    if ok == 0 { Err(os_error()) } else { Ok(()) }
}

fn endpoint(origin: &str) -> R<(&str, u16, bool)> {
    let (host, secure) = if let Some(v) = origin.strip_prefix("https://") {
        (v, true)
    } else if let Some(v) = origin.strip_prefix("http://") {
        (v, false)
    } else {
        return Err("请填写完整的 https:// 服务地址".into());
    };
    let (host, port) = match host.split_once(':') {
        Some((h, p)) if !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()) => {
            (h, p.parse::<u16>().map_err(|_| "端口无效")?)
        }
        _ => (host, if secure { 443 } else { 80 }),
    };
    if port == 0
        || host.len() > 253
        || host.split('.').any(|part| {
            part.is_empty()
                || part.len() > 63
                || part.starts_with('-')
                || part.ends_with('-')
                || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return Err("仅填写服务的域名和可选端口，不含路径或账号".into());
    }
    if !secure && host != "localhost" && host != "127.0.0.1" {
        return Err("远程同步必须使用 HTTPS".into());
    }
    Ok((host, port, secure))
}

fn request(
    origin: &str,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: &[u8],
    binary: bool,
) -> R<(u32, Vec<u8>)> {
    let (host, port, secure) = endpoint(origin)?;
    if !path.starts_with("/v2/") || path.bytes().any(|b| b.is_ascii_control() || b == b'\\') {
        return Err("无效的同步路径".into());
    }
    let mut headers = if binary {
        "Content-Type: application/octet-stream\r\n"
    } else {
        "Content-Type: application/json\r\n"
    }
    .to_owned();
    if let Some(token) = token {
        if token.is_empty() || token.len() > 2048 || !token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("设备凭据无效，请重新配对".into());
        }
        headers.push_str(&format!("Authorization: Bearer {token}\r\n"));
    }
    let len = u32::try_from(body.len()).map_err(|_| "请求过大")?;
    let headers = wide(&headers);
    let limit = if binary && method == "GET" {
        64 * 1024 * 1024
    } else {
        4 * 1024 * 1024
    };
    // SAFETY: synchronous calls only. Strings are nul-terminated for each call,
    // body remains borrowed through receipt, and each output buffer has its stated size.
    unsafe {
        let session = handle(WinHttpOpen(
            windows_sys::w!("WNote/0.5"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ))?;
        check(WinHttpSetTimeouts(session.0, 8000, 10000, 30000, 30000))?;
        let conn = handle(WinHttpConnect(session.0, wide(host).as_ptr(), port, 0))?;
        let req = handle(WinHttpOpenRequest(
            conn.0,
            wide(method).as_ptr(),
            wide(path).as_ptr(),
            null(),
            null(),
            null(),
            if secure { WINHTTP_FLAG_SECURE } else { 0 },
        ))?;
        let policy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        check(WinHttpSetOption(
            req.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&raw const policy).cast(),
            4,
        ))?;
        check(WinHttpSendRequest(
            req.0,
            headers.as_ptr(),
            (headers.len() - 1) as u32,
            if len == 0 {
                null()
            } else {
                body.as_ptr().cast()
            },
            len,
            len,
            0,
        ))?;
        check(WinHttpReceiveResponse(req.0, null_mut()))?;
        let mut status = 0u32;
        let mut size = 4u32;
        check(WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&raw mut status).cast(),
            &mut size,
            null_mut(),
        ))?;
        let mut out = Vec::new();
        let mut chunk = vec![0u8; 65536];
        loop {
            let mut n = 0;
            check(WinHttpReadData(
                req.0,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut n,
            ))?;
            if n == 0 {
                break;
            }
            if out.len() + n as usize > limit {
                return Err("服务响应超过限制".into());
            }
            out.extend_from_slice(&chunk[..n as usize]);
        }
        if !(200..300).contains(&status) {
            let problem = serde_json::from_slice::<Value>(&out).ok();
            let code = problem
                .as_ref()
                .and_then(|x| x["code"].as_str())
                .filter(|s| {
                    s.len() < 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                })
                .unwrap_or("request_failed");
            return Err(format!("HTTP {status} {code}"));
        }
        Ok((status, out))
    }
}

fn decode<T: serde::de::DeserializeOwned>(body: &[u8]) -> R<T> {
    serde_json::from_slice(body).map_err(|_| "服务响应格式有误，请检查地址及版本".into())
}

pub fn begin(origin: &str) -> R<Pair> {
    let body = json!({"name":"WNote · Windows"}).to_string();
    let (_, data) = request(
        origin,
        "POST",
        "/v2/pair/request",
        None,
        body.as_bytes(),
        false,
    )?;
    decode_pair(&data)
}
fn decode_pair(data: &[u8]) -> R<Pair> {
    let pair: Pair = decode(data)?;
    // The only value shown and copied is the v2 short code. Reject arbitrary
    // server-supplied clipboard text, including whitespace and control bytes.
    if pair.user_code.len() != 10
        || !pair.user_code.bytes().all(|b| b.is_ascii_hexdigit())
        || pair.device_code.len() != 64
        || !pair.device_code.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("服务返回的配对信息无效".into());
    }
    Ok(pair)
}
pub fn poll(origin: &str, pair: &Pair) -> R<Option<Client>> {
    let body = json!({"deviceCode":pair.device_code}).to_string();
    let (code, data) = request(
        origin,
        "POST",
        "/v2/pair/poll",
        None,
        body.as_bytes(),
        false,
    )?;
    if code == 202 {
        return Ok(None);
    }
    #[derive(Deserialize)]
    struct Grant {
        #[serde(rename = "libraryId")]
        library: String,
        token: String,
    }
    let grant: Grant = decode(&data)?;
    crate::files::validate_id(&grant.library)?;
    Ok(Some(Client {
        origin: origin.to_owned(),
        library: grant.library,
        token: grant.token,
    }))
}
pub fn browse(origin: &str, note: Option<&str>, devices: bool) -> R<()> {
    endpoint(origin)?;
    let url = if let Some(id) = note {
        crate::files::validate_id(id)?;
        format!("{origin}/#history={id}")
    } else if devices {
        format!("{origin}/#devices")
    } else {
        format!("{origin}/")
    };
    // SAFETY: open only a validated web origin, never a shell command or local path.
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            windows_sys::w!("open"),
            wide(&url).as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        Err("无法打开浏览器".into())
    } else {
        Ok(())
    }
}

impl Client {
    fn send(&self, method: &str, path: &str, body: &[u8], binary: bool) -> R<Vec<u8>> {
        let path = format!("/v2/libraries/{}{path}", self.library);
        request(&self.origin, method, &path, Some(&self.token), body, binary).map(|r| r.1)
    }

    pub fn json(&self, method: &str, path: &str, data: Option<&Value>) -> R<Value> {
        let body = data.map(Value::to_string).unwrap_or_default();
        decode(&self.send(method, path, body.as_bytes(), false)?)
    }

    pub fn get(&self, path: &str) -> R<Vec<u8>> {
        self.send("GET", path, &[], true)
    }

    pub fn put(&self, path: &str, body: &[u8]) -> R<()> {
        self.send("PUT", path, body, true).map(|_| ())
    }
}

// No secrets in library.sqlite, the Markdown tree, or portable backups.
fn protect(data: &mut [u8], encrypt: bool) -> R<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len().try_into().map_err(|_| "凭据过大")?,
        pbData: data.as_mut_ptr(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: DPAPI owns the result until LocalFree. Protect for the current user only.
    unsafe {
        let result = if encrypt {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if result == 0 || output.pbData.is_null() {
            return Err("无法访问本机设备凭据，请重新配对".into());
        }
        let plain = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let result = plain.to_vec();
        plain.fill(0);
        LocalFree(output.pbData.cast());
        Ok(result)
    }
}
fn config(root: &Path) -> R<PathBuf> {
    use sha2::{Digest, Sha256};
    use std::os::windows::ffi::OsStrExt;
    let folder = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("找不到本机配置目录")?)
        .join("WNoteSync");
    let key = Sha256::digest(
        root.as_os_str()
            .encode_wide()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    );
    Ok(folder.join(format!("{key:x}.dpapi")))
}
pub fn load(root: &Path) -> R<Option<(Client, bool)>> {
    let file = config(root)?;
    if !crate::files::present(&file)? {
        return Ok(None);
    }
    crate::files::regular(&file, false)?;
    let mut data = std::fs::read(&file).map_err(|e| e.to_string())?;
    let (client, paused): (Client, bool) = decode(&protect(&mut data, false)?)?;
    endpoint(&client.origin)?;
    crate::files::validate_id(&client.library)?;
    Ok(Some((client, paused)))
}
pub fn remember(root: &Path, client: &Client, paused: bool) -> R<()> {
    use sha2::{Digest, Sha256};
    use std::io::Write;
    let file = config(root)?;
    let dir = file.parent().ok_or("配置路径无效")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    crate::files::regular(dir, true)?;
    let mut bytes = serde_json::to_vec(&(client, paused)).map_err(|e| e.to_string())?;
    let encrypted = protect(&mut bytes, true)?;
    bytes.fill(0);
    let tmp = dir.join(format!("{}.partial", ulid::Ulid::new()));
    let mut f = std::fs::File::create_new(&tmp).map_err(|e| e.to_string())?;
    let result = (|| {
        f.write_all(&encrypted)
            .and_then(|_| f.sync_all())
            .map_err(|e| e.to_string())?;
        drop(f);
        if crate::files::present(&file)? {
            crate::files::regular(&file, false)?;
            let prev = std::fs::read(&file).map_err(|e| e.to_string())?;
            crate::files::replace_checked(&file, &tmp, &Sha256::digest(prev).into())
        } else {
            crate::files::move_new(&tmp, &file).map_err(|e| e.to_string())
        }
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result
}

#[cfg(test)]
mod interop;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn origins_are_not_commands_or_credential_forwarders() {
        for bad in [
            "https://host/path",
            "https://x?bad",
            "http://example.net",
            "https://a@b",
            "https://a%20b",
            "https://a#b",
            "http://localhost.bad",
            "https://x:0",
            "https://a\r\nx",
        ] {
            assert!(endpoint(bad).is_err(), "{bad}");
        }
        assert_eq!(
            endpoint("https://example.workers.dev").unwrap(),
            ("example.workers.dev", 443, true)
        );
        assert!(endpoint("http://127.0.0.1:8787").is_ok());
    }
    #[test]
    fn local_credentials_round_trip() {
        let mut data = b"ephemeral-test".to_vec();
        let mut encrypted = protect(&mut data, true).unwrap();
        assert_ne!(data, encrypted);
        assert_eq!(data, protect(&mut encrypted, false).unwrap());
    }

    #[test]
    fn clipboard_accepts_only_a_short_pairing_code() {
        let parse = |code: &str| {
            let payload = json!({
                "userCode": code, "deviceCode": "0".repeat(64),
                "intervalSec": 2, "expiresAt": 0
            });
            decode_pair(payload.to_string().as_bytes())
        };
        assert!(parse("012345ABCD").is_ok());
        for code in ["", "012345678", "0123456789A", "012345678\n", "01234x6789"] {
            assert!(parse(code).is_err());
        }
    }
}
