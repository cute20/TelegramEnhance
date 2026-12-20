use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fs, io::Write, path::Path};
use uuid::Uuid;

#[cfg(target_os = "linux")]
#[path = "linux_secrets.rs"]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{protect, unprotect};

#[cfg(target_os = "linux")]
const SETTINGS: &str = "telegram.secret";
#[cfg(not(target_os = "linux"))]
const SETTINGS: &str = "telegram.dpapi";

#[cfg(not(target_os = "linux"))]
pub fn protect(_root: &Path, data: &[u8]) -> Result<Vec<u8>> {
    dpapi(data, true)
}

#[cfg(not(target_os = "linux"))]
pub fn unprotect(_root: &Path, data: &[u8]) -> Result<Vec<u8>> {
    dpapi(data, false)
}

#[cfg(windows)]
fn dpapi(bytes: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    let src = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into()?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut dst = CRYPT_INTEGER_BLOB::default();
    // DPAPI allocates dst. The input slice stays alive for the complete synchronous call.
    let ok = unsafe {
        if encrypt {
            CryptProtectData(
                &src,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut dst,
            )
        } else {
            CryptUnprotectData(
                &src,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut dst,
            )
        }
    };
    ensure!(
        ok != 0 && !dst.pbData.is_null(),
        "无法使用当前 Windows 用户保护或读取凭据，请确认登录账户和数据目录。"
    );
    // SAFETY: Windows returned cbData readable bytes allocated with LocalAlloc.
    unsafe {
        let result = std::slice::from_raw_parts(dst.pbData, dst.cbData as usize).to_vec();
        LocalFree(dst.pbData.cast());
        Ok(result)
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn dpapi(_: &[u8], _: bool) -> Result<Vec<u8>> {
    bail!("此平台暂不支持凭据保护。")
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Config {
    pub api_id: i32,
    pub api_hash: String,
    pub key: String,
    pub proxy: Proxy,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            api_id: 0,
            api_hash: String::new(),
            key: STANDARD.encode(rand::random::<[u8; 32]>()),
            proxy: Proxy::direct(),
        }
    }
}

fn read_settings(root: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(root.join(SETTINGS)) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => bail!("无法读取已保存的 Telegram 设置。"),
    }
}

fn write_settings(root: &Path, sealed: &[u8]) -> Result<()> {
    let temp = root.join(format!("telegram-{}.tmp", Uuid::new_v4()));
    let mut options = fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .write(true)
        .create_new(true)
        .open(&temp)
        .context("无法写入 Telegram 设置目录。")?;
    let written = file.write_all(sealed).and_then(|_| file.sync_all());
    drop(file);
    if written
        .and_then(|_| fs::rename(&temp, root.join(SETTINGS)))
        .is_err()
    {
        let _ = fs::remove_file(temp);
        bail!("无法保存 Telegram 设置，原设置已保留。");
    }
    Ok(())
}

impl Config {
    pub fn load(root: &Path) -> Result<Self> {
        let Some(data) = read_settings(root)? else {
            return Ok(Self::default());
        };
        #[cfg(target_os = "linux")]
        let plaintext = linux::open_settings(&data)?;
        #[cfg(not(target_os = "linux"))]
        let plaintext = unprotect(root, &data)?;
        let config: Self =
            serde_json::from_slice(&plaintext).context("Telegram 设置损坏，未覆盖原设置。")?;
        ensure!(
            STANDARD.decode(&config.key).is_ok_and(|k| k.len() == 32),
            "Telegram 会话密钥无效。"
        );
        Ok(config)
    }

    pub fn save(&self, root: &Path) -> Result<()> {
        let plaintext = serde_json::to_vec(self)?;
        fs::create_dir_all(root).context("无法创建 Telegram 设置目录。")?;
        #[cfg(target_os = "linux")]
        {
            linux::save_settings(root, &plaintext)
        }
        #[cfg(not(target_os = "linux"))]
        {
            write_settings(root, &protect(root, &plaintext)?)
        }
    }

    pub fn updated(&self, input: &Value) -> Result<Self> {
        let mut next = self.clone();
        if !input["apiId"].is_null() && input["apiId"].as_str() != Some("") {
            next.api_id = number(&input["apiId"])
                .and_then(|id| i32::try_from(id).ok())
                .filter(|id| *id > 0)
                .context("API ID 必须为正整数。")?;
        }
        let hash = input["apiHash"].as_str().unwrap_or_default().trim();
        if !hash.is_empty() {
            ensure!(
                hash.len() == 32 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
                "API Hash 应为 32 位十六进制字符。"
            );
            next.api_hash = hash.to_ascii_lowercase();
        } else {
            ensure!(
                next.api_id == self.api_id,
                "更换 API ID 时请同时填写对应的 API Hash。"
            );
        }
        if !input["proxy"].is_null() {
            next.proxy = self.proxy.updated(&input["proxy"])?;
        }
        Ok(next)
    }
}

