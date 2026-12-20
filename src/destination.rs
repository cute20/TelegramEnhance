//! Destination checks and explicit recovery of a stopped batch.
use crate::{
    app::{App, Session, existing, folder, free, required, text, uid},
    engine::{self, temp, volume},
    tasks::{Batch, Receipt, validate_media},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

fn destination(root: &Path, dir: &str) -> Result<PathBuf> {
    let path = folder(dir)?;
    #[cfg(windows)]
    for segment in path.components() {
        if let std::path::Component::Normal(part) = segment {
            let name = part.to_string_lossy();
            let base = name
                .split('.')
                .next()
                .unwrap_or_default()
                .trim_end()
                .to_ascii_uppercase();
            ensure!(
                !name.ends_with([' ', '.'])
                    && !name.contains(['<', '>', ':', '"', '|', '?', '*'])
                    && !name.chars().any(char::is_control)
                    && name.encode_utf16().count() <= 255
                    && !matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                    && !((base.starts_with("COM") || base.starts_with("LPT"))
                        && base.len() == 4
                        && base.as_bytes()[3].is_ascii_digit()),
                "目录名「{name}」在 Windows 中无效，请换一个保存位置。"
            );
        }
    }
    let parent = existing(&path)?;
    let base = fs::canonicalize(parent).context("无法访问保存位置，请检查磁盘和权限。")?;
    ensure!(
        !base.starts_with(fs::canonicalize(root)?),
        "不能保存到应用数据目录，请另选位置。"
    );
    // A missing child may be created later. Distinguish it from a file
    // or a dangling symlink; neither is a usable destination.
    for p in path.ancestors().take_while(|p| *p != parent) {
        match fs::symlink_metadata(p) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(e)
                    .with_context(|| format!("无法访问 {}，请检查目录权限。", p.display()));
            }
            Ok(_) => anyhow::bail!("{} 不是可用目录，请更换保存位置。", p.display()),
        }
    }
    Ok(path)
}

fn check_writable(path: &Path) -> Result<()> {
    let base = existing(path)?;
    let probe = tempfile::Builder::new()
        .prefix(".telegram-write-check-")
        .tempfile_in(base)
        .with_context(|| format!("无法在 {} 写入文件，请检查权限或更换目录。", base.display()))?;
    probe.close().context("无法清除目录检查文件，请检查权限。")
}

#[derive(Default)]
struct Estimate {
    queued: usize,
    known: usize,
    within: usize,
    count: usize,
    bytes: u64,
    largest: u64,
}

impl App {
    pub async fn check_dir(&self, s: &Session, v: &Value) -> Result<Value> {
        let root = self.root.clone();
        let dir = required(v, "dir")?.to_owned();
        let (dir, mut info) = tokio::task::spawn_blocking(move || -> Result<_> {
            let path = destination(&root, &dir)?;
            check_writable(&path)?;
            let exists = path.is_dir();
            let non_empty = exists && path.read_dir()?.next().transpose()?.is_some();
            let info = json!({"freeBytes":free(&path)?,"exists":exists,"nonEmpty":non_empty});
            Ok((path, info))
        })
        .await??;
        let Some(media) = v["media"].as_array() else {
            return Ok(info);
        };
        let skip = text(v, "dup") == "skip" && v["repair"] != true;
        let estimate = self.db.read(&s.0, |tx| {
            let mut est = Estimate::default();
            let mut ids = HashSet::new();
            let mut identities = HashSet::new();
            for m in media {
                validate_media(m)?;
                let id = text(m, "id");
                if !ids.insert(id) {
                    est.within += 1;
                    continue;
                }
                if tx.get::<String>("queue", id)?.is_some() {
                    est.queued += 1;
                    continue;
                }
                let size = m["size"].as_u64().context("缺少文件大小")?;
                let key = format!("{}:{size}", text(m, "uniqueId"));
                if skip && tx.get::<Receipt>("history", &key)?.is_some() {
                    est.known += 1;
                    continue;
                }
                if skip && !identities.insert(key) {
                    est.within += 1;
                    continue;
                }
                est.count += 1;
                est.bytes = est
                    .bytes
                    .checked_add(size)
                    .context("文件总量超出范围，请分批选择。")?;
                est.largest = est.largest.max(size);
            }
            Ok(est)
        })?;
        let reserve = self.prefs()?.reserve_mb * 1024 * 1024;
        let same = volume(&dir)? == volume(&self.root)?;
        // The cache and final file can coexist. Estimate the peak for a serial
        // queue. The worker rechecks actual concurrent demand for each file.
        let target_need = estimate
            .bytes
            .saturating_add(reserve)
            .saturating_add(if same { estimate.largest } else { 0 });
        let cache_need = estimate.largest.saturating_add(reserve);
        let free_bytes = info["freeBytes"].as_u64().unwrap_or(0);
        info["estimate"] = json!({
            "queued":estimate.queued,"known":estimate.known,"within":estimate.within,
            "count":estimate.count,"bytes":estimate.bytes,
            "targetShort":if estimate.count==0{0}else{target_need.saturating_sub(free_bytes)},
            "cacheShort":if same||estimate.count==0{0}else{cache_need.saturating_sub(free(&self.root)?)}
        });
        Ok(info)
    }

