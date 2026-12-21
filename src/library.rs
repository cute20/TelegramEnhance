//! Per-account library indexes managed posts and their verified discussion threads.
//! Local files belong to their successful download receipts, never to this index.
use crate::{
    app::*,
    store::Tx,
    tasks::{Receipt, validate_media},
    telegram::Deletions,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};
use uuid::Uuid;

// A tag is a complete hashtag from a post caption, independent of free-text search.
pub(crate) fn tags(body: &str) -> Vec<String> {
    static HASHTAG: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?:^|[^\w#])(#\w+)").expect("valid hashtag pattern")
    });
    let mut found = std::collections::BTreeSet::new();
    HASHTAG
        .captures_iter(body)
        .map(|m| m[1].to_owned())
        .filter(|tag| found.insert(tag.to_lowercase()))
        .collect()
}

#[derive(Serialize, Deserialize)]
struct CommentIndex {
    kind: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    thumbnail: bool,
}

#[derive(Serialize, Deserialize)]
struct Mark {
    identity: String,
    main: bool,
    unseen: bool,
    round: u64,
    // Main attachments already live in post.main. Keep only the searchable
    // fields of replies here so filtering needn't fetch every media record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    comment: Option<CommentIndex>,
}
#[derive(Serialize, Deserialize)]
struct Entry {
    post: V,
    marks: BTreeMap<String, Mark>,
    revision: String,
    thread: Option<(String, String)>,
    round: u64,
    baseline: bool,
    done: bool,
    cursor: Option<String>,
    #[serde(default)]
    unavailable: bool,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    deleted_messages: BTreeSet<String>,
}

// Retain a failed batch for retry, scoped to the exact client that supplied it.
#[derive(Default)]
pub(crate) struct PendingDeletions {
    owner: Session,
    updates: Deletions,
}

// A dropped command response can leave a still-running import. Reconcile only
// after that writer has finished. Ordinary library reads remain independent.
static IMPORT_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn identity(media: &V) -> String {
    format!(
        "{}:{}",
        text(media, "uniqueId"),
        media["size"].as_u64().unwrap_or_default()
    )
}

fn check_post(post: &V, id: &str) -> Result<()> {
    ensure!(
        post["id"] == id && post["managed"] == true,
        "仅可收录自己管理的频道主帖，请换一个频道或主帖。"
    );
    ensure!(
        post["complete"] == true && post["main"].is_array(),
        "主帖或相册尚未读全，请稍后再试。"
    );
    required(post, "chatId")?;
    required(post, "messageId")?;
    Ok(())
}

impl Entry {
    fn id(&self) -> &str {
        text(&self.post, "id")
    }
    fn files_key(&self) -> String {
        format!("post-files-{}", self.id())
    }
    fn forget(&self, tx: &mut Tx) -> Result<()> {
        let key = self.files_key();
        for media in self.marks.keys() {
            tx.del(&key, media)?;
        }
        tx.del("library", self.id())
    }
    // Match the channel's main messages only, never replies in the discussion.
    fn message_ids(&self) -> impl Iterator<Item = &str> {
        std::iter::once(text(&self.post, "messageId")).chain(
            self.post["messageIds"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(V::as_str),
        )
    }
    fn anchor(&self) -> Option<&str> {
        self.message_ids()
            .find(|id| !self.deleted_messages.contains(*id))
    }
    fn deleted(&self) -> bool {
        // Never discard an old album whose membership is unknown.
        !self.deleted_messages.is_empty()
            && (self.post["albumId"].is_null()
                || self.post["messageIds"]
                    .as_array()
                    .is_some_and(|ids| !ids.is_empty() && ids.iter().all(V::is_string)))
            && self.anchor().is_none()
    }
    fn source_status(&self) -> &'static str {
        if self.deleted() {
            "deleted"
        } else if self.unavailable || self.anchor().is_none() {
            "unavailable"
        } else {
            "available"
        }
    }
    fn matching_file<'a>(&'a self, tx: &Tx, kind: &str, words: &[&str]) -> Result<Option<&'a str>> {
        let accepts = |file_kind: &str, name: &str| {
            if !kind.is_empty() && file_kind != kind {
                return false;
            }
            if words.is_empty() {
                return true;
            }
            let name = name.to_lowercase();
            words.iter().all(|word| name.contains(word))
        };
        let mut fallback = None;
        for file in self.post["main"].as_array().into_iter().flatten() {
            if self.deleted_messages.contains(text(file, "messageId"))
                || !accepts(text(file, "kind"), text(file, "name"))
            {
                continue;
            }
            let id = text(file, "id");
            if file["thumbnail"] == true {
                return Ok(Some(id));
            }
            fallback.get_or_insert(id);
        }
        let key = self.files_key();
        for (id, mark) in &self.marks {
            if mark.main {
                continue;
            }
            // Older entries lack a comment index. Read only the needed fields
            // and stop at the first preview. A later sync writes the index.
            let legacy;
            let item = match &mark.comment {
                Some(item) => item,
                None => {
                    legacy = tx.need::<CommentIndex>(&key, id)?;
                    &legacy
                }
            };
            if !accepts(&item.kind, &item.name) {
                continue;
            }
            if item.thumbnail {
                return Ok(Some(id));
            }
            fallback.get_or_insert(id);
        }
        Ok(fallback)
    }
    fn cover(&self, tx: &Tx, matched: Option<&str>) -> Result<V> {
        if self.deleted() {
            return Ok(V::Null);
        }
        let id = match matched {
            Some(id) => id,
            None => match self.matching_file(tx, "", &[])? {
                Some(id) => id,
                None => return Ok(V::Null),
            },
        };
        if let Some(file) = self.post["main"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|f| f["id"] == id)
        {
            return Ok(file.clone());
        }
        tx.need(&self.files_key(), id)
    }
    fn mark_deleted(&mut self, tx: &mut Tx, messages: &BTreeSet<String>) -> Result<()> {
        let added: Vec<_> = self
            .message_ids()
            .filter(|id| messages.contains(*id) && !self.deleted_messages.contains(*id))
            .map(str::to_owned)
            .collect();
        if !added.is_empty() {
            self.deleted_messages.extend(added);
            self.revision = uid();
            tx.put("library", self.id(), self)?;
        }
        Ok(())
    }
    fn record(&mut self, tx: &mut Tx, media: &V, main: bool) -> Result<()> {
        validate_media(media)?;
        let id = required(media, "id")?;
        if main {
            ensure!(
                media["zone"] == "main" && media["chatId"] == self.post["chatId"],
                "主帖附件来源不一致。"
            );
        } else {
            let (cid, root) = self.thread.as_ref().context("评论缺少所属讨论串。")?;
            ensure!(
                media["zone"] == "comment"
                    && media["postId"] == self.id()
                    && text(media, "chatId") == cid
                    && text(media, "threadId") == root,
                "评论不属于此主帖。"
            );
        }
        let identity = identity(media);
        let old = self.marks.get(id);
        let unseen = match old {
            Some(m) if m.identity == identity => m.unseen,
            _ if main => self.round > 0,
            _ => self.baseline,
        };
        self.marks.insert(
            id.into(),
            Mark {
                identity,
                main,
                unseen,
                round: self.round,
                comment: (!main).then(|| CommentIndex {
                    kind: text(media, "kind").to_owned(),
                    name: text(media, "name").to_owned(),
                    thumbnail: media["thumbnail"] == true,
                }),
            },
        );
        tx.put(&self.files_key(), id, media)
    }
    fn prune(&mut self, tx: &mut Tx, main: bool) -> Result<()> {
        let key = self.files_key();
        for (id, m) in &self.marks {
            if m.main == main && m.round != self.round {
                tx.del(&key, id)?
            }
        }
        self.marks
            .retain(|_, m| m.main != main || m.round == self.round);
        Ok(())
    }
    fn create(tx: &mut Tx, id: &str, post: V) -> Result<bool> {
        check_post(&post, id)?;
        if tx.get::<Self>("library", id)?.is_some() {
            return Ok(false);
        }
        let mut entry = Self {
            post,
            marks: BTreeMap::new(),
            revision: uid(),
            thread: None,
            round: 0,
            baseline: false,
            done: false,
            cursor: None,
            unavailable: false,
            deleted_messages: BTreeSet::new(),
        };
        for media in entry.post["main"].as_array().unwrap().clone() {
            entry.record(tx, &media, true)?;
        }
        tx.put("library", id, &entry)?;
        Ok(true)
    }

    /// A complete head-to-end walk of the *same* thread is the only proof of
    /// absence. A partial page, a lost discussion or stale command reply is not.
    fn merge(&mut self, tx: &mut Tx, fresh: Option<V>, page: V) -> Result<()> {
        let id = self.id().to_owned();
        if let Some(post) = fresh {
            check_post(&post, &id)?;
            ensure!(
                post["chatId"] == self.post["chatId"] && post["albumId"] == self.post["albumId"],
                "主帖身份已改变。"
            );
            self.post = post;
            ensure!(!self.deleted(), "主帖已变化，请重新检查。");
            self.unavailable = false;
            self.round += 1;
            self.cursor = None;
            for m in self.post["main"].as_array().unwrap().clone() {
                self.record(tx, &m, true)?;
            }
            self.prune(tx, true)?;
        }
        let files = list(&page)?;
        self.done = page["done"].as_bool().context("未能确认本页是否完整。")?;
        if page["hasDiscussion"] == true {
            let target = (
                required(&page, "threadChatId")?.to_owned(),
                required(&page, "threadId")?.to_owned(),
            );
            ensure!(
                self.thread.as_ref().is_none_or(|t| t == &target),
                "原讨论串已变化，已保留上次读取结果。"
            );
            self.thread = Some(target);
            for m in files {
                self.record(tx, m, false)?;
            }
            if self.done {
                ensure!(
                    files.is_empty() && page["cursor"].is_null(),
                    "本次未读到可信的评论末尾，原记录已保留。"
                );
                self.prune(tx, false)?;
            }
        } else {
            ensure!(
                page["hasDiscussion"] == false
                    && self.thread.is_none()
                    && self.done
                    && files.is_empty(),
                "原讨论区暂时不可用，已保留旧评论。"
            );
        }
        self.cursor = if self.done {
            self.baseline = true;
            None
        } else {
            Some(next_cursor(&page, self.cursor.as_deref().unwrap_or(""))?)
        };
        self.revision = uid();
        tx.put("library", &id, self)
    }
}

