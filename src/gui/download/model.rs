use crate::app::{list, next_cursor, required, text};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value as V, json};
use std::collections::{HashMap, HashSet};

pub(super) fn rows(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Source {
    #[default]
    Post,
    Channel,
    Bot,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Form {
    pub kind: Source,
    pub source: String,
    pub range: String,
    pub from: String,
    pub to: String,
    pub filter: String,
    pub main: Vec<String>,
    pub comments: Vec<String>,
    pub dir: String,
    pub dup: String,
}

impl Default for Form {
    fn default() -> Self {
        let all: Vec<_> = ["video", "photo", "audio", "document", "other"]
            .into_iter()
            .map(str::to_string)
            .collect();
        Self {
            kind: Source::Post,
            source: String::new(),
            range: "month".into(),
            from: String::new(),
            to: String::new(),
            filter: String::new(),
            main: all.clone(),
            comments: all,
            dir: String::new(),
            dup: "skip".into(),
        }
    }
}

fn day(epoch: i64) -> Option<NaiveDate> {
    (epoch > 0)
        .then_some(epoch)
        .and_then(|s| DateTime::from_timestamp(s.checked_add(28800)?, 0))
        .map(|dt| dt.date_naive())
}

impl Form {
    pub fn normalise(&mut self) {
        self.source = self.source.trim().to_owned();
        if self.source.starts_with("t.me/") || self.source.starts_with("telegram.me/") {
            self.source.insert_str(0, "https://");
        }
        // A post link must never expand to the entire channel.
        if self.kind == Source::Channel
            && let Ok(url) = url::Url::parse(&self.source)
            && matches!(url.host_str(), Some("t.me" | "telegram.me"))
            && let Some((_, id)) = url.path().trim_matches('/').rsplit_once('/')
            && id.parse::<u64>().is_ok()
        {
            self.kind = Source::Post;
        }
    }

    pub fn bounds(&self) -> Result<Bounds> {
        ensure!(!self.source.trim().is_empty(), "请先填写下载来源。");
        ensure!(
            !self.comments.is_empty() || (self.kind != Source::Bot && !self.main.is_empty()),
            "请至少选择一种媒体。"
        );
        if self.kind != Source::Channel || self.range == "all" {
            return Ok(Bounds::default());
        }
        if self.range == "month" {
            return Ok(Bounds {
                from: day(Utc::now().timestamp()).map(|d| d - TimeDelta::days(29)),
                to: None,
            });
        }
        ensure!(self.range == "new", "读取范围无效，请重新选择。");
        let parse = |s: &str| {
            (!s.trim().is_empty())
                .then(|| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d"))
                .transpose()
                .context("日期请使用年-月-日，例如 2026-01-31。")
        };
        let (from, to) = (parse(&self.from)?, parse(&self.to)?);
        ensure!(from.is_some() || to.is_some(), "请至少填写一个日期。");
        if let (Some(a), Some(b)) = (from, to) {
            ensure!(a <= b, "开始日期不能晚于结束日期。");
        }
        Ok(Bounds { from, to })
    }
}

#[derive(Default)]
pub(super) struct Bounds {
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
}

impl Bounds {
    fn older(&self, p: &V) -> bool {
        self.from
            .zip(day(p["date"].as_i64().unwrap_or_default()))
            .is_some_and(|(from, d)| d < from)
    }
    pub fn accepts(&self, p: &V, filter: &str) -> bool {
        if self.from.is_some() || self.to.is_some() {
            let Some(d) = day(p["date"].as_i64().unwrap_or_default()) else {
                return false;
            };
            if self.from.is_some_and(|f| d < f) || self.to.is_some_and(|t| d > t) {
                return false;
            }
        }
        crate::rules::matches_filter(text(p, "text"), filter)
    }
}

// Retain the prior desktop snapshot layout. Only channel scans are persisted.
#[derive(Default, Serialize, Deserialize)]
pub(super) struct History {
    pub channel: V,
    pub source: String,
    pub posts: Vec<V>,
    pub selected: HashSet<String>,
    pub cursor: Option<String>,
    pub done: bool,
}

impl History {
    pub fn append(&mut self, page: &mut V, bounds: &Bounds) -> Result<()> {
        let expected = required(&self.channel, "id")?;
        ensure!(
            text(&page["channel"], "id") == expected
                && list(page)?
                    .iter()
                    .all(|p| text(p, "chatId") == expected && !text(p, "id").is_empty()),
            "频道身份已改变，请重新选择来源。"
        );
        let cursor = next_cursor(page, self.cursor.as_deref().unwrap_or_default())?;
        self.done = cursor.is_empty() || list(page)?.iter().any(|p| bounds.older(p));
        self.cursor = (!self.done).then_some(cursor);
        self.channel = page["channel"].take();
        let mut known: HashSet<_> = self
            .posts
            .iter()
            .map(|p| text(p, "id").to_owned())
            .collect();
        for item in page["items"].as_array_mut().unwrap().drain(..) {
            if known.insert(text(&item, "id").to_owned()) {
                self.posts.push(item)
            }
        }
        Ok(())
    }
    pub fn single(p: V) -> Self {
        Self {
            channel: json!({"id":p["chatId"],"title":p["channelTitle"]}),
            selected: HashSet::from([text(&p, "id").to_owned()]),
            posts: vec![p],
            done: true,
            ..Self::default()
        }
    }
    pub fn wanted(&self) -> impl Iterator<Item = &V> {
        self.posts
            .iter()
            .filter(|p| self.selected.contains(text(p, "id")))
    }
    pub fn next_wanted(&self, start: usize) -> Option<usize> {
        self.posts
            .iter()
            .enumerate()
            .skip(start)
            .find(|(_, p)| self.selected.contains(text(p, "id")))
            .map(|(i, _)| i)
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Progress {
    pub cursor: Option<String>,
    pub done: bool,
    pub pages: usize,
    pub comments: Vec<V>,
    pub thread: Option<String>,
    pub tail: Option<String>,
}
impl Progress {
    pub fn append(&mut self, mut response: V, kinds: &[String]) -> Result<()> {
        let cursor = next_cursor(&response, self.cursor.as_deref().unwrap_or_default())?;
        let thread = if response["hasDiscussion"] == true {
            format!(
                "{}:{}",
                required(&response, "threadChatId")?,
                required(&response, "threadId")?
            )
        } else {
            String::new()
        };
        if let Some(old) = &self.thread
            && !old.is_empty()
        {
            ensure!(*old == thread, "评论讨论串已改变。请重新预览主帖。");
        }
        let tail = response["tailMessageId"].as_str().map(str::to_owned);
        if let (Some(old), Some(new)) = (&self.tail, &tail) {
            ensure!(
                new.parse::<i64>()? < old.parse::<i64>()?,
                "评论读取范围没有前进，已保留原位置。"
            );
        }
        let mut seen: HashSet<_> = self
            .comments
            .iter()
            .map(|m| text(m, "id").to_owned())
            .collect();
        let items = response["items"]
            .as_array_mut()
            .context("评论清单不完整。")?;
        self.comments.extend(
            items
                .drain(..)
                .filter(|m| allowed(m, kinds) && seen.insert(text(m, "id").to_owned())),
        );
        self.done = cursor.is_empty();
        self.cursor = (!self.done).then_some(cursor);
        self.thread = Some(thread);
        if tail.is_some() {
            self.tail = tail;
        }
        self.pages += 1;
        Ok(())
    }
    pub fn covers(&self, old: &Self) -> bool {
        if self.done {
            return true;
        }
        if old.done {
            return false;
        }
        if let (Some(new), Some(prev)) = (&self.tail, &old.tail)
            && let (Ok(n), Ok(p)) = (new.parse::<i64>(), prev.parse::<i64>())
        {
            return n <= p;
        }
        self.pages >= old.pages
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Prepared {
    pub positions: HashMap<String, Progress>,
    pub selected: HashSet<String>,
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Scan {
    pub form: Form,
    pub read: History,
    #[serde(default)]
    pub prepared: Prepared,
}

pub(super) fn allowed(m: &V, kinds: &[String]) -> bool {
    kinds.iter().any(|k| k == text(m, "kind"))
}

pub(super) fn same_file(a: &V, b: &V) -> bool {
    !text(a, "uniqueId").is_empty()
        && [
            "id",
            "uniqueId",
            "chatId",
            "messageId",
            "kind",
            "zone",
            "size",
        ]
        .into_iter()
        .all(|key| a[key] == b[key])
}

impl Scan {
    pub fn next_reply(&self, start: usize) -> Option<usize> {
        if self.form.comments.is_empty() {
            return None;
        }
        self.read
            .posts
            .iter()
            .enumerate()
            .skip(start)
            .find(|(_, p)| {
                let key = text(p, "id");
                self.read.selected.contains(key)
                    && !self.prepared.positions.get(key).is_some_and(|s| s.done)
            })
            .map(|(i, _)| i)
    }

    pub fn media<'a>(&'a self, bot: &'a [V]) -> Vec<&'a V> {
        if self.form.kind == Source::Bot {
            return bot
                .iter()
                .filter(|m| allowed(m, &self.form.comments))
                .collect();
        }
        let mut ids = HashSet::new();
        let mut files = Vec::new();
        for p in self.read.wanted() {
            let main = rows(&p["main"])
                .iter()
                .filter(|m| allowed(m, &self.form.main));
            let comments = self
                .prepared
                .positions
                .get(text(p, "id"))
                .into_iter()
                .flat_map(|v| v.comments.iter())
                .filter(|m| allowed(m, &self.form.comments));
            files.extend(main.chain(comments).filter(|m| ids.insert(text(m, "id"))));
        }
        files
    }
    pub fn retain_selection(&mut self) {
        let keys = &self.read.selected;
        self.prepared.positions.retain(|id, _| keys.contains(id));
        let mut marked = std::mem::take(&mut self.prepared.selected);
        let files = self.media(&[]);
        let known: HashSet<_> = files.iter().map(|m| text(m, "id")).collect();
        marked.retain(|k| known.contains(k.as_str()));
        self.prepared.selected = marked;
    }

    // Re-check each previously selected post and the comment range that was
    // actually viewed. Keep checkmarks only for unchanged file identities.
    pub fn replace_verified(&mut self, index: usize, fresh: V, replies: Progress) {
        let old = std::mem::replace(&mut self.read.posts[index], fresh);
        let key = text(&old, "id");
        let Some(prev) = self.prepared.positions.get(key) else {
            return;
        };
        let mut checked = HashMap::new();
        for m in rows(&old["main"]).iter().chain(&prev.comments) {
            if self.prepared.selected.remove(text(m, "id")) {
                checked.insert(text(m, "id"), m);
            }
        }
        if !self.read.selected.contains(key) {
            self.prepared.positions.remove(key);
            return;
        }
        for m in rows(&self.read.posts[index]["main"])
            .iter()
            .chain(&replies.comments)
        {
            if checked
                .get(text(m, "id"))
                .is_some_and(|before| same_file(before, m))
            {
                self.prepared.selected.insert(text(m, "id").to_owned());
            }
        }
        self.prepared.positions.insert(key.to_owned(), replies);
    }
}