fn number(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str()?.trim().parse().ok())
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Proxy {
    kind: String,
    host: String,
    port: u16,
    username: String,
    password: String,
}

impl Proxy {
    pub fn direct() -> Self {
        Self {
            kind: "DIRECT".into(),
            host: String::new(),
            port: 0,
            username: String::new(),
            password: String::new(),
        }
    }

    pub fn updated(&self, input: &Value) -> Result<Self> {
        let kind = input["type"].as_str().unwrap_or_default();
        match kind {
            "SYSTEM" | "DIRECT" => {
                return Ok(Self {
                    kind: kind.into(),
                    ..Self::direct()
                });
            }
            "HTTP" | "SOCKS5" => (),
            _ => bail!("请选择直连、系统代理、HTTP 或 SOCKS5。"),
        }
        let host = input["host"].as_str().unwrap_or_default().trim();
        let host = host
            .strip_prefix('[')
            .and_then(|h| h.strip_suffix(']'))
            .unwrap_or(host);
        ensure!(
            !host.is_empty()
                && host.len() <= 253
                && (host.parse::<std::net::IpAddr>().is_ok()
                    || host.split('.').all(|s| !s.is_empty()
                        && s.len() <= 63
                        && !s.starts_with('-')
                        && !s.ends_with('-')
                        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))),
            "代理主机仅填写有效域名或 IP，不包含协议、端口或账号。"
        );
        let port = number(&input["port"])
            .and_then(|n| u16::try_from(n).ok())
            .filter(|n| *n > 0)
            .context("代理端口需为 1 至 65535。")?;
        let username = input["username"].as_str().unwrap_or_default().trim();
        let password = input["password"].as_str().unwrap_or_default();
        ensure!(
            username.len() <= 255
                && password.len() <= 255
                && !username.contains('\0')
                && !password.contains('\0'),
            "代理用户名或密码无效。"
        );
        let same = self.host.eq_ignore_ascii_case(host)
            && self.port == port
            && self.kind == kind
            && self.username == username;
        let password = if input["clearPassword"] == true {
            ""
        } else if same && password.is_empty() {
            &self.password
        } else {
            password
        };
        Ok(Self {
            kind: kind.into(),
            host: host.to_ascii_lowercase(),
            port,
            username: username.into(),
            password: password.into(),
        })
    }

    pub fn resolve(&self) -> Result<Self> {
        if self.kind == "SYSTEM" {
            system_proxy()
        } else {
            Ok(self.clone())
        }
    }

    pub fn view(&self) -> Value {
        json!({"type":self.kind,"host":self.host,"port":self.port,"username":self.username,"hasPassword":!self.password.is_empty()})
    }

    pub fn label(&self) -> String {
        if self.kind == "DIRECT" {
            "直连".into()
        } else {
            format!("{} {}:{}", self.kind, self.host, self.port)
        }
    }

    pub fn is_direct(&self) -> bool {
        self.kind == "DIRECT"
    }

    fn td(&self) -> Value {
        let mut kind = json!({"username":self.username, "password":self.password});
        if self.kind == "SOCKS5" {
            kind["@type"] = json!("proxyTypeSocks5");
        } else {
            kind["@type"] = json!("proxyTypeHttp");
            kind["http_only"] = json!(false);
        }
        json!({"@type":"proxy","server":self.host,"port":self.port,"type":kind})
    }

    pub fn apply(&self) -> Value {
        if self.is_direct() {
            json!({"@type":"disableProxy"})
        } else {
            json!({"@type":"addProxy","enable":true,"proxy":self.td(),"comment":"Telegram 资源台"})
        }
    }

    pub fn test(&self) -> Value {
        json!({"@type":"testProxy","proxy":self.td(),"dc_id":2,"timeout":8.0})
    }
}