// Receipt metadata is snapshotted in one read. Filesystem work runs after the
// transaction to avoid holding a database snapshot across a sleeping drive.
struct Local {
    queue: Option<String>,
    receipt: Option<Receipt>,
    bad: bool,
}
impl Local {
    fn read(tx: &Tx, id: &str, m: &Mark) -> Result<Self> {
        let queue = tx.get("queue", id)?;
        let receipt = tx
            .get::<Receipt>("local", id)?
            .filter(|r| r.identity == m.identity);
        let bad = match &receipt {
            None => false,
            Some(r) => tx.get::<String>("invalid", id)?.as_deref() == Some(fingerprint(r).as_str()),
        };
        Ok(Self {
            queue,
            receipt,
            bad,
        })
    }
    fn label(&self) -> &'static str {
        if self.queue.is_some() {
            return "queued";
        }
        match &self.receipt {
            Some(r) => status(r, self.bad),
            None => "none",
        }
    }
}
pub(crate) fn fingerprint(r: &Receipt) -> String {
    digest(format!("{}\0{}\0{}", r.path, r.hash, r.identity).as_bytes())
}
fn unsafe_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}
pub(crate) fn status(r: &Receipt, bad: bool) -> &'static str {
    let path = Path::new(&r.path);
    if !path.is_absolute() {
        return "offline";
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() || unsafe_link(&meta) || meta.len() != r.size || bad => {
            "invalid"
        }
        Ok(_) => "saved",
        Err(e) if e.kind() == ErrorKind::NotFound && parent_online(path) => "missing",
        Err(_) => "offline",
    }
}
fn parent_online(path: &Path) -> bool {
    for parent in path.ancestors().skip(1) {
        match fs::symlink_metadata(parent) {
            Ok(meta) => return meta.is_dir() && !unsafe_link(&meta),
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(_) => return false,
        }
    }
    false
}
fn verify_bytes(r: Receipt) -> Result<bool> {
    match status(&r, false) {
        "offline" => bail!("本机路径暂不可访问，请确认磁盘在线且有读取权限。"),
        "missing" => bail!("本机文件已不存在，可以单独补下载。"),
        "invalid" => return Ok(false),
        _ => (),
    }
    let mut file = fs::File::open(&r.path).context("本机文件不可读取。")?;
    let mut digest = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    let mut total = 0;
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        digest.update(&buffer[..n]);
    }
    Ok(total == r.size && format!("{:x}", digest.finalize()) == r.hash)
}

struct Snapshot {
    entry: Entry,
    local: Option<BTreeMap<String, Local>>,
    files: Option<Vec<V>>,
}
impl Snapshot {
    fn read(tx: &Tx, entry: Entry, detail: bool, browse_only: bool) -> Result<Self> {
        // The viewer only needs the index, even if the download disk is offline.
        let local = if browse_only {
            None
        } else {
            let mut local = BTreeMap::new();
            for (id, mark) in &entry.marks {
                local.insert(id.clone(), Local::read(tx, id, mark)?);
            }
            Some(local)
        };
        let files = if detail {
            Some(tx.list(&entry.files_key())?)
        } else {
            None
        };
        Ok(Self {
            entry,
            local,
            files,
        })
    }
    fn describe(self) -> (V, bool) {
        let source = self.entry.source_status();
        let anchor = self.entry.anchor().map(str::to_owned);
        let mut post = self.entry.post;
        post["sourceStatus"] = json!(source);
        // A partially deleted album can still be opened through a surviving
        // message. Keep the old index visible, but don't link its missing items.
        let mark_deleted = |m: &mut V| {
            if m["zone"] == "main" && self.entry.deleted_messages.contains(text(m, "messageId")) {
                m["sourceDeleted"] = json!(true);
            }
        };
        if !self.entry.deleted_messages.is_empty()
            && let Some(main) = post["main"].as_array_mut()
        {
            main.iter_mut().for_each(mark_deleted);
        }
        if let Some(id) = anchor {
            post["messageId"] = json!(id);
        }
        post["tags"] = json!(tags(text(&post, "text")));
        let mut labels = BTreeMap::new();
        if let Some(local) = &self.local {
            for (id, l) in local {
                labels.insert(id.as_str(), l.label());
            }
            post["saved"] = json!(labels.values().filter(|l| **l == "saved").count());
        }
        post["files"] = json!(self.entry.marks.len());
        post["unseen"] = json!(self.entry.marks.values().filter(|m| m.unseen).count());
        post["done"] = json!(self.entry.done);
        post["cursor"] = json!(self.entry.cursor);
        if let Some(mut files) = self.files {
            for m in &mut files {
                mark_deleted(m);
                let id = text(m, "id").to_owned();
                m["unseen"] = json!(self.entry.marks.get(&id).is_some_and(|m| m.unseen));
                let Some(local) = self.local.as_ref().and_then(|map| map.get(&id)) else {
                    continue;
                };
                m["local"] = json!(labels.get(id.as_str()));
                if let Some(t) = &local.queue {
                    m["taskId"] = json!(t)
                }
                if let Some(r) = &local.receipt {
                    m["path"] = json!(r.path)
                }
            }
            files.sort_by_key(|m| {
                (
                    m["zone"] != "main",
                    std::cmp::Reverse(m["date"].as_i64().unwrap_or(0)),
                )
            });
            post["media"] = V::Array(files);
        }
        (post, labels.values().any(|label| *label == "missing"))
    }
}

// Both the count and the confirmation refer to the entire account, including
// rows that are on another page or hidden by the current search.
fn deleted_summary(s: &Session, entries: &[Entry]) -> Result<(usize, String)> {
    let deleted: Vec<_> = entries
        .iter()
        .filter(|e| e.deleted())
        .map(|e| (e.id(), &e.revision))
        .collect();
    let token = if deleted.is_empty() {
        String::new()
    } else {
        digest(serde_json::to_vec(&(s, &deleted))?)
    };
    Ok((deleted.len(), token))
}

impl App {
    pub(crate) fn flush_deletions(&self) {
        if let Ok(s) = self.remote.session()
            && let Err(e) = self.apply_deletions(&s)
            && self.current(&s).is_ok()
        {
            self.record_fault(&e);
        }
    }

    fn apply_deletions(&self, s: &Session) -> Result<()> {
        let mut pending = self.deletions.lock().unwrap();
        self.current(s)?;
        // Retry any failed transaction before draining the bounded native queue.
        if pending.owner == *s {
            self.store_deletions(s, &pending.updates)?;
        } else {
            pending.owner = s.clone();
        }
        pending.updates = self.remote.take_deletions(s);
        self.store_deletions(s, &pending.updates)?;
        pending.updates.clear();
        Ok(())
    }

