//! Windows transport. Persist a device token, never the account password.
//! HTTP redirects are disabled so credentials stay on the approved origin.
use serde::{Deserialize, Serialize};
use serde_json::Value;
#[cfg(test)]
use serde_json::json;
use std::{
    cell::RefCell,
    ffi::c_void,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use windows_sys::Win32::{
    Foundation::LocalFree, Networking::WinHttp::*, Security::Cryptography::*,
};

type R<T> = Result<T, String>;

#[derive(Clone, Serialize, Deserialize)]
pub struct Client {
    pub origin: String,
    pub library: String,
    token: String,
    #[serde(skip)]
    paused: Arc<AtomicBool>,
}
pub(crate) const PAUSED: &str = "已暂停同步，待发内容保留在本机。";

const LOGIN: &str = "/v2/device/login";

// No Clone, Debug or Serialize. Move the field to the network thread on submit.
#[derive(Default)]
pub struct Password(pub String);

impl Drop for Password {
    fn drop(&mut self) {
        let mut bytes = std::mem::take(&mut self.0).into_bytes();
        // A shorter edit may still leave bytes beyond the current string length.
        bytes.resize(bytes.capacity(), 0);
        wipe(&mut bytes);
    }
}

fn wipe(bytes: &mut [u8]) {
    for byte in bytes {
        // SAFETY: each byte is exclusively borrowed. Volatile writes prevent
        // the compiler from discarding the final wipe before deallocation.
        unsafe { std::ptr::write_volatile(byte, 0) }
    }
}

fn valid_token(token: &str) -> bool {
    token.len() == 64
        && token
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

struct Handle(*mut c_void);
thread_local! {
    // A sync round owns a dedicated thread. Keep the WinHTTP connection and
    // its parent session alive for that round only, never across origins.
    static CONNECTION: RefCell<Option<(String, Handle, Handle)>> = const { RefCell::new(None) };
}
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
        if !valid_token(token) {
            return Err("设备凭据无效，请重新登录".into());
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
        let req = CONNECTION.with_borrow_mut(|cached| {
            if cached.as_ref().is_none_or(|(url, _, _)| url != origin) {
                let session = handle(WinHttpOpen(
                    windows_sys::w!("WNote"),
                    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                    null(),
                    null(),
                    0,
                ))?;
                let conn = handle(WinHttpConnect(session.0, wide(host).as_ptr(), port, 0))?;
                *cached = Some((origin.to_owned(), conn, session));
            }
            let (_, conn, _) = cached.as_ref().unwrap();
            handle(WinHttpOpenRequest(
                conn.0,
                wide(method).as_ptr(),
                wide(path).as_ptr(),
                null(),
                null(),
                null(),
                if secure { WINHTTP_FLAG_SECURE } else { 0 },
            ))
        })?;
        // WinHTTP can finish sending into local buffers before the server
        // receives the upload. Allow both phases at least four seconds/MiB.
        let transfer_ms = (len / 256).clamp(30_000, 300_000) as i32;
        check(WinHttpSetTimeouts(
            req.0,
            8000,
            10000,
            transfer_ms,
            transfer_ms,
        ))?;
        let policy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        check(WinHttpSetOption(
            req.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&raw const policy).cast(),
            4,
        ))?;
        let disabled = WINHTTP_DISABLE_COOKIES;
        check(WinHttpSetOption(
            req.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&raw const disabled).cast(),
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
            if path == LOGIN {
                // Never echo an untrusted login response back to the user.
                return Err(match status {
                    401 => "账户或密码不正确，请重新输入。".into(),
                    403 => "登录被拒绝，请核对服务网址。".into(),
                    404 => "此服务未提供设备登录，请核对网址及服务版本。".into(),
                    429 => "登录尝试过于频繁，请稍后再试。".into(),
                    _ => format!("登录失败（HTTP {status}），请核对网址及服务设置。"),
                });
            }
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

fn login_body(username: &str, password: &Password) -> R<Vec<u8>> {
    #[derive(Serialize)]
    struct Credentials<'a> {
        username: &'a str,
        password: &'a str,
        name: &'static str,
    }
    let username = username.trim();
    if username.is_empty() || password.0.is_empty() {
        return Err("请填写账户和密码。".into());
    }
    let len = username.len().saturating_add(password.0.len());
    if len > 64 * 1024 {
        return Err("账户或密码过长。".into());
    }
    // Allocate once, even if every byte needs a six-byte JSON escape.
    let mut data = Vec::with_capacity(6 * len + 128);
    serde_json::to_writer(
        &mut data,
        &Credentials {
            username,
            password: &password.0,
            name: "WNote · Windows",
        },
    )
    .map_err(|_| "无法生成登录请求")?;
    Ok(data)
}

pub fn login(origin: &str, username: &str, password: Password) -> R<Client> {
    let mut body = login_body(username, &password)?;
    drop(password);
    let response = request(origin, "POST", LOGIN, None, &body, false);
    wipe(&mut body);
    let (_, mut data) = response?;
    let grant = decode_login(origin, &data);
    wipe(&mut data);
    grant
}

fn decode_login(origin: &str, data: &[u8]) -> R<Client> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Grant {
        library_id: String,
        device_id: String,
        token: String,
        expires_at: u64,
    }
    let grant: Grant = decode(data)?;
    crate::files::validate_id(&grant.library_id)?;
    crate::files::validate_id(&grant.device_id)?;
    if !valid_token(&grant.token) || grant.expires_at == 0 {
        return Err("服务返回的设备授权无效。".into());
    }
    Ok(Client {
        origin: origin.to_owned(),
        library: grant.library_id,
        token: grant.token,
        paused: Default::default(),
    })
}
pub fn browse(origin: &str, note: Option<&str>) -> R<()> {
    endpoint(origin)?;
    let url = if let Some(id) = note {
        crate::files::validate_id(id)?;
        format!("{origin}/#history={id}")
    } else {
        format!("{origin}/")
    };
    open_browser(&url)
}

pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

pub fn open_repository() -> R<()> {
    open_browser(REPOSITORY)
}

pub fn open_http_link(url: &str) -> R<()> {
    const INVALID: &str = "只允许打开不含登录凭据的完整 HTTP 或 HTTPS 网页地址。";
    let (scheme, rest) = url.split_once("://").ok_or(INVALID)?;
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        || url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '\\' | '"' | '\''))
    {
        return Err(INVALID.into());
    }
    let authority = rest.split(['/', '?', '#']).next().ok_or(INVALID)?;
    let port = if let Some(ip) = authority.strip_prefix('[') {
        let (host, tail) = ip.split_once(']').ok_or(INVALID)?;
        host.parse::<std::net::Ipv6Addr>().map_err(|_| INVALID)?;
        if tail.is_empty() {
            None
        } else {
            Some(tail.strip_prefix(':').ok_or(INVALID)?)
        }
    } else {
        let (host, port) = authority
            .split_once(':')
            .map_or((authority, None), |(h, p)| (h, Some(p)));
        let host = host.strip_suffix('.').unwrap_or(host);
        if host.split('.').any(|part| {
            part.is_empty()
                || part.starts_with('-')
                || part.ends_with('-')
                || part.chars().any(|c| !c.is_alphanumeric() && c != '-')
        }) {
            return Err(INVALID.into());
        }
        port
    };
    if port.is_some_and(|p| {
        !p.bytes().all(|b| b.is_ascii_digit()) || p.parse::<u16>().unwrap_or(0) == 0
    }) {
        return Err(INVALID.into());
    }
    open_browser(url)
}