#[cfg(any(windows, test))]
fn parse_system(enable: bool, server: &str, pac: &str) -> Result<Proxy> {
    ensure!(
        pac.trim().is_empty(),
        "不支持 Windows PAC 自动代理，请改用手动 HTTP 或 SOCKS5。"
    );
    if !enable {
        return Ok(Proxy::direct());
    }
    let (kind, server) = if server.contains('=') {
        ["http", "https", "socks", "socks5"]
            .into_iter()
            .find_map(|kind| {
                server.split(';').find_map(|part| {
                    let (protocol, host) = part.split_once('=')?;
                    protocol
                        .trim()
                        .eq_ignore_ascii_case(kind)
                        .then_some((kind, host.trim()))
                })
            })
            .context("Windows 无可用的 HTTP 或 SOCKS5 代理。")?
    } else {
        ("http", server.trim())
    };
    let (kind, endpoint) = server.split_once("://").unwrap_or((kind, server));
    let ty = match kind.to_ascii_lowercase().as_str() {
        "http" | "https" if !server.contains("://") || kind.eq_ignore_ascii_case("http") => "HTTP",
        "socks" | "socks5" => "SOCKS5",
        _ => bail!("Windows 代理协议不支持。"),
    };
    let (host, port) = endpoint
        .rsplit_once(':')
        .context("Windows 代理端口无效。")?;
    Proxy::direct().updated(&json!({"type":ty,"host":host,"port":port}))
}

#[cfg(windows)]
fn system_proxy() -> Result<Proxy> {
    use std::ptr::null_mut;
    use windows_sys::Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
        System::Registry::*,
    };
    fn read(name: &str, ty: u32) -> Result<Vec<u16>> {
        let guard = "无法读取当前用户的 Windows 系统代理设置。";
        let key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings\0"
            .encode_utf16()
            .collect();
        let field: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let mut data = vec![0u16; 8192];
        let mut len = (data.len() * 2) as u32;
        // SAFETY: RegGetValueW receives NUL-terminated keys and the actual output capacity in bytes.
        let code = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                field.as_ptr(),
                ty,
                null_mut(),
                data.as_mut_ptr().cast(),
                &mut len,
            )
        };
        if code == ERROR_FILE_NOT_FOUND {
            return Ok(Vec::new());
        }
        ensure!(code == ERROR_SUCCESS && len.is_multiple_of(2), guard);
        data.truncate((len / 2) as usize);
        Ok(data)
    }
    let text = |name| -> Result<String> {
        let mut data = read(name, RRF_RT_REG_SZ)?;
        if data.last() == Some(&0) {
            data.pop();
        }
        String::from_utf16(&data).context("Windows 代理设置包含无效文本。")
    };
    let enable = read("ProxyEnable", RRF_RT_REG_DWORD)?
        .iter()
        .any(|x| *x != 0);
    parse_system(enable, &text("ProxyServer")?, &text("AutoConfigURL")?)
}

#[cfg(any(target_os = "linux", test))]
fn environment_proxy(get: impl Fn(&str) -> Option<std::ffi::OsString>) -> Result<Proxy> {
    // TDLib uses a single proxy. Never silently bypass a configured proxy
    // when the selected setting is malformed or uses an unsupported protocol.
    let Some(raw) = [
        "https_proxy",
        "HTTPS_PROXY",
        "http_proxy",
        "HTTP_PROXY",
        "all_proxy",
        "ALL_PROXY",
    ]
    .into_iter()
    .filter_map(get)
    .find(|v| !v.is_empty()) else {
        return Ok(Proxy::direct());
    };
    let server = raw
        .to_str()
        .context("代理环境变量不是有效的 UTF-8 文本。")?
        .trim();
    ensure!(
        !server.contains('@'),
        "系统代理含登录信息，请改用手动代理并填写用户名和密码。"
    );
    let (scheme, endpoint) = server.split_once("://").unwrap_or(("http", server));
    let kind = match scheme.to_ascii_lowercase().as_str() {
        "http" => "HTTP",
        "socks5" => "SOCKS5",
        _ => bail!("仅支持 HTTP 或 SOCKS5 代理，请检查代理环境变量。"),
    };
    let endpoint = endpoint.strip_suffix('/').unwrap_or(endpoint);
    let (host, port) = endpoint
        .rsplit_once(':')
        .context("代理环境变量缺少端口。")?;
    ensure!(
        (!host.contains(':') || (host.starts_with('[') && host.ends_with(']')))
            && !endpoint.chars().any(char::is_whitespace)
            && port.bytes().all(|b| b.is_ascii_digit()),
        "代理环境变量格式无效，请使用主机和端口，IPv6 地址需加方括号。"
    );
    Proxy::direct().updated(&json!({"type":kind,"host":host,"port":port}))
}