    fn store_deletions(&self, s: &Session, updates: &Deletions) -> Result<()> {
        if updates.is_empty() {
            return Ok(());
        }
        self.write(s, |tx| {
            for (chat, ids) in updates {
                // Reader post IDs start with "<chat>:" for both albums and
                // single posts. Unrelated chats need no library traversal.
                for mut entry in tx.list::<Entry>(&format!("library:{chat}"))? {
                    if text(&entry.post, "chatId") == chat {
                        entry.mark_deleted(tx, ids)?;
                    }
                }
            }
            Ok(())
        })
    }

    fn forget_deleted(&self, s: &Session, v: &V) -> Result<V> {
        let confirmed = required(v, "deletedToken")?;
        self.write(s, |tx| {
            let entries = tx.list::<Entry>("library")?;
            let (count, token) = deleted_summary(s, &entries)?;
            ensure!(
                count > 0 && token == confirmed,
                "已删除的主帖有变化，请刷新后重新确认。"
            );
            for entry in entries.iter().filter(|e| e.deleted()) {
                entry.forget(tx)?;
            }
            Ok(json!({"removed":count}))
        })
    }

    async fn library_list(&self, s: &Session, v: &V) -> Result<V> {
        let (offset, limit) = page(v);
        let filter = text(v, "filter");
        let browse_only = v["browseOnly"] == true;
        let missing = !browse_only && filter == "missing";
        let channel = text(v, "chatId");
        let query = text(v, "q").to_lowercase();
        let kind = text(v, "kind");
        let sort = text(v, "sort");
        ensure!(
            matches!(
                kind,
                "" | "photo" | "video" | "audio" | "document" | "other"
            ),
            "媒体类型无效。"
        );
        ensure!(
            matches!(sort, "" | "newest" | "oldest" | "most"),
            "排序方式无效。"
        );
        let selected = v["tags"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(V::as_str)
            .map(|v| v.trim().to_lowercase())
            .collect::<Vec<_>>();
        let (channels, mut snapshots, total, deleted) = self.db.read(&s.0, |tx| {
            let mut channels = BTreeMap::new();
            let mut entries = Vec::new();
            let all = tx.list::<Entry>("library")?;
            let summary = deleted_summary(s, &all)?;
            for entry in all {
                let p = &entry.post;
                let chat = text(p, "chatId");
                channels.insert(
                    chat.to_owned(),
                    json!({"id":chat,"title":p["channelTitle"],"managed":true}),
                );
                if (!channel.is_empty() && channel != chat)
                    || (filter == "new" && !entry.marks.values().any(|m| m.unseen))
                {
                    continue;
                }
                if !selected.is_empty() {
                    let labels = tags(text(p, "text"))
                        .into_iter()
                        .map(|t| t.to_lowercase())
                        .collect::<Vec<_>>();
                    if !selected.iter().all(|tag| labels.contains(tag)) {
                        continue;
                    }
                }
                // Terms already found in the channel or post may be combined
                // with terms in a single matching attachment's filename.
                let mut remaining = Vec::new();
                if !query.is_empty() {
                    let caption = format!(
                        "{} {} {}",
                        text(p, "title"),
                        text(p, "text"),
                        text(p, "channelTitle")
                    )
                    .to_lowercase();
                    remaining.extend(query.split_whitespace().filter(|w| !caption.contains(w)));
                }
                let matched = if kind.is_empty() && remaining.is_empty() {
                    None
                } else {
                    let Some(id) = entry.matching_file(tx, kind, &remaining)? else {
                        continue;
                    };
                    Some(id.to_owned())
                };
                entries.push((entry, matched));
            }
            let date = |e: &Entry| e.post["date"].as_i64().unwrap_or(0);
            match sort {
                "oldest" => entries.sort_by_key(|(e, _)| date(e)),
                "most" => entries.sort_by_key(|(e, _)| std::cmp::Reverse((e.marks.len(), date(e)))),
                _ => entries.sort_by_key(|(e, _)| std::cmp::Reverse(date(e))),
            }
            let total = entries.len();
            let selected = if missing {
                entries
            } else {
                entries.into_iter().skip(offset).take(limit).collect()
            };
            let snapshots = selected
                .into_iter()
                .map(|(mut e, matched)| {
                    // Only materialize the selected cover for the page in view.
                    e.post["cover"] = e.cover(tx, matched.as_deref())?;
                    Snapshot::read(tx, e, false, browse_only)
                })
                .collect::<Result<Vec<_>>>()?;
            Ok((
                channels.into_values().collect::<Vec<_>>(),
                snapshots,
                total,
                summary,
            ))
        })?;
        let result = tokio::task::spawn_blocking(move || {
            let rows = snapshots
                .drain(..)
                .map(Snapshot::describe)
                .filter(|(_, lost)| !missing || *lost)
                .map(|(post, _)| post)
                .collect::<Vec<_>>();
            let total = if missing { rows.len() } else { total };
            let items = if missing {
                rows.into_iter().skip(offset).take(limit).collect()
            } else {
                rows
            };
            json!({"items":items,"channels":channels,"total":total,
                "deletedCount":deleted.0,"deletedToken":deleted.1})
        })
        .await?;
        self.current(s)?;
        Ok(result)
    }
    async fn library_detail(&self, s: &Session, v: &V) -> Result<V> {
        let id = required(v, "id")?;
        let snapshot = self.db.read(&s.0, |tx| {
            Snapshot::read(tx, tx.need("library", id)?, true, v["browseOnly"] == true)
        })?;
        let (post, _) = tokio::task::spawn_blocking(move || snapshot.describe()).await?;
        self.current(s)?;
        Ok(post)
    }
    async fn sync_post(&self, s: &Session, v: &V) -> Result<V> {
        let id = required(v, "id")?;
        let mut entry: Entry = self.db.read(&s.0, |t| t.need("library", id))?;
        ensure!(!entry.deleted(), "原帖已删除，可以查看已收录的内容。");
        let anchor = entry.anchor().context("相册暂时不可访问，已保留原记录。")?;
        let from_head = v["reset"] == true
            || entry.done
            || entry.cursor.is_none()
            || entry.unavailable
            || entry.post["messageId"] != anchor;
        let fresh = if from_head {
            let result = self
                .read(
                    s,
                    json!({"action":"post","chatId":entry.post["chatId"],
                "messageId":anchor}),
                )
                .await
                .and_then(|post| {
                    check_post(&post, id)?;
                    Ok(post)
                });
            // Only a failed main-post read affects availability. A missing
            // discussion, timeout or permission error never proves deletion.
            if entry.unavailable != result.is_err() {
                self.write(s, |tx| {
                    let current: Entry = tx.need("library", id)?;
                    ensure!(
                        current.revision == entry.revision,
                        "主帖已被更新，请重新打开。"
                    );
                    entry.unavailable = result.is_err();
                    entry.revision = uid();
                    tx.put("library", id, &entry)
                })?;
            }
            Some(result?)
        } else {
            None
        };
        let page = self
            .read(
                s,
                json!({"action":"comments","post":fresh.as_ref().unwrap_or(&entry.post),
            "cursor":if from_head{None}else{entry.cursor.as_ref()}}),
            )
            .await?;
        self.apply_deletions(s)?;
        self.write(s, |tx| {
            let current: Entry = tx.need("library", id)?;
            ensure!(
                current.revision == entry.revision,
                "主帖已被更新，请重新打开。"
            );
            entry.merge(tx, fresh, page)
        })?;
        self.library_detail(s, v).await
    }

    async fn import_posts(&self, s: &Session, v: &V) -> Result<V> {
        let posts = v["posts"].as_array().context("请选择主帖。")?;
        ensure!(!posts.is_empty(), "请至少选择一条主帖。");
        let _guard = IMPORT_GATE.lock().await;
        self.current(s)?;
        let mut added = 0;
        let mut failed = Vec::new();
        for post in posts {
            let id = required(post, "id")?;
            let result = async {
                if self
                    .db
                    .read(&s.0, |t| Ok(t.get::<Entry>("library", id)?.is_some()))?
                {
                    return Ok(false);
                }
                let fresh = self
                    .read(
                        s,
                        json!({"action":"post","chatId":required(post,"chatId")?,
                    "messageId":required(post,"messageId")?}),
                    )
                    .await?;
                self.write(s, |t| Entry::create(t, id, fresh))
            }
            .await;
            match result {
                Ok(true) => added += 1,
                Ok(false) => (),
                Err(e) => {
                    self.current(s)?;
                    failed.push(json!({"id":id,"reason":e.to_string()}))
                }
            }
        }
        Ok(json!({"added":added,"failed":failed}))
    }

    async fn local_action(&self, s: &Session, action: &str, id: &str) -> Result<V> {
        let receipt: Receipt = self.db.read(&s.0, |tx| tx.need("local", id))?;
        if action == "locate" {
            ensure!(
                status(&receipt, false) == "saved",
                "文件已变化或位置无法访问，请刷新后重试。"
            );
            self.current(s)?;
            locate(&receipt.path).await?;
            return Ok(json!({"ok":true}));
        }
        let expected = fingerprint(&receipt);
        let valid = tokio::task::spawn_blocking(move || verify_bytes(receipt)).await??;
        self.write(s, |tx| {
            let current: Receipt = tx.need("local", id)?;
            ensure!(
                fingerprint(&current) == expected,
                "本机记录已更新，请重新校验。"
            );
            if valid {
                tx.del("invalid", id)
            } else {
                tx.put("invalid", id, &expected)
            }
        })?;
        Ok(json!({"ok":true,"valid":valid}))
    }

    pub async fn library_api(&self, s: &Session, v: &V) -> Result<V> {
        let action = required(v, "action")?;
        if matches!(
            action,
            "library" | "libraryPost" | "syncPost" | "forgetDeleted"
        ) {
            self.apply_deletions(s)?;
        }
        match action {
            "library" if v.get("checkImported").is_some() => {
                let ids = v["checkImported"]
                    .as_array()
                    .filter(|ids| (1..=3).contains(&ids.len()))
                    .context("请选择本次待核对的主帖。")?;
                let _guard = IMPORT_GATE.lock().await;
                self.current(s)?;
                self.db.read(&s.0, |tx| {
                    let mut imported = Vec::new();
                    for item in ids {
                        let id = item
                            .as_str()
                            .filter(|x| !x.is_empty())
                            .context("主帖编号无效")?;
                        if tx.get::<Entry>("library", id)?.is_some() {
                            imported.push(id);
                        }
                    }
                    Ok(json!({"imported": imported}))
                })
            }
            "library" => self.library_list(s, v).await,
            "libraryPost" => self.library_detail(s, v).await,
            "syncPost" => self.sync_post(s, v).await,
            "import" => self.import_posts(s, v).await,
            "forgetDeleted" => self.forget_deleted(s, v),
            "seen" | "forget" => self.write(s, |tx| {
                let id = required(v, "id")?;
                let mut entry: Entry = tx.need("library", id)?;
                if action == "seen" {
                    for m in entry.marks.values_mut() {
                        m.unseen = false;
                    }
                    entry.revision = uid();
                    tx.put("library", id, &entry)?;
                } else {
                    entry.forget(tx)?;
                }
                Ok(json!({"ok":true}))
            }),
            "locate" if !text(v, "taskId").is_empty() => {
                let path = self.db.read(&s.0, |tx| {
                    let job: crate::tasks::Batch = tx.need("batch", required(v, "taskId")?)?;
                    let key = required(v, "id")?;
                    let f = job
                        .files
                        .iter()
                        .find(|f| f.id == key && f.done())
                        .context("该批次尚无这个文件的完成记录。")?;
                    Ok(f.receipt())
                })?;
                ensure!(
                    status(&path, false) == "saved",
                    "该批次保存的文件已变化或位置无法访问。"
                );
                self.current(s)?;
                locate(&path.path).await?;
                Ok(json!({"ok":true}))
            }
            "locate" | "verify" => self.local_action(s, action, required(v, "id")?).await,
            "scans" => self.db.read(&s.0, |tx| {
                let id = text(v, "id");
                let kind = text(v, "kind");
                ensure!(matches!(kind, "" | "import" | "download"), "草稿类型无效。");
                let mut items = if id.is_empty() {
                    tx.list::<V>("scan")?
                } else {
                    vec![tx.need::<V>("scan", id)?]
                };
                items.retain(|row| kind.is_empty() || row["kind"] == kind);
                for item in &mut items {
                    if v["summary"] == true {
                        if let Some(obj) = item.as_object_mut()
                            && let Some(snapshot) = obj.remove("snapshot")
                        {
                            obj.insert("progress".into(), scan_progress(&snapshot));
                        } else if item["kind"] == "import"
                            && item["progress"]["posts"] == 1
                            && item["progress"].get("postTitle").is_none()
                            && let Some(snapshot) =
                                tx.get::<V>("scanPayload", required(item, "id")?)?
                        {
                            // Older single-post drafts only named the channel. Resolve
                            // their titles without opening whole-channel payloads.
                            item["progress"] = scan_progress(&snapshot);
                        }
                    } else if item["snapshot"].is_null() {
                        item["snapshot"] = tx.need("scanPayload", required(item, "id")?)?;
                    }
                }
                items.sort_by_key(|x| std::cmp::Reverse(x["updated"].as_i64().unwrap_or_default()));
                Ok(json!({"items":items}))
            }),
            "forgetScan" => self.write(s, |tx| {
                tx.del("scanPayload", required(v, "id")?)?;
                tx.del("scan", required(v, "id")?)?;
                Ok(json!({"ok":true}))
            }),
            "saveScan" => self.write(s, |tx| save_scan(tx, v)),
            _ => bail!("不支持的资源库操作。"),
        }
    }
}

#[cfg(windows)]
async fn locate(path: &str) -> Result<()> {
    let system =
        PathBuf::from(std::env::var_os("SystemRoot").context("找不到 Windows 系统目录。")?);
    ensure!(system.is_absolute(), "系统目录不可用。");
    std::process::Command::new(system.join("explorer.exe"))
        .arg("/select,")
        .arg(path)
        .spawn()
        .context("无法打开资源管理器。")?;
    Ok(())
}
#[cfg(target_os = "linux")]
fn show_items_argument(path: &Path) -> Result<String> {
    let uri = url::Url::from_file_path(path).map_err(|_| anyhow::anyhow!("文件路径无效。"))?;
    // gdbus parses this argument as a GVariant string array. A filename may
    // contain quotes even after conversion to a file URI.
    Ok(format!("['{}']", uri.as_str().replace('\'', "%27")))
}

#[cfg(target_os = "linux")]
async fn locate(path: &str) -> Result<()> {
    use std::{process::Stdio, time::Duration};
    use tokio::{process::Command, time::timeout};

    async fn launch(program: &str, args: &[&str]) -> bool {
        let mut cmd = Command::new(program);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        matches!(timeout(Duration::from_secs(5), cmd.status()).await, Ok(Ok(s)) if s.success())
    }

    let path = Path::new(path);
    let uris = show_items_argument(path)?;
    if launch(
        "/usr/bin/gdbus",
        &[
            "call",
            "--session",
            "--dest",
            "org.freedesktop.FileManager1",
            "--object-path",
            "/org/freedesktop/FileManager1",
            "--method",
            "org.freedesktop.FileManager1.ShowItems",
            &uris,
            "''",
        ],
    )
    .await
    {
        return Ok(());
    }
    // Some desktop environments do not implement ShowItems. Only open the
    // containing directory, never run the downloaded file itself.
    let folder = path
        .parent()
        .and_then(Path::to_str)
        .context("文件路径无效。")?;
    ensure!(
        launch("/usr/bin/gio", &["open", folder]).await,
        "无法打开文件管理器，请在桌面环境中查看文件位置。"
    );
    Ok(())
}

#[cfg(not(any(windows, target_os = "linux")))]
async fn locate(_: &str) -> Result<()> {
    bail!("此系统不支持定位文件。")
}

fn safe_scan(v: &V) -> bool {
    match v {
        V::Object(map) => map.iter().all(|(k, x)| {
            let name = k.to_ascii_lowercase();
            match name.as_str() {
                "entry" | "password" | "apihash" | "token" | "secret" | "phone" | "code"
                | "auth" => false,
                "kind" | "zone" => x != "bot",
                "source" => x.as_str().is_some_and(|s| {
                    let lower = s.trim().to_ascii_lowercase();
                    !lower.contains("/+")
                        && !lower.contains("/joinchat/")
                        && !s.contains('#')
                        && (!s.contains('?')
                            || url::Url::parse(s).is_ok_and(|u| {
                                u.query_pairs().all(|(name, _)| {
                                    matches!(name.as_ref(), "single" | "t" | "mode" | "embed")
                                })
                            }))
                }),
                _ => safe_scan(x),
            }
        }),
        V::Array(a) => a.iter().all(safe_scan),
        _ => true,
    }
}

fn scan_progress(snapshot: &V) -> V {
    let count = |value: &V| value.as_array().map(Vec::len);
    let read = &snapshot["read"];
    let mut progress = json!({"posts":count(&read["posts"]),
        "selected":count(&read["selected"]),
        "files":count(&snapshot["prepared"]["selected"])});
    if snapshot["imported"].is_array() {
        progress["unconfirmed"] = json!(count(&snapshot["unconfirmed"]).unwrap_or_default());
        if count(&read["posts"]) == Some(1) {
            progress["postTitle"] = json!(text(&read["posts"][0], "title"));
        }
    }
    progress
}

fn save_scan(tx: &mut Tx, v: &V) -> Result<V> {
    let id = required(v, "id")?;
    let kind = required(v, "kind")?;
    let state = required(v, "state")?;
    let snapshot = &v["snapshot"];
    let read = &snapshot["read"];
    ensure!(
        Uuid::parse_str(id).is_ok() && matches!(state, "ready" | "paused"),
        "无效的选帖进度。"
    );
    ensure!(
        match kind {
            "import" => snapshot["imported"].is_array(),
            "download" => snapshot["form"]["kind"] == "channel",
            _ => false,
        } && read["posts"].is_array()
            && read["selected"].is_array()
            && read["done"].is_boolean()
            && safe_scan(snapshot),
        "仅可保存频道选帖进度，请检查来源。"
    );
    let previous = tx.get::<V>("scan", id)?;
    ensure!(
        previous.as_ref().is_none_or(|x| x["kind"] == kind),
        "进度类型已改变，请从原入口继续。"
    );
    let held = previous.is_some_and(|x| x["pauseAll"] == true) && v["resume"] != true;
    let state = if held { "paused" } else { state };
    // Polling the task centre only reads compact headers. Persist the resumable
    // selection in the same transaction, and load it only for the chosen scan.
    tx.put("scanPayload", id, snapshot)?;
    tx.put(
        "scan",
        id,
        &json!({"id":id,"title":required(v,"title")?,"kind":kind,
        "updated":now(),"state":state,"progress":scan_progress(snapshot),"pauseAll":held}),
    )?;
    Ok(json!({"ok":true,"paused":state=="paused"}))
}

// Only previews fetched through Reader live here. In particular, never walk
// the TDLib files tree or a download destination when trimming this cache.
const HEADER: &[u8] = b"TelegramEnhance thumbnail 2\n";
const MAX_THUMB: u64 = 2_796_300;

#[derive(Default)]
struct Cache {
    epoch: u64,
    bytes: u64,
    root: Option<PathBuf>,
}
static CACHE: Mutex<Cache> = Mutex::new(Cache {
    epoch: 0,
    bytes: 0,
    root: None,
});
static READERS: [tokio::sync::Mutex<()>; 32] = [const { tokio::sync::Mutex::const_new(()) }; 32];

fn cache_dir(root: &Path) -> Result<PathBuf> {
    let dir = root.join("thumbnails");
    if let Err(err) = fs::create_dir(&dir)
        && err.kind() != ErrorKind::AlreadyExists
    {
        return Err(err.into());
    }
    let meta = fs::symlink_metadata(&dir)?;
    ensure!(meta.is_dir() && !unsafe_link(&meta), "缩略图缓存路径无效。");
    Ok(dir)
}

fn thumb_key(account: &str, m: &V) -> String {
    digest(
        json!([
            account,
            m["id"],
            m["chatId"],
            m["messageId"],
            m["uniqueId"],
            m["size"],
            m["kind"],
            m["zone"],
            m["threadId"]
        ])
        .to_string(),
    )
}
fn valid_preview(url: &str) -> bool {
    let Some((prefix, data)) = url.split_once(',') else {
        return false;
    };
    matches!(
        prefix,
        "data:image/jpeg;base64" | "data:image/png;base64" | "data:image/webp;base64"
    ) && !data.is_empty()
        && data
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'='))
}
fn owned_thumb(path: &Path) -> Option<(fs::Metadata, fs::File)> {
    let key = path.file_name()?.to_str()?.strip_suffix(".thumb")?;
    if key.len() != 64 || !key.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || unsafe_link(&meta) || meta.len() > MAX_THUMB {
        return None;
    }
    let mut f = fs::File::open(path).ok()?;
    let mut header = [0u8; HEADER.len()];
    f.read_exact(&mut header).ok()?;
    (header == HEADER).then_some((meta, f))
}
fn cached(root: &Path, key: &str) -> Option<String> {
    let path = cache_dir(root).ok()?.join(format!("{key}.thumb"));
    let (_, f) = owned_thumb(&path)?;
    let mut url = String::new();
    f.take(MAX_THUMB).read_to_string(&mut url).ok()?;
    valid_preview(&url).then_some(url)
}