#[cfg(test)]
thread_local! {
    pub(crate) static BROWSER_REQUESTS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn open_browser(url: &str) -> R<()> {
    BROWSER_REQUESTS.with_borrow_mut(|requests| requests.push(url.to_owned()));
    Ok(())
}

#[cfg(not(test))]
fn open_browser(url: &str) -> R<()> {
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    // SAFETY: only the fixed repository or a validated HTTP(S) URL reaches the shell.
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            windows_sys::w!("open"),
            wide(url).as_ptr(),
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
    pub(crate) fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
    }
    pub fn revoke(&self) -> R<()> {
        match request(
            &self.origin,
            "DELETE",
            "/v2/device/session",
            Some(&self.token),
            &[],
            false,
        ) {
            Ok((204, _)) => Ok(()),
            Err(e) if e.starts_with("HTTP 401 ") => Ok(()),
            _ => Err("设备授权未能自动撤销，请在网页版的设备列表中核对。".into()),
        }
    }

    pub fn same_device(&self, other: &Self) -> bool {
        self.origin == other.origin && self.token == other.token
    }

    fn send(&self, method: &str, path: &str, body: &[u8], binary: bool) -> R<Vec<u8>> {
        if self.paused.load(Ordering::Acquire) {
            return Err(PAUSED.into());
        }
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
            return Err("无法访问本机设备凭据，请重新登录".into());
        }
        let plain = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let result = plain.to_vec();
        wipe(plain);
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
    let mut plain = protect(&mut data, false)?;
    let decoded = decode(&plain);
    wipe(&mut plain);
    let (client, paused): (Client, bool) = decoded?;
    endpoint(&client.origin)?;
    crate::files::validate_id(&client.library)?;
    if !valid_token(&client.token) {
        return Err("设备凭据无效，请重新登录".into());
    }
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
    let encrypted = protect(&mut bytes, true);
    wipe(&mut bytes);
    let encrypted = encrypted?;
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
    fn cached_connection_never_crosses_origins() -> R<()> {
        use std::{
            io::{Read, Write},
            net::TcpListener,
        };
        let servers = [
            TcpListener::bind("127.0.0.1:0").unwrap(),
            TcpListener::bind("127.0.0.1:0").unwrap(),
        ];
        for (n, listener) in servers.into_iter().enumerate() {
            let origin = format!("http://{}", listener.local_addr().unwrap());
            let server = std::thread::spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                let mut header = Vec::new();
                while !header.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    socket.read_exact(&mut byte).unwrap();
                    header.push(byte[0]);
                }
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: 1\r\nConnection: close\r\n\r\n{n}"
                )
                .unwrap();
            });
            let (_, response) = request(&origin, "GET", "/v2/info", None, &[], false)?;
            server.join().unwrap();
            assert_eq!(response, [b'0' + n as u8]);
        }
        Ok(())
    }

    #[test]
    fn external_urls_never_open_commands_credentials_or_local_paths() {
        BROWSER_REQUESTS.with_borrow_mut(Vec::clear);
        for invalid in [
            "file:///C:/note.md",
            "javascript:alert(1)",
            "mailto:a@b",
            "https:///no-host",
            "https://a@b/path",
            "http://a:b@host",
            "http://a%40host",
            "https://../",
            "https://a\\file",
            "http://a/\"hi",
            "http://a/\0",
            "https://a/\n",
            "https://a/b c",
            "http://[::1]@foo",
            "http://a:0",
            "https://a:99999",
        ] {
            assert!(open_http_link(invalid).is_err());
        }
        let links = [
            "https://example.invalid/a%20b?q=x#anchor",
            "http://[::1]:8080/",
            "https://示例.测试/路径",
        ];
        for valid in links {
            open_http_link(valid).unwrap();
        }
        assert_eq!(BROWSER_REQUESTS.take(), links);
    }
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
    fn login_preserves_password_and_rejects_invalid_grants() {
        let password = Password("  含 空格\t\"\\\n ".into());
        let payload: Value = decode(&login_body("  admin  ", &password).unwrap()).unwrap();
        assert_eq!(payload["username"], "admin");
        assert_eq!(payload["name"], "WNote · Windows");
        assert!(payload["password"] == password.0);
        assert!(login_body(" ", &password).is_err());
        assert!(login_body("admin", &Password::default()).is_err());

        let parse =
            |grant: &Value| decode_login("https://example.invalid", grant.to_string().as_bytes());
        let valid = json!({
            "libraryId":"0".repeat(26),"deviceId":"1".repeat(26),
            "token":"a".repeat(64),"expiresAt":u64::MAX
        });
        assert!(parse(&valid).is_ok());
        for (field, bad) in [
            ("token", json!("bad\nheader")),
            ("token", json!("a".repeat(63))),
            ("expiresAt", json!(0)),
            ("deviceId", json!("../wrong")),
            ("libraryId", json!(null)),
        ] {
            let mut malformed = valid.clone();
            malformed[field] = bad;
            assert!(parse(&malformed).is_err());
        }
    }
}