#[cfg(target_os = "linux")]
fn system_proxy() -> Result<Proxy> {
    environment_proxy(|name| std::env::var_os(name))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn system_proxy() -> Result<Proxy> {
    bail!("此系统不支持自动读取代理，请选择直连、HTTP 或 SOCKS5。")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_bound_password_and_no_disclosure() {
        let mut fields = json!({"type":"SOCKS5","host":"127.0.0.1","port":"1080","username":"alice","password":"hidden"});
        let before = Proxy::direct().updated(&fields).unwrap();
        assert!(!before.view().to_string().contains("hidden"));
        fields["password"] = json!("");
        assert_eq!(before.updated(&fields).unwrap().password, "hidden");
        for (key, value) in [
            ("host", json!("localhost")),
            ("port", json!(7890)),
            ("type", json!("HTTP")),
            ("username", json!("bob")),
            ("clearPassword", json!(true)),
        ] {
            let mut changed = fields.clone();
            changed[key] = value;
            assert!(before.updated(&changed).unwrap().password.is_empty());
        }
        fields["host"] = json!("u:p@host");
        assert!(before.updated(&fields).is_err());
    }

    #[test]
    fn windows_format_is_not_a_fallback_to_direct() {
        assert!(parse_system(false, "bad", "").unwrap().is_direct());
        assert!(parse_system(true, "", "").is_err());
        assert!(parse_system(true, "127.0.0.1:7890", "https://example.com/pac").is_err());
        let cfg = parse_system(true, "https=127.0.0.1:7890;socks=localhost:1080", "").unwrap();
        assert_eq!(cfg.kind, "HTTP");
        let cfg = parse_system(true, "socks=[::1]:1080", "").unwrap();
        assert_eq!(cfg.host, "::1");
        assert_eq!(cfg.kind, "SOCKS5");
        assert!(parse_system(true, "http://user:password@host:3128", "").is_err());
    }

    #[test]
    fn linux_environment_selects_one_proxy_without_leaking_secrets() {
        let read = |vars: &[(&str, &str)]| {
            environment_proxy(|key| vars.iter().find(|v| v.0 == key).map(|v| v.1.into()))
        };
        assert!(read(&[]).unwrap().is_direct());
        let proxy = read(&[
            ("HTTPS_PROXY", "localhost:8080"),
            ("https_proxy", "socks5://[::1]:1080/"),
            ("http_proxy", "http://localhost:80"),
        ])
        .unwrap();
        assert_eq!(
            (proxy.kind.as_str(), proxy.host.as_str(), proxy.port),
            ("SOCKS5", "::1", 1080)
        );
        for key in [
            "https_proxy",
            "HTTPS_PROXY",
            "http_proxy",
            "HTTP_PROXY",
            "all_proxy",
            "ALL_PROXY",
        ] {
            let proxy = read(&[(key, "http://proxy.local:3128/")]).unwrap();
            assert_eq!(proxy.label(), "HTTP proxy.local:3128");
        }
        assert_eq!(
            read(&[("https_proxy", ""), ("ALL_PROXY", "localhost:88")])
                .unwrap()
                .port,
            88
        );
        for bad in [
            "http://alice:secret@host:3128",
            "https://secret:80",
            "http://secret:80/path",
            "http://secret",
            "socks5://::1:1080",
            "secret:0",
            "secret:99999",
        ] {
            let err = read(&[("HTTPS_PROXY", bad), ("HTTP_PROXY", "localhost:3128")])
                .err()
                .expect("an invalid proxy must not fall back");
            assert!(!err.to_string().contains("secret"));
        }
    }

    #[cfg(windows)]
    #[test]
    fn dpapi_roundtrip_atomic_replace_and_corruption() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = Config::default()
            .updated(&json!({"apiId":1234,"apiHash":"a".repeat(32)}))
            .unwrap();
        cfg.save(temp.path()).unwrap();
        assert!(cfg.updated(&json!({"apiId":4321})).is_err());
        cfg.save(temp.path()).unwrap();
        let dest = temp.path().join("telegram.dpapi");
        assert!(!String::from_utf8_lossy(&fs::read(&dest).unwrap()).contains(&cfg.api_hash));
        let restored = Config::load(temp.path()).unwrap();
        assert_eq!(cfg.api_hash, restored.api_hash);
        assert_eq!(cfg.key, restored.key);
        fs::write(&dest, b"damaged").unwrap();
        assert!(Config::load(temp.path()).is_err());
        assert_eq!(fs::read(dest).unwrap(), b"damaged");
    }
}