impl Cache {
    fn trim(&mut self, root: &Path, limit: Option<u64>) -> Result<u64> {
        let dir = cache_dir(root)?;
        let mut bytes = 0u64;
        let mut rows = Vec::new();
        for item in fs::read_dir(dir)? {
            let path = item?.path();
            if let Some((meta, _)) = owned_thumb(&path) {
                bytes = bytes.saturating_add(meta.len());
                if limit.is_some() {
                    rows.push((meta.modified().ok(), path, meta.len()));
                }
            }
        }
        if let Some(limit) = limit
            && bytes > limit
        {
            rows.sort_by_key(|row| row.0);
            for (_, path, len) in rows {
                if bytes <= limit {
                    break;
                }
                if owned_thumb(&path).is_some() {
                    fs::remove_file(path)?;
                    bytes = bytes.saturating_sub(len);
                }
            }
        }
        self.root = Some(root.to_owned());
        self.bytes = bytes;
        Ok(bytes)
    }

    fn save(&mut self, root: &Path, key: &str, url: &str, limit: u64) -> Result<()> {
        let n = (url.len() + HEADER.len()) as u64;
        if n > MAX_THUMB || n > limit || !valid_preview(url) {
            return Ok(());
        }
        if self.root.as_deref() != Some(root) || self.bytes.saturating_add(n) > limit {
            // Reclaim a little headroom to avoid traversing the folder on every miss.
            self.trim(root, Some((limit - n).min(limit - limit / 10)))?;
        }
        let path = cache_dir(root)?.join(format!("{key}.thumb"));
        let mut f = fs::File::create_new(&path)?;
        if let Err(err) = f
            .write_all(HEADER)
            .and_then(|()| f.write_all(url.as_bytes()))
        {
            drop(f);
            let _ = fs::remove_file(path);
            return Err(err.into());
        }
        self.bytes += n;
        Ok(())
    }
}

