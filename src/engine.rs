use crate::{
    app::*,
    rules::Rule,
    tasks::{Batch, File, Receipt, Task},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::task::JoinSet;
const BLOCK: u64 = 1024 * 1024;
#[derive(Debug)]
struct ReferenceFailure(String);
impl std::fmt::Display for ReferenceFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
pub struct Running {
    identity: String,
    task: String,
    speed: u64,
    dir: PathBuf,
    remaining: u64,
    stamp: Instant,
}
#[derive(Clone)]
struct Work {
    session: Session,
    task: String,
    file: String,
    key: String,
}
fn safe_name(name: &str) -> String {
    // On Linux, shorten the stem after splitting off the extension in publish.
    let chars = name.chars();
    #[cfg(not(target_os = "linux"))]
    let chars = chars.take(160);
    let name = chars
        .map(|c| {
            if c.is_control() || r#"\/:*?"<>|"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect::<String>();
    let name = name.trim_matches(['.', ' ']);
    let base = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    if name.is_empty() {
        return "Telegram-file".into();
    }
    if matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((base.starts_with("LPT") || base.starts_with("COM")) && base.chars().count() == 4)
    {
        return format!("_{name}");
    }
    name.to_owned()
}
pub(crate) fn temp(dir: &Path, f: &File) -> PathBuf {
    dir.join(format!(".telegram-{}.part", f.token))
}
pub(crate) fn valid_regular(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_file() && !metadata.file_type().is_symlink(),
        "临时文件类型已变化"
    );
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            metadata.file_attributes() & 1024 == 0,
            "下载路径不能是重解析点"
        )
    }
    Ok(())
}
// Check the opened handle before reading or truncating a resumed download.
// A path-only check leaves a race if a directory entry is swapped meanwhile.
pub(crate) fn open_part(path: &Path, options: &mut fs::OpenOptions) -> Result<fs::File> {
    #[cfg(target_os = "linux")]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32);
    }
    let file = options.open(path)?;
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = file.metadata()?;
        ensure!(
            metadata.is_file() && metadata.nlink() == 1,
            "临时文件不是普通文件或有其他链接，已停止读写"
        );
    }
    Ok(file)
}
pub fn clean_parts(b: &Batch) {
    for f in b.files.iter().filter(|f| !f.done() && f.bytes > 0) {
        let path = temp(Path::new(&b.task.dir), f);
        if valid_regular(&path).is_ok()
            && hash_prefix(&path, f.bytes).is_ok_and(|h| hex(h) == f.hash)
        {
            let _ = fs::remove_file(path);
        }
    }
}
fn hex(h: Sha256) -> String {
    format!("{:x}", h.finalize())
}
fn hash_prefix(path: &Path, len: u64) -> Result<Sha256> {
    valid_regular(path)?;
    let mut input = open_part(path, fs::OpenOptions::new().read(true))?.take(len);
    let mut hash = Sha256::new();
    let mut buf = vec![0; BLOCK as usize];
    while input.limit() > 0 {
        let n = input.read(&mut buf)?;
        ensure!(n > 0, "本地断点长度已变化");
        hash.update(&buf[..n]);
    }
    Ok(hash)
}
fn verify(path: &Path, len: u64, hash: &str) -> Result<()> {
    ensure!(
        fs::metadata(path)?.len() == len && hex(hash_prefix(path, len)?) == hash,
        "本地校验未通过，未覆盖任何文件"
    );
    Ok(())
}
// A same-directory rename, deliberately without REPLACE_EXISTING. Persist the
// intended path before the move so a restart can reconcile it without fetching
// another copy. If another writer won the race, choose the next candidate.
fn publish(
    part: &Path,
    name: &str,
    mut intend: impl FnMut(&Path) -> Result<()>,
) -> Result<PathBuf> {
    let root = part.parent().context("无效的临时文件目录")?;
    let file = Path::new(name);
    let stem = file.file_stem().context("文件名无效")?.to_string_lossy();
    let ext = file
        .extension()
        .map(|x| format!(".{}", x.to_string_lossy()))
        .unwrap_or_default();
    for i in 0..100000 {
        let suffix = if i == 0 {
            String::new()
        } else {
            format!(" ({i})")
        };
        // ext4 limits each component to 255 bytes, not 255 Unicode characters.
        #[cfg(target_os = "linux")]
        let (stem, ext) = {
            let limit = 255 - suffix.len();
            let ext = &ext[..ext.floor_char_boundary(limit - 4)];
            (&stem[..stem.floor_char_boundary(limit - ext.len())], ext)
        };
        let dest = root.join(format!("{stem}{suffix}{ext}"));
        if dest.try_exists()? {
            continue;
        }
        intend(&dest)?;
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            let from = part
                .as_os_str()
                .encode_wide()
                .chain([0])
                .collect::<Vec<_>>();
            let to = dest
                .as_os_str()
                .encode_wide()
                .chain([0])
                .collect::<Vec<_>>();
            if unsafe {
                windows_sys::Win32::Storage::FileSystem::MoveFileW(from.as_ptr(), to.as_ptr())
            } != 0
            {
                return Ok(dest);
            }
            let failure = std::io::Error::last_os_error();
            if failure.kind() == std::io::ErrorKind::AlreadyExists {
                continue;
            }
            return Err(failure.into());
        }
        #[cfg(target_os = "linux")]
        {
            use rustix::fs::{CWD, RenameFlags, renameat_with};
            // A hard-link followed by unlink can leave both files after a crash.
            match renameat_with(CWD, part, CWD, &dest, RenameFlags::NOREPLACE) {
                Ok(()) => return Ok(dest),
                Err(rustix::io::Errno::EXIST) => continue,
                Err(e) => return Err(std::io::Error::from(e).into()),
            }
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        match fs::hard_link(part, &dest) {
            Ok(()) => {
                fs::remove_file(part)?;
                return Ok(dest);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    bail!("同名文件过多，请更换目录")
}
#[cfg(unix)]
pub(crate) fn volume(path: &Path) -> Result<String> {
    use std::os::unix::fs::MetadataExt;
    // Every absolute Unix path starts with '/', even on a different disk.
    Ok(fs::metadata(existing(path)?)?.dev().to_string())
}
#[cfg(not(unix))]
pub(crate) fn volume(path: &Path) -> Result<String> {
    let s = path.to_string_lossy();
    Ok(Path::new(s.strip_prefix(r"\\?\").unwrap_or(&s))
        .components()
        .next()
        .map(|p| p.as_os_str().to_string_lossy().to_lowercase())
        .unwrap_or_default())
}
fn claim_space(
    active: &HashMap<String, Running>,
    root: &Path,
    dir: &Path,
    bytes: u64,
    reserve: u64,
) -> Result<Option<String>> {
    let mut needs = HashMap::<String, u64>::new();
    for (target, len) in active
        .values()
        .map(|r| (r.dir.as_path(), r.remaining))
        .chain([(dir, bytes)])
    {
        for path in [target, root] {
            let n = needs.entry(volume(path)?).or_default();
            *n = n.saturating_add(len)
        }
    }
    for (where_, path) in [("下载目录", dir), ("缓存目录", root)] {
        let have = free(path)?;
        let need = needs
            .get(&volume(path)?)
            .context("存储设备已改变，请检查磁盘后重试。")?
            .saturating_add(reserve);
        if need > have {
            return Ok(Some(format!(
                "{where_} {} 可用 {} MB，需要 {} MB（含预留），还差 {} MB。释放空间后会自动检查。",
                path.display(),
                have / BLOCK,
                need.div_ceil(BLOCK),
                (need - have).div_ceil(BLOCK)
            )));
        }
    }
    Ok(None)
}
impl App {
    pub fn current_speed(&self, id: &str) -> u64 {
        self.active
            .lock()
            .unwrap()
            .values()
            .filter(|a| {
                a.task == id && a.remaining > 0 && a.stamp.elapsed() < Duration::from_secs(5)
            })
            .map(|a| a.speed)
            .sum()
    }
    pub async fn worker(self: Arc<Self>) {
        let mut workers = JoinSet::new();
        let mut previous = None;
        let mut turn = 0u64;
        while !self.closed() {
            if let Ok(s) = self.remote.session() {
                if previous.as_ref() != Some(&s) && workers.is_empty() {
                    match self.repair_restart(&s) {
                        Ok(()) => previous = Some(s.clone()),
                        Err(e) => self.record_fault(&e),
                    }
                }
                if previous.as_ref() == Some(&s) {
                    let limit = self.prefs().unwrap_or_default().parallel;
                    while workers.len() < limit {
                        turn += 1;
                        match self.claim(&s, turn) {
                            Ok(Some((work, job, file))) => {
                                let app = self.clone();
                                workers.spawn(async move {
                                    let result = if job.recovering {
                                        crate::bot_recovery::recover(&app, &work.session, &job)
                                            .await
                                    } else {
                                        app.transfer(&work, &job, &file).await
                                    };
                                    if let Err(e) = result
                                        && let Err(save) = app.failed(&work, &e)
                                        && app.current(&work.session).is_ok()
                                    {
                                        app.record_fault(&save)
                                    }
                                    app.active.lock().unwrap().remove(&work.key);
                                });
                            }
                            Ok(None) => break,
                            Err(e) => {
                                self.record_fault(&e);
                                break;
                            }
                        }
                    }
                }
            }
            tokio::select! {
             join=workers.join_next(),if !workers.is_empty()=>{if let Some(Err(e))=join{self.record_fault(&e.into());previous=None;self.active.lock().unwrap().clear();}}
             _=self.wake.notified()=>{}
             _=tokio::time::sleep(Duration::from_millis(650))=>{}
            }
        }
        while workers.join_next().await.is_some() {}
    }
    fn repair_restart(&self, s: &Session) -> Result<()> {
        self.write(s, |tx| {
            // Build the work index once on connection, including profiles that
            // predate it. An idle worker never scans years of completed tasks.
            for t in tx.list::<Task>("unfinished")? {
                tx.del("unfinished", &t.id)?;
            }
            for t in tx.list::<Task>("task")? {
                if t.state == "completed" {
                    continue;
                }
                let mut b: Batch = tx.need("batch", &t.id)?;
                if b.recovering || b.request_bot {
                    b.recovering = false;
                    b.request_bot = false;
                    b.task.needs_entry = true;
                    for f in &mut b.files {
                        if !f.done() {
                            f.state = "attention".into();
                            f.issue = "曾请求恢复资源，请先在原机器人核对回复".into()
                        }
                    }
                }
                for f in &mut b.files {
                    if matches!(f.state.as_str(), "running" | "verifying") {
                        f.state = "queued".into()
                    }
                }
                b.save(tx)?;
            }
            Ok(())
        })
    }
    fn claim(&self, s: &Session, turn: u64) -> Result<Option<(Work, Batch, File)>> {
        let prefs = self.prefs()?;
        let mut tasks: Vec<Task> = self.db.read(&s.0, |tx| tx.list("unfinished"))?;
        tasks.retain(|t| {
            !t.paused
                && !t.rule_held
                && !t.needs_entry
                && (!matches!(t.state.as_str(), "retry" | "space") || t.next_at <= now())
        });
        // Reserve every fourth turn for older subscription work, without preempting running files.
        tasks.sort_by_key(|t| {
            (
                (t.rule_id.is_some() && !t.manual) != (turn.is_multiple_of(4)),
                t.created,
            )
        });
        for t in tasks {
            if let Some(ref rule) = t.rule_id
                && !t.manual
                && !self
                    .db
                    .read(&s.0, |tx| Ok(tx.need::<Rule>("rule", rule)?.allowed(now())))?
            {
                continue;
            }
            let b: Batch = self.db.read(&s.0, |tx| tx.need("batch", &t.id))?;
            if b.recovering || b.task.paused || b.task.rule_held || b.task.needs_entry {
                continue;
            }
            if b.request_bot
                && b.files
                    .iter()
                    .any(|f| matches!(f.state.as_str(), "running" | "verifying"))
            {
                continue;
            }
            let dir = PathBuf::from(&t.dir);
            for f in &b.files {
                if !(f.state == "queued"
                    || matches!(f.state.as_str(), "space" | "retry") && f.next_at <= now())
                {
                    continue;
                }
                let key = f.token.clone();
                let identity = f.identity();
                let space = {
                    let active = self.active.lock().unwrap();
                    if active.values().any(|r| r.identity == identity) || active.contains_key(&key)
                    {
                        continue;
                    }
                    claim_space(
                        &active,
                        &self.root,
                        &dir,
                        f.size.saturating_sub(f.bytes),
                        prefs.reserve_mb * BLOCK,
                    )
                };
                let reason = match space {
                    Ok(None) => None,
                    Ok(Some(e)) => Some(("space", e)),
                    Err(e) => Some(("attention", e.to_string())),
                };
                let job = self.write(s, |tx| {
                    let mut job: Batch = tx.need("batch", &t.id)?;
                    if job.task.revision != b.task.revision || job.task.rule_held || job.task.paused
                    {
                        return Ok(None);
                    }
                    let item = job.files.iter_mut().find(|x| x.token == key).unwrap();
                    if let Some((state, msg)) = reason {
                        item.state = state.into();
                        item.issue = msg;
                        item.next_at = now() + 30;
                        job.save(tx)?;
                        return Ok(None);
                    }
                    if job.request_bot {
                        job.request_bot = false;
                        job.recovering = true
                    } else {
                        item.state = "running".into();
                        item.issue.clear();
                        item.next_at = 0
                    }
                    job.save(tx)?;
                    Ok(Some(job))
                })?;
                if let Some(job) = job {
                    self.active.lock().unwrap().insert(
                        key.clone(),
                        Running {
                            identity,
                            task: t.id.clone(),
                            speed: 0,
                            dir,
                            remaining: f.size - f.bytes,
                            stamp: Instant::now(),
                        },
                    );
                    return Ok(Some((
                        Work {
                            session: s.clone(),
                            task: t.id,
                            file: f.id.clone(),
                            key,
                        },
                        job,
                        f.clone(),
                    )));
                }
                break;
            }
        }
        Ok(None)
    }
    fn running(&self, w: &Work) -> Result<()> {
        self.current(&w.session)?;
        let t: Task = self.db.read(&w.session.0, |tx| tx.need("task", &w.task))?;
        ensure!(!t.paused, "已暂停，断点保留");
        Ok(())
    }
    fn failed(&self, w: &Work, e: &anyhow::Error) -> Result<()> {
        let msg = e.to_string();
        let tg = e.downcast_ref::<crate::telegram::TdError>();
        let delay = tg.and_then(|te| te.retry_after());
        let retry = delay.is_some()
            || tg.is_some_and(|te| te.code >= 500)
            || [
                "离线",
                "网络",
                "超时",
                "超出等待",
                "断开",
                "停滞",
                "timeout",
            ]
            .iter()
            .any(|s| msg.contains(s));
        self.write(&w.session, |tx| {
            let mut b: Batch = tx.need("batch", &w.task)?;
            let recovering = b.recovering;
            b.recovering = false;
            let item = b
                .files
                .iter_mut()
                .find(|f| f.id == w.file)
                .context("任务文件不存在")?;
            if item.done() {
                return Ok(());
            }
            item.issue = msg;
            if b.task.paused {
                item.state = "queued".into();
                if recovering {
                    b.task.needs_entry = true
                }
            } else if retry && !recovering {
                item.state = "retry".into();
                item.retries += 1;
                item.next_at = now()
                    + delay
                        .unwrap_or(0)
                        .max(if item.retries == 1 { 300 } else { 1800 })
                        as i64;
            } else {
                item.state = "attention".into();
                // A local disk/checkpoint problem is never a reason to contact a bot.
                if b.task.bot
                    && (recovering
                        || e.is::<ReferenceFailure>()
                        || tg.is_some_and(|te| {
                            te.message.contains("FILE_REFERENCE")
                                || te.message.contains("FILE_ID_INVALID")
                        }))
                {
                    b.task.needs_entry = true
                }
            }
            b.save(tx)
        })
    }

    async fn transfer(&self, w: &Work, b: &Batch, f: &File) -> Result<()> {
        if let Some(receipt) = self
            .db
            .read(&w.session.0, |tx| tx.get::<Receipt>("publishing", &w.key))?
        {
            let dir = Path::new(&b.task.dir);
            if !temp(dir, f).try_exists()? {
                let path = PathBuf::from(&receipt.path);
                ensure!(
                    path.parent() == Some(dir)
                        && receipt.identity == f.identity()
                        && receipt.hash == f.hash
                        && receipt.size == f.size,
                    "目标记录与原文件不符，请检查保存位置"
                );
                let checksum = receipt.hash.clone();
                let len = f.size;
                tokio::task::spawn_blocking(move || verify(&path, len, &checksum)).await??;
                self.completed(w, receipt, false)?;
                return Ok(());
            }
        }
        self.running(w)?;
        if b.task.dup == "skip"
            && !b.task.repair
            && let Some(receipt) = self.db.read(&w.session.0, |tx| {
                tx.get::<Receipt>("history", &f.identity())
            })?
        {
            self.completed(w, receipt, true)?;
            return Ok(());
        }
        let m = self
            .read(&w.session, json!({"action":"refreshFile","media":f.media}))
            .await
            .map_err(|e| {
                let message = e.to_string();
                e.context(ReferenceFailure(message))
            })?;
        ensure!(
            m["uniqueId"] == f.media["uniqueId"] && m["size"] == f.size && m["kind"] == f.kind,
            "原文件身份或大小不匹配"
        );
        let fid = m["fileId"].as_i64().context("文件引用已过期")? as i32;
        ensure!(fid > 0, "未取得可用的文件引用");
        let result = self.stream(w, b, f, fid).await;
        if result.is_err() {
            self.remote.cancel(w.session.1, fid).await
        }
        result
    }
    async fn stream(&self, w: &Work, b: &Batch, f: &File, fid: i32) -> Result<()> {
        let dir = PathBuf::from(&b.task.dir);
        fs::create_dir_all(&dir)?;
        let bound = fs::canonicalize(&dir)?;
        ensure!(
            !bound.starts_with(fs::canonicalize(&self.root)?),
            "保存目录不能位于应用数据目录内"
        );
        let part = temp(&bound, f);
        let mut written = f.bytes;
        let mut hash = if written > 0 {
            let path = part.clone();
            let expected = f.hash.clone();
            let h = tokio::task::spawn_blocking(move || hash_prefix(&path, written)).await??;
            ensure!(
                hex(h.clone()) == expected,
                "断点文件已变化，请检查目录后重试"
            );
            h
        } else {
            Sha256::new()
        };
        self.running(w)?;
        if part.exists() {
            valid_regular(&part)?
        }
        let mut open = fs::OpenOptions::new();
        open.write(true).read(true);
        if !part.exists() {
            open.create_new(true);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            open.share_mode(1).custom_flags(
                windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT,
            );
        }
        let mut out = open_part(&part, &mut open)?;
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Storage::FileSystem::{
                BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
            };
            let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
            if unsafe { GetFileInformationByHandle(out.as_raw_handle(), &mut info) } == 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            ensure!(
                info.nNumberOfLinks == 1 && info.dwFileAttributes & 1024 == 0,
                "临时文件有其他链接，已停止写入"
            )
        }
        out.set_len(written)?;
        out.seek(SeekFrom::Start(written))?;
        let started = Instant::now();
        while written < f.size {
            self.running(w)?;
            let count = BLOCK.min(f.size - written) as i32;
            let read = self.remote.chunk(w.session.1, fid, written as i64, count);
            tokio::pin!(read);
            let bytes = loop {
                tokio::select! {
                 r=&mut read=>break r?,
                 _=tokio::time::sleep(Duration::from_millis(350))=>self.running(w)?,
                }
            };
            self.running(w)?;
            ensure!(
                bytes.len() == count as usize,
                "读取字节数有误，保留上个断点"
            );
            ensure!(fs::canonicalize(&dir)? == bound, "目标目录已改变");
            out.write_all(&bytes)?;
            out.sync_data()?;
            hash.update(&bytes);
            written += bytes.len() as u64;
            let checkpoint = hex(hash.clone());
            if let Some(active) = self.active.lock().unwrap().get_mut(&w.key) {
                active.remaining = f.size - written;
                active.speed =
                    ((written - f.bytes) as f64 / started.elapsed().as_secs_f64().max(0.25)) as u64;
                active.stamp = Instant::now()
            }
            let speed = self.current_speed(&w.task);
            self.write(&w.session, |tx| {
                let mut b: Batch = tx.need("batch", &w.task)?;
                let current = b
                    .files
                    .iter_mut()
                    .find(|x| x.token == w.key)
                    .context("文件已移除")?;
                current.bytes = written;
                current.hash = checkpoint;
                if written == current.size {
                    current.state = "verifying".into()
                }
                b.task.speed = speed;
                b.save(tx)
            })?;
        }
        out.sync_all()?;
        drop(out);
        self.running(w)?;
        let finish = self.remote.finish(w.session.1, fid, f.size as i64);
        tokio::pin!(finish);
        loop {
            tokio::select! {
             result=&mut finish=>{result?;break}
             _=tokio::time::sleep(Duration::from_millis(350))=>self.running(w)?,
            }
        }
        let expected = hex(hash);
        let path = part.clone();
        let checksum = expected.clone();
        tokio::task::spawn_blocking(move || verify(&path, written, &checksum)).await??;
        let _guard = self.publisher.lock().await;
        self.running(w)?;
        ensure!(fs::canonicalize(&dir)? == bound, "目标目录已改变");
        if b.task.dup == "skip"
            && !b.task.repair
            && let Some(receipt) = self
                .db
                .read(&w.session.0, |tx| tx.get::<Receipt>("hash", &expected))?
        {
            self.completed(w, receipt, true)?;
            let _ = fs::remove_file(part);
        } else {
            let target = publish(&part, &safe_name(&f.name), |dest| {
                let path = dir
                    .join(dest.file_name().context("文件名无效")?)
                    .display()
                    .to_string();
                let receipt = Receipt {
                    id: f.id.clone(),
                    path,
                    size: f.size,
                    hash: expected.clone(),
                    identity: f.identity(),
                };
                self.write(&w.session, |tx| tx.put("publishing", &w.key, &receipt))
            })?;
            let path = dir.join(target.file_name().unwrap()).display().to_string();
            self.completed(
                w,
                Receipt {
                    id: f.id.clone(),
                    path,
                    size: f.size,
                    hash: expected,
                    identity: f.identity(),
                },
                false,
            )?;
        }

        Ok(())
    }
    fn completed(&self, w: &Work, mut receipt: Receipt, skipped: bool) -> Result<()> {
        let finished = self.write(&w.session, |tx| {
            let mut b: Batch = tx.need("batch", &w.task)?;
            let f = b
                .files
                .iter_mut()
                .find(|f| f.token == w.key)
                .context("文件记录无法核对")?;
            ensure!(f.size == receipt.size, "文件大小不匹配");
            f.state = if skipped { "skipped" } else { "completed" }.into();
            f.path = receipt.path.clone();
            f.hash = receipt.hash.clone();
            f.bytes = if skipped { 0 } else { f.size };
            f.issue = if skipped {
                "重复文件已跳过".into()
            } else {
                String::new()
            };
            receipt.id = f.id.clone();
            receipt.identity = f.identity();
            if !skipped {
                tx.del("invalid", &f.id)?;
            }
            tx.put("history", &f.identity(), &receipt)?;
            tx.put("local", &f.id, &receipt)?;
            tx.put("hash", &f.hash, &receipt)?;
            tx.del("queue", &f.id)?;
            tx.del("publishing", &w.key)?;
            b.save(tx)?;
            Ok(b.task.state == "completed")
        })?;
        if finished {
            self.batch_finished.notify_one();
        }
        Ok(())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod linux_tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, symlink};

    #[test]
    fn resume_refuses_links_before_truncating_the_part() {
        let dir = tempfile::tempdir().unwrap();
        let other = dir.path().join("original");
        let part = dir.path().join("download.part");
        fs::write(&other, b"original").unwrap();
        symlink(&other, &part).unwrap();
        assert!(open_part(&part, fs::OpenOptions::new().write(true)).is_err());
        fs::remove_file(&part).unwrap();
        fs::hard_link(&other, &part).unwrap();
        assert!(open_part(&part, fs::OpenOptions::new().write(true)).is_err());
        assert_eq!(fs::read(other).unwrap(), b"original");
    }

    #[test]
    fn collision_during_publish_keeps_both_long_utf8_filenames_valid() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("download.part");
        let mut file =
            open_part(&part, fs::OpenOptions::new().create_new(true).write(true)).unwrap();
        assert_eq!(file.metadata().unwrap().mode() & 0o077, 0);
        file.write_all(b"new").unwrap();
        drop(file);
        let name = format!("{}.mp4", "新".repeat(180));
        let mut existing = None;
        let saved = publish(&part, &safe_name(&name), |dest| {
            if existing.is_none() {
                fs::write(dest, b"original")?;
                existing = Some(dest.to_owned());
            }
            Ok(())
        })
        .unwrap();
        assert!(saved.to_str().unwrap().ends_with(" (1).mp4"));
        assert_eq!(fs::read(existing.unwrap()).unwrap(), b"original");
        assert_eq!(fs::read(saved).unwrap(), b"new");
        assert!(!part.exists());
    }
}
