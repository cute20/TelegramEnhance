//! A random key per profile lives in the desktop Secret Service. Only its
//! UUID, nonce and authenticated ciphertext are written to telegram.secret.
use super::{read_settings, write_settings};
use anyhow::{Context, Result};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305,
    aead::{Aead, AeadCore, OsRng, Payload},
};
use std::path::Path;
use uuid::Uuid;

const SETTINGS: &[u8] = b"TelegramEnhance/settings/v1";
const BOT: &[u8] = b"TelegramEnhance/bot-entry/v1";
const INVALID: &str = "无法验证已保存的加密数据，请检查用户密钥环和数据目录。";

#[cfg(not(test))]
mod keyring {
    use super::*;
    use anyhow::ensure;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::{
        io::Write,
        process::{Command, Stdio},
    };

    const UNAVAILABLE: &str =
        "无法使用桌面密钥环。请确认已安装 libsecret-tools，并在当前用户的桌面会话中解锁密钥环。";

    fn invoke(id: Uuid, operation: &str, input: Option<&[u8]>) -> Result<Vec<u8>> {
        // Use pipes, never process arguments, for secret material. Bound the
        // wait if there is no desktop agent to answer an unlock prompt.
        let mut cmd = Command::new("/usr/bin/timeout");
        cmd.args(["--kill-after=3s", "60s", "/usr/bin/secret-tool", operation]);
        if input.is_some() {
            cmd.arg(format!("--label=TelegramEnhance ({id})"));
        }
        let mut child = cmd
            .args(["application", "TelegramEnhance", "profile", &id.to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context(UNAVAILABLE)?;
        let written = child
            .stdin
            .take()
            .context(UNAVAILABLE)?
            .write_all(input.unwrap_or_default());
        let output = child.wait_with_output().context(UNAVAILABLE)?;
        ensure!(written.is_ok() && output.status.success(), UNAVAILABLE);
        Ok(output.stdout)
    }

    pub fn lookup(id: Uuid) -> Result<[u8; 32]> {
        STANDARD
            .decode(invoke(id, "lookup", None)?.trim_ascii_end())
            .context(INVALID)?
            .try_into()
            .map_err(|_| anyhow::anyhow!(INVALID))
    }

    pub fn store(id: Uuid, key: &[u8; 32]) -> Result<()> {
        invoke(id, "store", Some(STANDARD.encode(key).as_bytes()))?;
        Ok(())
    }

    pub fn remove(id: Uuid) {
        let _ = invoke(id, "clear", None);
    }
}

fn seal(key: &[u8; 32], aad: &[u8], msg: &[u8]) -> Result<Vec<u8>> {
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
    let data = XChaCha20Poly1305::new(key.into())
        .encrypt(&nonce, Payload { msg, aad })
        .map_err(|_| anyhow::anyhow!("无法加密本机凭据。"))?;
    let mut sealed = nonce.to_vec();
    sealed.extend(data);
    Ok(sealed)
}

fn open(key: &[u8; 32], aad: &[u8], sealed: &[u8]) -> Result<Vec<u8>> {
    let (nonce, msg) = sealed.split_first_chunk::<24>().context(INVALID)?;
    XChaCha20Poly1305::new(key.into())
        .decrypt(nonce.into(), Payload { msg, aad })
        .map_err(|_| anyhow::anyhow!(INVALID))
}

fn profile(data: &[u8]) -> Result<(Uuid, [u8; 32], Vec<u8>)> {
    let (id, ciphertext) = data.split_first_chunk::<16>().context(INVALID)?;
    let id = Uuid::from_bytes(*id);
    let key = keyring::lookup(id)?;
    Ok((id, key, open(&key, SETTINGS, ciphertext)?))
}

pub(super) fn open_settings(data: &[u8]) -> Result<Vec<u8>> {
    let (_, _, settings) = profile(data)?;
    Ok(settings)
}

pub(super) fn save_settings(root: &Path, plaintext: &[u8]) -> Result<()> {
    let previous = read_settings(root)?;
    let (id, key) = if let Some(data) = &previous {
        // A missing key or invalid old ciphertext must never reset a profile.
        let (id, key, _) = profile(data)?;
        (id, key)
    } else {
        (Uuid::new_v4(), rand::random())
    };
    let mut data = id.as_bytes().to_vec();
    data.extend(seal(&key, SETTINGS, plaintext)?);
    if previous.is_none() {
        keyring::store(id, &key)?;
    }
    let result = write_settings(root, &data);
    if result.is_err() && previous.is_none() {
        keyring::remove(id);
    }
    result
}

fn bot_key(root: &Path) -> Result<[u8; 32]> {
    let data = read_settings(root)?.context("请先保存 Telegram 设置。")?;
    let (_, key, _) = profile(&data)?;
    Ok(key)
}

pub fn protect(root: &Path, data: &[u8]) -> Result<Vec<u8>> {
    seal(&bot_key(root)?, BOT, data)
}

pub fn unprotect(root: &Path, data: &[u8]) -> Result<Vec<u8>> {
    open(&bot_key(root)?, BOT, data)
}

// Unit tests never create or query entries in the user's real desktop keyring.
#[cfg(test)]
mod keyring {
    use super::*;
    use std::{
        collections::HashMap,
        sync::{LazyLock, Mutex},
    };

    static KEYS: LazyLock<Mutex<HashMap<Uuid, [u8; 32]>>> = LazyLock::new(Default::default);

    pub fn lookup(id: Uuid) -> Result<[u8; 32]> {
        KEYS.lock().unwrap().get(&id).copied().context(INVALID)
    }

    pub fn store(id: Uuid, key: &[u8; 32]) -> Result<()> {
        assert!(KEYS.lock().unwrap().insert(id, *key).is_none());
        Ok(())
    }

    pub fn remove(id: Uuid) {
        KEYS.lock().unwrap().remove(&id);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Config, SETTINGS as FILENAME};
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[test]
    fn settings_and_bot_entries_survive_updates_but_are_isolated() -> Result<()> {
        let a = tempfile::tempdir()?;
        let b = tempfile::tempdir()?;
        let root = a.path();
        let path = root.join(FILENAME);
        let mut cfg = Config::load(root)?;
        assert!(protect(root, b"entry").is_err());
        cfg.save(root)?;
        cfg.save(b.path())?;
        assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, 0o600);
        let first = fs::read(&path)?;
        assert!(!String::from_utf8_lossy(&first).contains(&cfg.key));
        let entry = protect(root, b"entry")?;
        assert_ne!(entry, protect(root, b"entry")?);
        cfg.api_id = 42;
        cfg.save(root)?;
        let next = fs::read(&path)?;
        assert_ne!(first, next);
        assert_eq!(&first[..16], &next[..16]);
        assert_eq!(Config::load(root)?.api_id, 42);
        assert_eq!(Config::load(root)?.key, cfg.key);
        assert_eq!(unprotect(root, &entry)?, b"entry");
        assert!(unprotect(b.path(), &entry).is_err());
        assert!(unprotect(root, &next[16..]).is_err());
        assert!(unprotect(root, &[]).is_err());
        assert!(unprotect(root, &protect(root, b"")?)?.is_empty());
        Ok(())
    }

    #[test]
    fn corrupt_or_unavailable_credentials_never_overwrite_settings() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let cfg = Config::default();
        cfg.save(root)?;
        let path = root.join(FILENAME);
        let original = fs::read(&path)?;
        let mut damaged = original.clone();
        *damaged.last_mut().unwrap() ^= 1;
        for data in [damaged, vec![], vec![0; 15], vec![0; 41]] {
            fs::write(&path, &data)?;
            assert!(Config::load(root).is_err());
            assert!(cfg.save(root).is_err());
            assert_eq!(fs::read(&path)?, data);
        }
        fs::write(&path, &original)?;
        keyring::remove(profile(&original)?.0);
        assert!(Config::load(root).is_err());
        assert!(cfg.save(root).is_err());
        assert_eq!(fs::read(&path)?, original);
        Ok(())
    }
}