impl App {
    pub fn cache_size(&self, limit: Option<u64>) -> Result<u64> {
        let mut cache = CACHE.lock().unwrap();
        if limit.is_some() {
            cache.epoch = cache.epoch.wrapping_add(1)
        }
        cache.trim(&self.root, limit)
    }

    pub async fn thumbnail(&self, s: &Session, v: &V) -> Result<V> {
        let m = &v["media"];
        validate_media(m)?;
        let mut key = thumb_key(&s.0, m);
        // Preserve existing grid previews. Only photos offer a larger variant.
        if v["large"] == true && m["kind"] == "photo" {
            key = digest(format!("large:{key}"));
        }
        let stripe = u8::from_str_radix(&key[..2], 16)? as usize % READERS.len();
        let _guard = READERS[stripe].lock().await;
        self.current(s)?;
        let epoch = CACHE.lock().unwrap().epoch;
        let root = self.root.clone();
        let name = key.clone();
        if let Some(url) = tokio::task::spawn_blocking(move || cached(&root, &name)).await? {
            self.current(s)?;
            return Ok(json!({"dataUrl":url}));
        }
        let result = self.read(s, v.clone()).await?;
        let url = required(&result, "dataUrl")?.to_owned();
        let limit = self.prefs()?.cache_mb * 1_048_576;
        let root = self.root.clone();
        tokio::task::spawn_blocking(move || {
            let mut cache = CACHE.lock().unwrap();
            // A complete clear must not be undone by in-flight responses. A
            // full or inaccessible cache must not disable the live preview.
            if epoch == cache.epoch {
                let _ = cache.save(&root, &key, &url, limit);
            }
        })
        .await?;
        self.current(s)?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use std::{collections::VecDeque, sync::Arc};

    #[cfg(target_os = "linux")]
    #[test]
    fn file_manager_gets_one_absolute_uri_even_for_special_characters() {
        let arg = show_items_argument(Path::new("/tmp/a b'c#d?.mp4")).unwrap();
        assert_eq!(arg, "['file:///tmp/a%20b%27c%23d%3F.mp4']");
        assert!(show_items_argument(Path::new("relative.txt")).is_err());
    }

    fn media(id: &str) -> V {
        json!({"id":id,"uniqueId":format!("source{id}"),"messageId":id,"size":4,
            "kind":"photo","chatId":"-2","zone":"comment","threadId":"9","postId":"post1"})
    }
    fn post() -> V {
        let mut m = media("1");
        m["chatId"] = json!("-1");
        m["zone"] = json!("main");
        json!({"id":"post1","messageId":"1","chatId":"-1","channelTitle":"书房",
            "title":"今日推荐","text":"一本书 #读书","managed":true,"complete":true,"main":[m]})
    }
    fn comments(files: Vec<V>, cursor: Option<&str>) -> V {
        json!({"hasDiscussion":true,"done":cursor.is_none(),"items":files,"threadChatId":"-2",
               "threadId":"9","cursor":cursor})
    }

    #[derive(Default)]
    struct Stub {
        replies: Mutex<VecDeque<V>>,
        deleted: Mutex<Deletions>,
    }
    impl Stub {
        fn push(&self, v: V) {
            self.replies.lock().unwrap().push_back(v)
        }
        fn delete(&self, chat: i64, messages: Vec<i64>) {
            self.deleted
                .lock()
                .unwrap()
                .entry(chat.to_string())
                .or_default()
                .extend(messages.iter().map(i64::to_string));
        }
    }
    #[async_trait::async_trait]
    impl Remote for Stub {
        fn status(&self) -> V {
            json!({})
        }
        fn session(&self) -> Result<Session> {
            Ok(("111".into(), 2))
        }
        fn take_deletions(&self, expected: &Session) -> Deletions {
            assert_eq!(expected, &self.session().unwrap());
            std::mem::take(&mut *self.deleted.lock().unwrap())
        }
        async fn auth(&self, _: V) -> Result<V> {
            unreachable!()
        }
        async fn read(&self, g: u64, request: V) -> Result<V> {
            assert_eq!(g, 2);
            let reply = self
                .replies
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected Telegram read");
            if reply["expectAnchor"].is_string() {
                assert_eq!(request["messageId"], reply["expectAnchor"]);
            }
            ensure!(reply["fail"] != true, "暂时无法获取消息");
            Ok(reply)
        }
        async fn chunk(&self, _: u64, _: i32, _: i64, _: i32) -> Result<Vec<u8>> {
            unreachable!()
        }
        async fn finish(&self, _: u64, _: i32, _: i64) -> Result<()> {
            unreachable!()
        }
        async fn cancel(&self, _: u64, _: i32) {
            unreachable!()
        }
    }
    async fn call(app: &App, mut req: V) -> Result<V> {
        req["accountId"] = json!("111");
        req["generation"] = json!(2);
        app.call(req).await
    }

    #[tokio::test]
    async fn failed_head_read_is_reversible_and_comments_never_prove_deletion() -> Result<()> {
        let root = tempfile::tempdir()?;
        let remote = Arc::new(Stub::default());
        let app = App::new(root.path().into(), remote.clone())?;
        app.db.write("111", |tx| {
            Entry::create(tx, "post1", post())?;
            // Records written before source status was introduced still open.
            let mut old: V = tx.need("library", "post1")?;
            old.as_object_mut().unwrap().remove("unavailable");
            tx.put("library", "post1", &old)
        })?;
        let detail = json!({"action":"libraryPost","id":"post1","browseOnly":true});
        let sync = json!({"action":"syncPost","id":"post1","browseOnly":true});
        assert_eq!(
            call(&app, detail.clone()).await?["sourceStatus"],
            "available"
        );
        remote.push(json!({"fail":true}));
        assert!(call(&app, sync.clone()).await.is_err());
        let record = call(&app, detail.clone()).await?;
        assert_eq!(record["sourceStatus"], "unavailable");
        assert_eq!(record["media"].as_array().unwrap().len(), 1);
        assert_eq!(
            call(&app, json!({"action":"library"})).await?["deletedCount"],
            0
        );

        remote.push(post());
        remote.push(json!({"fail":true}));
        assert!(call(&app, sync.clone()).await.is_err());
        assert_eq!(call(&app, detail).await?["sourceStatus"], "available");
        remote.push(post());
        remote.push(comments(vec![], None));
        assert_eq!(call(&app, sync).await?["sourceStatus"], "available");
        Ok(())
    }

    #[tokio::test]
    async fn only_all_album_members_confirm_deletion_even_across_restarts() -> Result<()> {
        let root = tempfile::tempdir()?;
        let remote = Arc::new(Stub::default());
        let app = App::new(root.path().into(), remote.clone())?;
        let mut album = post();
        let id = "-1:album:8";
        album["id"] = json!(id);
        album["albumId"] = json!("8");
        album["messageIds"] = json!(["1", "2", "3"]);
        album["main"][0]["thumbnail"] = json!(true);
        let mut second = album["main"][0].clone();
        second["id"] = json!("2");
        second["messageId"] = json!("2");
        album["main"].as_array_mut().unwrap().push(second);
        app.db
            .write("111", |tx| Entry::create(tx, id, album.clone()))?;
        let detail = json!({"action":"libraryPost","id":id,"browseOnly":true});
        remote.delete(-2, vec![1, 2, 3]); // discussion
        remote.delete(-1, vec![1, 1, 4]);
        app.flush_deletions();
        drop(app);
        let app = App::new(root.path().into(), remote.clone())?;
        let partial = call(&app, detail.clone()).await?;
        assert_eq!(partial["sourceStatus"], "available");
        assert_eq!(partial["messageId"], "2");
        assert_eq!(partial["main"][0]["sourceDeleted"], true);
        assert_eq!(partial["media"][0]["sourceDeleted"], true);
        let list = json!({"action":"library","browseOnly":true});
        assert_eq!(
            call(&app, list.clone()).await?["items"][0]["cover"]["id"],
            "2"
        );
        let sync = json!({"action":"syncPost","id":id,"browseOnly":true});
        album["expectAnchor"] = json!("2");
        album["messageId"] = json!("2");
        album["messageIds"] = json!(["2", "3"]);
        remote.push(album);
        remote.push(comments(vec![], None));
        assert_eq!(call(&app, sync.clone()).await?["sourceStatus"], "available");
        remote.delete(-1, vec![3]);
        assert_eq!(
            call(&app, json!({"action":"library"})).await?["deletedCount"],
            0
        );
        remote.delete(-1, vec![2]);
        assert_eq!(call(&app, detail).await?["sourceStatus"], "deleted");
        assert!(call(&app, list).await?["items"][0]["cover"].is_null());
        assert!(call(&app, sync).await.is_err());
        Ok(())
    }

    #[tokio::test]
    async fn forget_deleted_requires_the_confirmed_account_snapshot_and_only_removes_indexes()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("image.png");
        fs::write(&path, b"image")?;
        let remote = Arc::new(Stub::default());
        let app = App::new(root.path().into(), remote.clone())?;
        let id = "-1:post:1";
        let mut first_post = post();
        first_post["id"] = json!(id);
        let mut comment = media("2");
        comment["postId"] = json!(id);
        app.db
            .write("222", |tx| Entry::create(tx, id, first_post.clone()))?;
        app.db.write("111", |tx| {
            Entry::create(tx, id, first_post.clone())?;
            for (chat, mid) in [("-3","1"),("-1","4"),("-1","5")] {
                let id = format!("{chat}:post:{mid}");
                let p = json!({"id":id,"chatId":chat,"messageId":mid,"managed":true,"complete":true,"main":[]});
                Entry::create(tx, &id, p)?;
            }
            let mut entry: Entry = tx.need("library", id)?;
            entry.merge(tx, Some(first_post), comments(vec![comment], Some("page1")))?;
            for kind in ["local","queue","batch","rule"] {
                tx.put(kind, "1", &"preserved")?;
            }
            Ok(())
        })?;
        remote.push(json!({"fail":true}));
        assert!(
            call(&app, json!({"action":"syncPost","id":"-1:post:5"}))
                .await
                .is_err()
        );
        remote.delete(-1, vec![1]);
        let list = json!({"action":"library","browseOnly":true,"chatId":"-3","limit":1});
        let first = call(&app, list.clone()).await?;
        assert_eq!(first["deletedCount"], 1);
        assert_eq!(first["items"][0]["sourceStatus"], "available");
        assert!(
            call(&app, json!({"action":"forgetDeleted","ids":["-1:post:4"]}))
                .await
                .is_err()
        );
        remote.delete(-3, vec![1]);
        let stale = json!({"action":"forgetDeleted","deletedToken":first["deletedToken"]});
        assert!(call(&app, stale).await.is_err());
        let second = call(&app, list).await?;
        assert_eq!(second["deletedCount"], 2);
        assert_eq!(second["total"], 1);
        let purge = json!({"action":"forgetDeleted","deletedToken":second["deletedToken"]});
        assert_eq!(call(&app, purge.clone()).await?["removed"], 2);
        assert!(call(&app, purge).await.is_err());
        let after = call(&app, json!({"action":"library","browseOnly":true})).await?;
        assert_eq!(after["total"], 2);
        assert_eq!(after["deletedCount"], 0);
        assert!(
            after["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["sourceStatus"] == "unavailable")
        );
        app.db.read("111", |tx| {
            assert!(tx.list::<V>(&format!("post-files-{id}"))?.is_empty());
            assert!(tx.get::<Entry>("library", "-1:post:4")?.is_some());
            for kind in ["local", "queue", "batch", "rule"] {
                assert_eq!(tx.need::<String>(kind, "1")?, "preserved");
            }
            Ok(())
        })?;
        assert_eq!(fs::read(path)?, b"image");
        app.db.read("222", |tx| {
            assert_eq!(
                tx.need::<Entry>("library", id)?.source_status(),
                "available"
            );
            Ok(())
        })
    }
    #[tokio::test]
    async fn import_confirms_ownership_handles_partial_success_and_keeps_other_accounts_empty()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let remote = Arc::new(Stub::default());
        let app = App::new(root.path().into(), remote.clone())?;
        let mut blocked = post();
        blocked["id"] = json!("blocked");
        blocked["managed"] = json!(false);
        remote.push(blocked.clone());
        remote.push(post());
        blocked["managed"] = json!(true);
        let response = call(
            &app,
            json!({"action":"import","posts":[blocked,post(),post()]}),
        )
        .await?;
        assert_eq!(response["added"], 1);
        assert_eq!(response["failed"][0]["id"], "blocked");
        assert!(
            app.db
                .read("222", |tx| tx.list::<Entry>("library"))?
                .is_empty()
        );
        let page = call(
            &app,
            json!({"action":"library","chatId":"-1","q":"书房 #读书"}),
        )
        .await?;
        assert_eq!(page["total"], 1);
        assert_eq!(page["items"][0]["files"], 1);
        assert_eq!(page["items"][0]["unseen"], 0);
        assert_eq!(page["items"][0]["tags"], json!(["#读书"]));
        let filter = |tags: V| json!({"action":"library","chatId":"-1","q":"一本","tags":tags});
        assert_eq!(call(&app, filter(json!(["#读书"]))).await?["total"], 1);
        assert_eq!(call(&app, filter(json!(["#读"]))).await?["total"], 0);
        assert_eq!(
            call(&app, filter(json!(["#读书", "#书房"]))).await?["total"],
            0
        );
        Ok(())
    }