    pub async fn relocate(&self, s: &Session, v: &Value) -> Result<Value> {
        let id = required(v, "id")?;
        let revision = v["revision"].as_u64().context("请重新打开任务详情。")?;
        let reset = v["restartPartial"] == true;
        let mut batch = self.db.read(&s.0, |tx| {
            let b: Batch = tx.need("batch", id)?;
            ensure!(
                b.task.revision == revision
                    && b.task.state == "paused"
                    && !b.recovering
                    && !b.request_bot,
                "请先暂停本批并等到文件停稳，再重新打开详情。"
            );
            for f in b.files.iter().filter(|f| !f.done()) {
                ensure!(
                    tx.get::<Receipt>("publishing", &f.token)?.is_none(),
                    "有文件正在核对最终保存结果，请先在原目录重试。"
                );
            }
            Ok(b)
        })?;
        let old = batch.task.dir.clone();
        let dir = required(v, "dir")?.to_owned();
        let root = self.root.clone();
        let (prepared, mut staged) = tokio::task::spawn_blocking(move || -> Result<_> {
            let to = destination(&root, &dir)?;
            check_writable(&to)?;
            let from = Path::new(&old);
            ensure!(
                from != to
                    && !(to.exists()
                        && from.exists()
                        && fs::canonicalize(from)? == fs::canonicalize(&to)?),
                "新目录和原目录相同。"
            );
            let mut copies = Staged::default();
            for file in batch.files.iter_mut().filter(|f| !f.done()) {
                let source = temp(from, file);
                file.token = uid();
                if reset {
                    file.bytes = 0;
                    file.hash.clear();
                } else if file.bytes > 0 {
                    fs::create_dir_all(&to).context("新目录创建失败。")?;
                    let bound = fs::canonicalize(&to)?;
                    ensure!(
                        !bound.starts_with(fs::canonicalize(&root)?),
                        "目标目录已改变。"
                    );
                    copies
                        .copy(&source, &temp(&bound, file), file.bytes, &file.hash)
                        .context(
                            "无法保留原断点。请接回原磁盘，或明确选择重新下载未完成的文件。",
                        )?;
                }
            }
            batch.task.dir = dir;
            batch.task.paused = true;
            Ok((batch, copies))
        })
        .await??;
        batch = prepared;
        self.write(s, |tx| {
            let current: Batch = tx.need("batch", id)?;
            ensure!(
                current.task.revision == revision && current.task.state == "paused",
                "任务已更改，请刷新详情。"
            );
            tx.del("heldByAll", id)?;
            batch.save(tx)
        })?;
        staged.committed = true;
        Ok(json!({"ok":true,"copied":staged.paths.len()}))
    }
}

// Each staged part has a new, random token and is created exclusively. Never
// remove an original part or a completed download on a failed or stale request.
#[derive(Default)]
struct Staged {
    paths: Vec<PathBuf>,
    committed: bool,
}
impl Drop for Staged {
    fn drop(&mut self) {
        if !self.committed {
            for p in &self.paths {
                let _ = fs::remove_file(p);
            }
        }
    }
}
impl Staged {
    fn copy(&mut self, src: &Path, dest: &Path, len: u64, expected: &str) -> Result<()> {
        engine::valid_regular(src)?;
        let mut input = engine::open_part(src, fs::OpenOptions::new().read(true))?.take(len);
        let mut out = engine::open_part(dest, fs::OpenOptions::new().create_new(true).write(true))?;
        self.paths.push(dest.to_owned());
        let mut hash = Sha256::new();
        let mut buf = vec![0; 1024 * 1024];
        while input.limit() > 0 {
            let n = input.read(&mut buf)?;
            ensure!(n > 0, "原断点长度不符");
            out.write_all(&buf[..n])?;
            hash.update(&buf[..n]);
        }
        ensure!(format!("{:x}", hash.finalize()) == expected, "原断点已变化");
        out.sync_all()?;
        Ok(())
    }
}