    #[tokio::test]
    async fn gallery_search_matches_one_attachment_and_sorts_before_paging() -> Result<()> {
        let root = tempfile::tempdir()?;
        let app = App::new(root.path().into(), Arc::new(Stub::default()))?;
        app.db.write("111", |tx| {
            let mut first = post();
            first["date"] = json!(10);
            first["main"][0]["thumbnail"] = json!(true);
            first["main"][0]["name"] = json!("封面.jpg");
            Entry::create(tx, "post1", first.clone())?;
            let mut video = media("2");
            video["kind"] = json!("video");
            video["thumbnail"] = json!(true);
            video["name"] = json!("课堂 A.MP4");
            let mut entry: Entry = tx.need("library", "post1")?;
            entry.merge(tx, Some(first), comments(vec![video], Some("next")))?;
            for (id, date, kind) in [("newer", 30, "audio"), ("middle", 20, "video")] {
                let mut item = post();
                item["id"] = json!(id);
                item["date"] = json!(date);
                item["main"][0]["kind"] = json!(kind);
                item["main"][0]["name"] = json!("节目");
                Entry::create(tx, id, item)?;
            }
            // Browsing must not fall through to download receipt lookup.
            tx.put("local", "2", &false)
        })?;
        let request = json!({"action":"library","browseOnly":true,"limit":1});
        let newest = call(&app, request.clone()).await?;
        assert_eq!(newest["total"], 3);
        assert_eq!(newest["items"][0]["id"], "newer");
        assert_eq!(newest["items"][0]["cover"]["kind"], "audio");
        for sort in ["oldest", "most"] {
            let mut sorted = request.clone();
            sorted["sort"] = json!(sort);
            let page = call(&app, sorted).await?;
            assert_eq!(page["items"][0]["id"], "post1");
            assert_eq!(page["items"][0]["cover"]["id"], "1");
        }
        let mut filtered = request;
        filtered["kind"] = json!("video");
        filtered["offset"] = json!(1);
        let page = call(&app, filtered.clone()).await?;
        assert_eq!(page["total"], 2);
        assert_eq!(page["items"][0]["cover"]["id"], "2");
        assert_eq!(page["items"][0]["cover"]["zone"], "comment");
        assert!(page["items"][0].get("media").is_none());
        filtered["offset"] = json!(0);
        filtered["tags"] = json!(["#读书"]);
        filtered["q"] = json!("书房 课堂 a.mp4");
        let result = call(&app, filtered.clone()).await?;
        assert_eq!(result["total"], 1);
        assert_eq!(result["items"][0]["cover"]["name"], "课堂 A.MP4");
        filtered["q"] = json!("封面");
        assert_eq!(call(&app, filtered.clone()).await?["total"], 0);
        filtered["kind"] = json!("photo");
        assert_eq!(call(&app, filtered).await?["total"], 1);
        Ok(())
    }

    #[tokio::test]
    async fn legacy_reply_preview_is_searchable_without_a_main_attachment() -> Result<()> {
        let root = tempfile::tempdir()?;
        let app = App::new(root.path().into(), Arc::new(Stub::default()))?;
        app.db.write("111", |tx| {
            let mut p = post();
            p["main"] = json!([]);
            Entry::create(tx, "post1", p.clone())?;
            let mut reply = media("3");
            reply["thumbnail"] = json!(true);
            reply["name"] = json!("日落.jpg");
            let mut entry: Entry = tx.need("library", "post1")?;
            entry.merge(tx, Some(p), comments(vec![media("2"), reply], Some("next")))?;
            for mark in entry.marks.values_mut() {
                mark.comment = None;
            }
            tx.put("library", "post1", &entry)
        })?;
        for q in ["", "日落"] {
            let req = json!({"action":"library","browseOnly":true,"q":q});
            let item = &call(&app, req).await?["items"][0];
            assert_eq!(item["cover"]["id"], "3");
            assert_eq!(item["files"], 2);
        }
        Ok(())
    }

    #[tokio::test]
    async fn browse_only_reads_posts_and_unseen_comments_without_download_records() -> Result<()> {
        let root = tempfile::tempdir()?;
        let remote = Arc::new(Stub::default());
        let app = App::new(root.path().into(), remote.clone())?;
        app.db.write("111", |tx| {
            Entry::create(tx, "post1", post())?;
            // Either record would fail deserialization if the viewer queried it.
            tx.put("queue", "1", &false)?;
            tx.put("local", "2", &false)
        })?;
        let step = json!({"action":"syncPost","id":"post1","browseOnly":true});
        remote.push(post());
        remote.push(comments(vec![], None));
        call(&app, step.clone()).await?;
        remote.push(post());
        remote.push(comments(vec![media("2")], Some("next")));
        let updated = call(&app, step).await?;
        let detail = call(
            &app,
            json!({"action":"libraryPost","id":"post1","browseOnly":true}),
        )
        .await?;
        assert_eq!(detail, updated);
        assert_eq!(detail["media"][0]["unseen"], false);
        assert_eq!(detail["media"][1]["unseen"], true);
        assert_eq!(detail["cursor"], "next");
        for file in detail["media"].as_array().unwrap() {
            for key in ["local", "path", "taskId"] {
                assert!(file.get(key).is_none());
            }
        }
        for filter in ["all", "new", "missing"] {
            let page = call(
                &app,
                json!({"action":"library","browseOnly":true,"filter":filter}),
            )
            .await?;
            assert_eq!(page["total"], 1);
            let item = &page["items"][0];
            assert_eq!(item["files"], 2);
            assert_eq!(item["unseen"], 1);
            assert!(item.get("saved").is_none());
        }
        Ok(())
    }

    #[tokio::test]
    async fn reconcile_lost_import_response_only_reads_local_receipts() -> Result<()> {
        let root = tempfile::tempdir()?;
        let remote = Arc::new(Stub::default());
        let app = App::new(root.path().into(), remote.clone())?;
        remote.push(post());
        call(&app, json!({"action":"import","posts":[post()]})).await?;
        let request = json!({"action":"library","checkImported":["not-imported","post1"]});
        let result = call(&app, request.clone()).await?;
        assert_eq!(result, json!({"imported":["post1"]}));
        assert_eq!(call(&app, request).await?, result);
        assert!(
            call(&app, json!({"action":"library","checkImported":[1]}))
                .await
                .is_err()
        );
        Ok(())
    }

    #[tokio::test]
    async fn only_complete_same_thread_walk_can_prune_and_unseen_is_idempotent() -> Result<()> {
        let root = tempfile::tempdir()?;
        let remote = Arc::new(Stub::default());
        let app = App::new(root.path().into(), remote.clone())?;
        app.db
            .write("111", |tx| Entry::create(tx, "post1", post()))?;
        let step = json!({"action":"syncPost","id":"post1"});
        remote.push(post());
        remote.push(comments(vec![media("2"), media("3")], Some("page1")));
        let p = call(&app, step.clone()).await?;
        assert_eq!(p["files"], 3);
        assert_eq!(p["done"], false);
        remote.push(comments(vec![], None));
        let p = call(&app, step.clone()).await?;
        assert_eq!(p["unseen"], 0);
        assert_eq!(p["done"], true);

        remote.push(post());
        remote.push(json!({"done":true,"items":[],"hasDiscussion":false}));
        assert!(call(&app, step.clone()).await.is_err());
        remote.push(post());
        remote.push(comments(vec![media("3"), media("4")], Some("again")));
        let p = call(&app, step.clone()).await?;
        assert_eq!(p["files"], 4);
        assert_eq!(p["unseen"], 1);
        let mut swapped = comments(vec![], None);
        swapped["threadId"] = json!("10");
        remote.push(swapped);
        assert!(call(&app, step.clone()).await.is_err());
        remote.push(comments(vec![], Some("again")));
        assert!(call(&app, step.clone()).await.is_err());
        let p = call(&app, json!({"action":"libraryPost","id":"post1"})).await?;
        assert_eq!(p["files"], 4);
        assert_eq!(p["cursor"], "again");

        remote.push(comments(vec![], None));
        let p = call(&app, step.clone()).await?;
        assert_eq!(p["files"], 3);
        assert_eq!(p["unseen"], 1);
        call(&app, json!({"action":"seen","id":"post1"})).await?;
        remote.push(post());
        remote.push(comments(vec![media("3"), media("4")], Some("page1")));
        assert_eq!(call(&app, step).await?["unseen"], 0);
        Ok(())
    }

    #[tokio::test]
    async fn verify_flags_changed_bytes_and_forget_preserves_local_receipts() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("image.png");
        fs::write(&path, b"aaaa")?;
        let app = App::new(root.path().into(), Arc::new(Stub::default()))?;
        let receipt = Receipt {
            id: "1".into(),
            path: path.display().to_string(),
            size: 4,
            hash: digest(b"aaaa"),
            identity: "source1:4".into(),
        };
        app.db.write("111", |tx| {
            Entry::create(tx, "post1", post())?;
            tx.put("local", "1", &receipt)
        })?;
        let verify = json!({"action":"verify","id":"1"});
        let detail = json!({"action":"libraryPost","id":"post1"});
        assert_eq!(call(&app, verify.clone()).await?["valid"], true);
        assert_eq!(call(&app, detail.clone()).await?["saved"], 1);
        fs::write(&path, b"bbbb")?;
        assert_eq!(call(&app, verify.clone()).await?["valid"], false);
        assert_eq!(
            call(&app, detail.clone()).await?["media"][0]["local"],
            "invalid"
        );
        fs::remove_file(&path)?;
        assert_eq!(
            call(&app, json!({"action":"library","filter":"missing"})).await?["total"],
            1
        );
        fs::write(&path, b"aaaa")?;
        assert_eq!(call(&app, verify).await?["valid"], true);
        call(&app, json!({"action":"forget","id":"post1"})).await?;
        assert!(call(&app, detail).await.is_err());
        app.db.read("111", |tx| {
            assert!(tx.list::<V>("post-files-post1")?.is_empty());
            assert_eq!(tx.need::<Receipt>("local", "1")?.hash, receipt.hash);
            Ok(())
        })?;
        assert_eq!(fs::read(path)?, b"aaaa");
        Ok(())
    }

    #[test]
    fn scan_draft_honors_pause_all_and_rejects_private_fields() -> Result<()> {
        let root = tempfile::tempdir()?;
        let db = Store::open(root.path())?;
        let id = uid();
        let mut v = json!({"id":id,"state":"ready","kind":"import","title":"书房","snapshot":{"read":{
            "posts":[post()],"source":"https://t.me/books/3?single","selected":[],"done":false},"imported":[]}});
        db.write("111", |tx| {
            assert_eq!(save_scan(tx, &v)?["paused"], false);
            let mut previous: V = tx.need("scan", &id)?;
            previous["pauseAll"] = json!(true);
            tx.put("scan", &id, &previous)?;
            assert_eq!(save_scan(tx, &v)?["paused"], true);
            assert_eq!(tx.need::<V>("scan", &id)?["state"], "paused");
            v["resume"] = json!(true);
            assert_eq!(save_scan(tx, &v)?["paused"], false);
            v["snapshot"]["read"]["source"] = json!("https://t.me/reader_bot?start=fake");
            assert!(save_scan(tx, &v).is_err());
            for invite in [
                "https://t.me/+demo_token",
                "https://t.me/joinchat/demo_token",
            ] {
                v["snapshot"]["read"]["source"] = json!(invite);
                assert!(save_scan(tx, &v).is_err());
            }
            v["snapshot"]["read"]["source"] = json!("-1");
            v["snapshot"]["read"]["entry"] = json!("bot-entry");
            assert!(save_scan(tx, &v).is_err());
            Ok(())
        })
    }

    #[tokio::test]
    async fn photo_viewer_cache_does_not_replace_existing_grid_previews() -> Result<()> {
        let root = tempfile::tempdir()?;
        let remote = Arc::new(Stub::default());
        let app = App::new(root.path().into(), remote.clone())?;
        let photo = media("2");
        let small = "data:image/jpeg;base64,/9j/AA==";
        let large = "data:image/jpeg;base64,/9j/AAAA";
        Cache::default().save(root.path(), &thumb_key("111", &photo), small, 4096)?;
        remote.push(json!({"dataUrl":large}));
        for (expanded, expected) in [(false, small), (true, large), (false, small), (true, large)] {
            let req = json!({"action":"thumbnail","large":expanded,"media":photo});
            assert_eq!(call(&app, req).await?["dataUrl"], expected);
        }
        Ok(())
    }

    #[test]
    fn cache_is_account_scoped_bounded_and_never_clears_unrelated_files() -> Result<()> {
        let root = tempfile::tempdir()?;
        let root = root.path();
        let dir = cache_dir(root)?;
        let other = dir.join(format!("{}.thumb", digest(b"user-file")));
        fs::write(&other, b"other file")?;
        let mut c = Cache::default();
        let a = thumb_key("111", &media("2"));
        let b = thumb_key("222", &media("2"));
        assert_ne!(a, b);
        let url = "data:image/jpeg;base64,/9j/AA==";
        let cap = (HEADER.len() + url.len()) as u64;
        c.save(root, &a, url, cap)?;
        assert_eq!(cached(root, &a).as_deref(), Some(url));
        assert!(cached(root, &b).is_none());
        c.save(root, &b, url, cap)?;
        assert!(cached(root, &a).is_none());
        assert_eq!(c.trim(root, None)?, cap);
        assert_eq!(c.trim(root, Some(0))?, 0);
        assert!(cached(root, &b).is_none());
        assert_eq!(fs::read(other)?, b"other file");
        Ok(())
    }
}
