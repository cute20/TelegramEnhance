use crate::{
    app::*,
    store::Tx,
    tasks::{self, Batch, Task},
};
use anyhow::{Context, Result, bail, ensure};
use chrono::NaiveTime;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

#[cfg(test)]
mod tests;

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct Rule {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub source: String,
    pub main: Vec<String>,
    pub comments: Vec<String>,
    pub range: String,
    pub dir: String,
    pub dup: String,
    pub filter: String,
    pub start: String,
    pub end: String,
    pub enabled: bool,
    pub revision: u64,
    pub chat_id: String,
    pub channel_title: String,
    pub next_at: i64,
    pub last_at: i64,
    pub issue: String,
    pub archived: bool,
    pub checked: usize,
    // A separate scan epoch permits editing the label, directory or hours without discarding cursors.
    pub initial_thread: String,
    pub backfill: String,
    pub future_only: bool,
    pub epoch: u64,
    pub initialized: bool,
    pub boundary: i64,
    pub since: i64,
    pub post_id: String,
    pub post_key: String,
    // A future-only edit can retain old discussion cursors. Newly selected
    // types have no cursor of their own, so also record their activation time.
    pub retained_through: i64,
    pub added_after: BTreeMap<String, i64>,
    pub cursor: String,
    pub head: i64,
    pub history_due: i64,
    pub turn: u64,
    pub retries: u32,
    pub rate_until: i64,
    pub check_pending: bool,
    pub last_check: Option<CheckReport>,
}
// The monitor advances one page at a time. Preserve the page requested by the
// user independently of the automatic reads that follow it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CheckReport {
    at: i64,
    scope: String,
    posts: usize,
    comments: Option<u64>,
    new_files: usize,
    more: bool,
    issue: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
struct Review {
    post: Value,
    cursor: String,
    next_at: i64,
    reason: String,
    head: i64,
    boundary: i64,
    thread: String,
    initial: bool,
    #[serde(default)]
    failures: u32,
    #[serde(default)]
    manual: bool,
}
fn message_id(v: &Value) -> i64 {
    v.as_str()
        .and_then(|s| s.parse().ok())
        .or_else(|| v.as_i64())
        .unwrap_or_default()
}
fn minute(s: &str) -> Result<i64> {
    use chrono::Timelike;
    let t = NaiveTime::parse_from_str(s, "%H:%M").context("执行时段格式应为 HH:mm")?;
    Ok(t.num_seconds_from_midnight() as i64)
}
fn filter_terms(filter: &str) -> BTreeSet<String> {
    filter.split_whitespace().map(str::to_lowercase).collect()
}
pub(crate) fn matches_filter(body: &str, filter: &str) -> bool {
    if filter.is_empty() {
        return true;
    }
    let body = body.to_lowercase();
    let tags = filter.contains('#').then(|| crate::library::tags(&body));
    filter.split_whitespace().all(|term| {
        let term = term.to_lowercase();
        if term.starts_with('#') {
            tags.as_ref().is_some_and(|t| t.contains(&term))
        } else {
            body.contains(&term)
        }
    })
}
fn directory_key(dir: &str) -> String {
    #[cfg(windows)]
    {
        dir.replace('/', "\\").trim_end_matches('\\').to_lowercase()
    }
    #[cfg(not(windows))]
    {
        std::path::Path::new(dir)
            .components()
            .collect::<std::path::PathBuf>()
            .to_string_lossy()
            .into_owned()
    }
}
impl Rule {
    fn report(&mut self, mut report: CheckReport) {
        if self.check_pending {
            self.check_pending = false;
            report.at = now();
            self.last_check = Some(report);
        }
    }
    fn normalize_filters(&mut self) {
        self.filter = if self.kind == "post" {
            String::new()
        } else {
            self.filter.trim().into()
        };
        for kinds in [&mut self.main, &mut self.comments] {
            kinds.sort();
            kinds.dedup();
        }
    }
    fn bind_channel(&mut self, chat: &str, title: &str) -> Result<()> {
        ensure!(
            self.chat_id.is_empty() || self.chat_id == chat,
            "频道身份已改变，请核对原来源"
        );
        self.chat_id = chat.to_owned();
        self.channel_title = title.to_owned();
        Ok(())
    }
    fn bind_post(&mut self, post: &Value) -> Result<()> {
        let mid = required(post, "messageId")?;
        let key = required(post, "id")?;
        ensure!(
            (self.post_id.is_empty() || self.post_id == mid)
                && (self.post_key.is_empty() || self.post_key == key),
            "主帖或相册身份已改变，请核对原来源"
        );
        self.bind_channel(required(post, "chatId")?, text(post, "channelTitle"))?;
        self.post_id = mid.to_owned();
        self.post_key = key.to_owned();
        Ok(())
    }
    fn validate(&self) -> Result<()> {
        ensure!(
            matches!(self.kind.as_str(), "post" | "channel")
                && matches!(self.range.as_str(), "all" | "month" | "new"),
            "来源或起始范围无效"
        );
        ensure!(
            !self.source.is_empty() && self.name.chars().count() <= 80,
            "请填写有效来源，名称最多 80 个字符"
        );
        ensure!(matches!(self.dup.as_str(), "keep" | "skip"), "重复策略无效");
        ensure!(
            !self.main.is_empty() || !self.comments.is_empty(),
            "请至少选择一种媒体"
        );
        for k in self.main.iter().chain(&self.comments) {
            ensure!(
                matches!(
                    k.as_str(),
                    "photo" | "video" | "audio" | "document" | "other"
                ),
                "媒体类型无效"
            )
        }
        if self.kind == "post" {
            ensure!(
                self.range == "all" || self.range == "new" && self.main.is_empty(),
                "仅跟踪新增评论时不能下载已有附件"
            )
        }
        if !self.start.is_empty() || !self.end.is_empty() {
            ensure!(
                minute(&self.start)? != minute(&self.end)?,
                "开始与结束时间不能相同"
            )
        }
        folder(&self.dir)?;
        Ok(())
    }
    fn reviews(&self) -> String {
        format!("reviews-{}-{}", self.id, self.epoch)
    }
    fn review_index(&self) -> String {
        format!("due-{}-{}", self.id, self.epoch)
    }
    fn pending(&self) -> String {
        format!("pending-{}-{}", self.id, self.epoch)
    }
    fn blocked(&self) -> String {
        format!("blocked-{}-{}", self.id, self.epoch)
    }
    // An inaccessible discussion is one subscription-level notification, not a
    // reason to stop scanning unrelated posts. Keep it across successful scans.
    fn review_issue(&mut self, tx: &Tx) -> Result<()> {
        let blocked = tx.list::<String>(&self.blocked())?;
        self.issue = if let Some(key) = blocked.first() {
            let row: Review = tx.need(&self.reviews(), key)?;
            format!("{} 条主帖需要核对。{}", blocked.len(), row.reason)
        } else {
            String::new()
        };
        Ok(())
    }
    // Keep an ordered queue of lightweight post IDs. Looking for the next
    // review should not require decoding every historical post and attachment.
    fn put_review(&self, tx: &mut Tx, key: &str, row: &Review) -> Result<()> {
        let queue = self.review_index();
        if let Some(old) = tx.get::<Review>(&self.reviews(), key)? {
            tx.del(&queue, &format!("{:020}-{key}", old.next_at))?;
        }
        tx.put(&queue, &format!("{:020}-{key}", row.next_at), key)?;
        if row.reason.is_empty() {
            tx.del(&self.pending(), key)?;
        } else {
            tx.put(&self.pending(), key, &true)?;
        }
        if row.manual {
            tx.put(&self.blocked(), key, key)?;
        } else {
            tx.del(&self.blocked(), key)?;
        }
        tx.put(&self.reviews(), key, row)
    }
    pub fn allowed(&self, at: i64) -> bool {
        self.enabled && self.open_at(at) == at
    }
    fn open_at(&self, at: i64) -> i64 {
        if self.start.is_empty() {
            return at;
        }
        let (start, end) = (minute(&self.start).unwrap(), minute(&self.end).unwrap());
        let second = (at + 28800).rem_euclid(86400);
        let pass = if start < end {
            (start..end).contains(&second)
        } else {
            second >= start || second < end
        };
        if pass {
            at
        } else {
            at + (start - second).rem_euclid(86400)
        }
    }
    pub(crate) fn same_filter(&self, r: &Self) -> bool {
        self.range == r.range
            && self.main == r.main
            && self.comments == r.comments
            && filter_terms(&self.filter) == filter_terms(&r.filter)
    }
    fn overlaps(&self, other: &Self) -> bool {
        self.id != other.id
            && !other.archived
            && self.chat_id == other.chat_id
            && (self.kind == "channel" || other.kind == "channel" || self.post_id == other.post_id)
            && (self.main.iter().any(|k| other.main.contains(k))
                || self.comments.iter().any(|k| other.comments.contains(k)))
    }
    fn duplicate_of(&self, other: &Self) -> bool {
        self.overlaps(other)
            && self.kind == other.kind
            && self.post_id == other.post_id
            && self.same_filter(other)
            && directory_key(&self.dir) == directory_key(&other.dir)
            && self.dup == other.dup
    }
    fn ensure_unique(&self, others: &[Self]) -> Result<()> {
        if let Some(other) = others.iter().find(|r| self.duplicate_of(r)) {
            bail!(
                "订阅「{}」已使用相同来源和下载条件，请查看已有订阅",
                other.name
            );
        }
        Ok(())
    }
    fn accept_post(&self, p: &Value) -> bool {
        if self.kind == "post" {
            return true;
        }
        let published = p["date"].as_i64().unwrap_or(0);
        (self.since == 0 || published >= self.since)
            && matches_filter(text(p, "text"), &self.filter)
    }
    fn view(&self, tx: &Tx, all: &[Task], busy: bool) -> Result<Value> {
        let mut v = json!(self);
        let jobs = all
            .iter()
            .filter(|t| t.rule_id.as_ref() == Some(&self.id))
            .collect::<Vec<_>>();
        let pending = tx.list::<bool>(&self.pending())?.len();
        let blocked = tx.list::<String>(&self.blocked())?.len();
        let mut saved = 0;
        let mut skipped = 0;
        let mut bytes = 0;
        for t in &jobs {
            saved += t.saved;
            skipped += t.skipped;
            bytes += t.saved_bytes
        }
        let fail = jobs.iter().find(|t| !t.manual && t.state == "attention");
        let state = if self.archived {
            "archived"
        } else if !self.enabled {
            "paused"
        } else if !self.issue.is_empty() || fail.is_some() {
            "attention"
        } else if !self.allowed(now()) {
            "scheduled"
        } else if jobs
            .iter()
            .any(|t| !t.manual && matches!(t.state.as_str(), "running" | "verifying" | "queued"))
        {
            "downloading"
        } else if busy {
            "scanning"
        } else {
            "watching"
        };
        v["state"] = json!(state);
        v["sourceIssue"] = json!(!self.issue.is_empty());
        if self.issue.is_empty()
            && let Some(t) = fail
        {
            v["issue"] = json!(t.issue)
        }
        v["saved"] = json!(saved);
        v["skipped"] = json!(skipped);
        v["bytes"] = json!(bytes);
        v["review"] = json!(pending.saturating_sub(blocked));
        v["blockedCount"] = json!(blocked);
        v["busy"] = json!(busy);
        v["heldCount"] = json!(
            jobs.iter()
                .filter(|t| !t.manual && t.state != "completed")
                .count()
        );
        if self.kind == "post"
            && self.post_key.is_empty()
            && let Some(previous) = tx.take::<Review>(&self.reviews(), 1)?.first()
        {
            v["postKey"] = previous.post["id"].clone();
        }
        v["latest"] = json!(jobs.into_iter().max_by_key(|t| t.created));
        v["nextAt"] = json!(if !self.enabled {
            0
        } else {
            self.open_at(self.next_at.max(self.rate_until).max(now()))
        });
        v["rateLimited"] = json!(self.rate_until > now());
        for k in [
            "cursor",
            "head",
            "turn",
            "initialized",
            "historyDue",
            "initialThread",
            "retainedThrough",
            "addedAfter",
            "backfill",
            "epoch",
            "boundary",
            "retries",
        ] {
            v.as_object_mut().unwrap().remove(k);
        }
        Ok(v)
    }
    pub(crate) fn hold(&self, tx: &mut Tx) -> Result<()> {
        for t in tx.list::<Task>("task")? {
            if t.rule_id.as_ref() != Some(&self.id) || t.manual || t.state == "completed" {
                continue;
            }
            let mut b: Batch = tx.need("batch", &t.id)?;
            b.task.rule_held = !self.enabled;
            b.save(tx)?;
        }
        Ok(())
    }
}
impl App {
    fn present(&self, s: &Session, id: &str) -> Result<Value> {
        self.db.read(&s.0, |tx| {
            let r: Rule = tx.need("rule", id)?;
            let busy = self.reviews.lock().unwrap().contains(id);
            r.view(tx, &tx.list("task")?, busy)
        })
    }
    // Preview a possible overlap without moving any cursor or claiming media.
    // Exact duplicates are checked again inside the save/restore transaction.
    async fn rule_conflicts(&self, s: &Session, value: &Value) -> Result<Value> {
        let mut candidate: Rule =
            serde_json::from_value(value.clone()).context("无法读取订阅参数")?;
        let others = self.db.read(&s.0, |tx| tx.list::<Rule>("rule"))?;
        if !others.iter().any(|o| !o.archived && o.id != candidate.id) {
            return Ok(json!({"exact":null,"overlaps":[]}));
        }
        candidate.normalize_filters();
        if !candidate.id.is_empty() {
            let existing = others
                .iter()
                .find(|o| o.id == candidate.id)
                .context("原订阅已变更，请刷新")?;
            candidate.chat_id.clone_from(&existing.chat_id);
            candidate.post_id.clone_from(&existing.post_id);
        } else {
            candidate.chat_id.clear();
            candidate.post_id.clear();
            candidate.post_key.clear();
            candidate.source = candidate.source.trim().to_owned();
            self.resolve_rule(s, &mut candidate).await?;
        }
        let item = |r: &Rule| json!({"id":r.id,"name":r.name,"dup":r.dup});
        let exact = others.iter().find(|o| candidate.duplicate_of(o)).map(item);
        let overlaps: Vec<_> = others
            .iter()
            .filter(|o| candidate.overlaps(o))
            .map(item)
            .collect();
        Ok(json!({"exact":exact,"overlaps":overlaps}))
    }
    async fn resolve_rule(&self, s: &Session, r: &mut Rule) -> Result<()> {
        if r.kind == "channel" {
            let channel = self
                .read(s, json!({"action":"resolve","source":r.source}))
                .await?;
            r.bind_channel(required(&channel, "id")?, text(&channel, "title"))
        } else {
            let post = self
                .read(s, json!({"action":"post","source":r.source}))
                .await?;
            r.bind_post(&post)
        }
    }
    pub async fn rule_api(&self, s: &Session, v: &Value) -> Result<Value> {
        match text(v, "action") {
            "rules" if v["candidate"].is_object() => {
                return self.rule_conflicts(s, &v["candidate"]).await;
            }
            "rules" => {
                return self.db.read(&s.0, |tx| {
                    let mut result = Vec::new();
                    // The task page needs only actionable source problems. Its
                    // polling must not load or sum years of completed batches.
                    let issues_only = v["issuesOnly"] == true;
                    let tasks = if issues_only {
                        Vec::new()
                    } else {
                        tx.list::<Task>("task")?
                    };
                    for r in tx.list::<Rule>("rule")? {
                        if issues_only {
                            if r.enabled && !r.archived && !r.issue.is_empty() {
                                result.push(json!({
                                    "id":r.id,"name":r.name,"source":r.source,
                                    "channelTitle":r.channel_title,"lastAt":r.last_at,
                                    "state":"attention","sourceIssue":true,"issue":r.issue
                                }));
                            }
                            continue;
                        }
                        if r.archived != (v["archived"] == true) {
                            continue;
                        }
                        let busy = self.reviews.lock().unwrap().contains(&r.id);
                        result.push(r.view(tx, &tasks, busy)?)
                    }
                    result.sort_by_key(|r| std::cmp::Reverse(r["lastAt"].as_i64().unwrap_or(0)));
                    Ok(json!({"items":result}))
                });
            }
            "reviews" => {
                return self.db.read(&s.0, |tx| {
                    let rule: Rule = tx.need("rule", required(v, "id")?)?;
                    let items = tx
                        .list::<Review>(&rule.reviews())?
                        .into_iter()
                        .filter(|r| !r.reason.is_empty())
                        .map(|r| {
                            json!({
                                "messageId":r.post["messageId"],"title":r.post["title"],
                                "reason":r.reason,"nextAt":r.next_at,"manual":r.manual
                            })
                        })
                        .collect::<Vec<_>>();
                    Ok(json!({"items":items}))
                });
            }
            "saveRule" => return self.save_rule(s, v).await,
            _ => {}
        }
        let id = required(v, "id")?;
        let mut r: Rule = self.db.read(&s.0, |tx| tx.need("rule", id))?;
        ensure!(v["revision"] == r.revision, "订阅已修改，请刷新");
        let op = required(v, "op")?;
        match op {
            "pause" => r.enabled = false,
            "enable" => {
                ensure!(!r.archived, "请先恢复归档");
                r.enabled = true;
                if !r.initialized {
                    ensure!(
                        r.rate_until <= now(),
                        "Telegram 要求稍后重试，请等待限流结束"
                    );
                    self.initialize(s, &mut r, false).await?;
                }
            }
            "restore" => {
                ensure!(r.archived, "这条订阅未归档");
                r.archived = false;
                r.enabled = false
            }
            "archive" => {
                ensure!(!r.enabled, "请先暂停订阅");
                r.archived = true
            }
            "check" => {
                ensure!(
                    r.rate_until <= now(),
                    "Telegram 要求稍后重试，请等待限流结束"
                );
                ensure!(
                    r.allowed(now())
                        && !r.check_pending
                        && !self.reviews.lock().unwrap().contains(id),
                    "订阅已暂停、不在执行时段或正在读取"
                );
            }
            _ => bail!("订阅操作无效"),
        }
        self.write(s, |tx| {
            let mut current: Rule = tx.need("rule", id)?;
            ensure!(current.revision == r.revision, "订阅已更改，请核对");
            if op == "restore" {
                current.ensure_unique(&tx.list("rule")?)?;
            }
            if op == "check" {
                ensure!(
                    current.rate_until <= now(),
                    "Telegram 要求稍后重试，请等待限流结束"
                );
            }
            if r.initialized && !current.initialized {
                current = r.clone()
            }
            current.enabled = r.enabled;
            current.archived = r.archived;
            current.revision += 1;
            current.check_pending = op == "check";
            current.next_at = now().max(current.rate_until);
            current.history_due = 0;
            if op == "check" || op == "enable" {
                // Explicit recheck bypasses the long per-post cooldown.
                for key in tx.list::<String>(&current.blocked())? {
                    let mut row: Review = tx.need(&current.reviews(), &key)?;
                    row.next_at = now();
                    current.put_review(tx, &key, &row)?;
                }
                current.review_issue(tx)?;
            }
            current.retries = 0;
            if op != "check" {
                current.hold(tx)?;
            }
            tx.put("rule", id, &current)
        })?;
        self.present(s, id)
    }
    async fn save_rule(&self, s: &Session, v: &Value) -> Result<Value> {
        let op = tasks::operation(v)?;
        if let Some(id) = self.db.read(&s.0, |tx| tx.get::<String>("ruleOp", op))? {
            return self.present(s, &id);
        }
        let value = &v["rule"];
        let input: Rule = serde_json::from_value(value.clone()).context("无法读取订阅参数")?;
        let mut r = if !input.id.is_empty() {
            let old: Rule = self.db.read(&s.0, |tx| tx.need("rule", &input.id))?;
            ensure!(
                old.revision == input.revision
                    && old.source == input.source
                    && old.kind == input.kind
                    && !old.archived,
                "来源或订阅版本不一致，请重新核对"
            );
            old
        } else {
            Rule {
                id: uid(),
                source: input.source.trim().to_owned(),
                kind: input.kind.clone(),
                enabled: input.enabled,
                ..Default::default()
            }
        };
        let old = r.clone();
        r.name = input.name.trim().into();
        r.filter = input.filter;
        r.start = input.start;
        r.end = input.end;
        r.main = input.main;
        r.comments = input.comments;
        r.normalize_filters();
        r.dir = input.dir;
        r.dup = input.dup;
        r.range = input.range;
        r.validate()?;
        let reset = !r.same_filter(&old) || r.revision == 0;
        if reset {
            ensure!(
                r.rate_until <= now(),
                "Telegram 要求稍后重试，请等待限流结束再修改筛选"
            );
            r.check_pending = false;
            r.last_check = None;
            let only_future = r.revision != 0 && v["rescan"] != true;
            let retain = only_future
                && r.kind == "channel"
                && !r.comments.is_empty()
                && !old.comments.is_empty()
                && (old.range == r.range || r.range == "all" || old.range == "new");
            if retain {
                r.added_after.retain(|kind, _| r.comments.contains(kind));
                for kind in &r.comments {
                    if !old.comments.contains(kind) {
                        // Paused edits take effect on first successful enable.
                        r.added_after.insert(kind.clone(), 0);
                    }
                }
            } else {
                r.epoch += 1;
                r.added_after.clear();
                r.retained_through = 0;
                r.checked = 0;
            }
            r.initialized = false;
            r.boundary = 0;
            r.since = 0;
            r.head = 0;
            r.backfill.clear();
            r.cursor.clear();
            r.issue.clear();
            r.history_due = 0;
            r.future_only = only_future;
            if r.enabled {
                self.initialize(s, &mut r, only_future).await?
            } else {
                self.resolve_rule(s, &mut r).await?;
            }
        }
        let unnamed = r.name.is_empty();
        if unnamed {
            r.name = r.channel_title.chars().take(68).collect()
        }
        r.next_at = now();
        r.revision += 1;
        let id = self.write(s, |tx| {
            if let Some(existing) = tx.get::<String>("ruleOp", op)? {
                return Ok(existing);
            }
            if old.revision != 0 {
                let mut current: Rule = tx.need("rule", &old.id)?;
                ensure!(current.revision == old.revision, "订阅已被修改");
                if !reset {
                    current.name = r.name.clone();
                    current.filter = r.filter.clone();
                    current.dir = r.dir.clone();
                    current.dup = r.dup.clone();
                    current.start = r.start.clone();
                    current.end = r.end.clone();
                    current.revision = r.revision;
                    r = current;
                } else if r.epoch == current.epoch {
                    r.checked = current.checked;
                    r.review_issue(tx)?;
                }
            }
            let others = tx.list::<Rule>("rule")?;
            if unnamed {
                let base = r.name.clone();
                let mut n = 2;
                while others.iter().any(|o| o.name == r.name && o.id != r.id) {
                    r.name = format!("{base} · {n}");
                    n += 1;
                }
            }
            r.ensure_unique(&others)?;
            // The download overview displays and searches these subscription fields.
            if r.name != old.name || r.dir != old.dir || r.channel_title != old.channel_title {
                tx.put("global", "taskVersion", &uid())?;
            }
            tx.put("rule", &r.id, &r)?;
            tx.put("ruleOp", op, &r.id)?;
            Ok(r.id.clone())
        })?;
        self.present(s, &id)
    }

    async fn initialize(&self, s: &Session, r: &mut Rule, only_future: bool) -> Result<()> {
        let fresh = only_future || r.future_only || r.range == "new";
        if r.kind == "post" {
            let p = self
                .read(s, json!({"action":"post","source":r.source}))
                .await?;
            ensure!(p["complete"] == true, "主帖或相册不完整，请稍后再试");
            r.bind_post(&p)?;
            if fresh && !r.comments.is_empty() {
                let page = self.read(s, json!({"action":"comments","post":p})).await?;
                ensure!(page["hasDiscussion"] == true, "此主帖没有可读取的评论区");
                r.boundary = message_id(&page["headMessageId"]);
                let thread = format!(
                    "{}:{}",
                    required(&page, "threadChatId")?,
                    required(&page, "threadId")?
                );
                ensure!(
                    r.initial_thread.is_empty() || r.initial_thread == thread,
                    "讨论串已改变，请核对来源"
                );
                r.initial_thread = thread;
                ensure!(
                    r.boundary > 0 || page["done"] == true,
                    "无法确认当前评论边界，请稍后重试"
                );
            }
            if fresh {
                r.since = now();
            }
        } else {
            let channel = self
                .read(s, json!({"action":"resolve","source":r.source}))
                .await?;
            let chat = required(&channel, "id")?;
            r.bind_channel(chat, text(&channel, "title"))?;
            if fresh {
                let h = self
                    .read(s, json!({"action":"history","chatId":chat}))
                    .await?;
                r.boundary = message_id(&h["headMessageId"]);
                ensure!(
                    r.boundary > 0 || h["done"] == true,
                    "无法确认频道起点，请稍后重试"
                );
                if r.future_only {
                    r.retained_through = r.boundary;
                    for ts in r.added_after.values_mut() {
                        if *ts == 0 {
                            *ts = now();
                        }
                    }
                }
            } else if r.range == "month" {
                r.since = (now() + 28800) / 86400 * 86400 - 28800 - 29 * 86400
            }
        }
        r.initialized = true;
        Ok(())
    }
    pub async fn monitor(self: Arc<Self>) {
        while !self.closed() {
            self.flush_deletions();
            if let Ok(s) = self.remote.session() {
                let next = self.db.read(&s.0, |tx| {
                    Ok(tx
                        .list::<Rule>("rule")?
                        .into_iter()
                        .filter(|r| r.allowed(now()) && r.next_at.max(r.rate_until) <= now())
                        .min_by_key(|r| r.next_at))
                });
                match next {
                    Ok(Some(r)) => {
                        self.reviews.lock().unwrap().insert(r.id.clone());
                        let outcome = self.scan_step(&s, r.clone()).await;
                        self.reviews.lock().unwrap().remove(&r.id);
                        if let Err(e) = outcome
                            && self.current(&s).is_ok()
                        {
                            let _ = self.write(&s, |tx| {
                                let mut current: Rule = tx.need("rule", &r.id)?;
                                if let Some(until) = retry_deadline(&e) {
                                    // A concurrent local edit cannot waive a server cooldown.
                                    current.rate_until = current.rate_until.max(until);
                                    current.next_at = current.next_at.max(current.rate_until);
                                }
                                if current.revision == r.revision {
                                    current.retries += 1;
                                    current.last_at = now();
                                    let (delay, manual) = scan_error(&e, current.retries);
                                    current.next_at = (now() + delay).max(current.rate_until);
                                    current.report(CheckReport {
                                        scope: "error".into(),
                                        issue: e.to_string(),
                                        ..Default::default()
                                    });
                                    current.issue =
                                        if manual { e.to_string() } else { String::new() };
                                    if manual {
                                        current.next_at = now() + 86400
                                    }
                                }
                                tx.put("rule", &r.id, &current)
                            });
                        }
                    }
                    Err(e) => self.record_fault(&e),
                    _ => {}
                }
            }
            tokio::select! {_=self.wake.notified()=>{},_=tokio::time::sleep(Duration::from_secs(1))=>{}}
        }
    }
    pub(crate) async fn scan_step(&self, s: &Session, mut r: Rule) -> Result<()> {
        let due = self.db.read(&s.0, |tx| {
            tx.take::<String>(&r.review_index(), 1)?
                .first()
                .map(|key| tx.need::<Review>(&r.reviews(), key))
                .transpose()
        })?;
        let at = now();
        if r.kind == "post" {
            let freshly_read = due.is_none();
            let item = match due {
                Some(row) => row,
                None => {
                    let post = self
                        .read(
                            s,
                            json!({"action":"post","chatId":r.chat_id,"messageId":r.post_id}),
                        )
                        .await?;
                    r.bind_post(&post)?;
                    Review {
                        post,
                        next_at: at,
                        reason: String::new(),
                        head: 0,
                        boundary: r.boundary,
                        thread: r.initial_thread.clone(),
                        cursor: String::new(),
                        initial: true,
                        ..Default::default()
                    }
                }
            };
            return self.review(s, r, item, freshly_read).await;
        }
        let next_review = due.as_ref().map_or(r.history_due, |p| p.next_at);
        if let Some(row) = due.filter(|p| p.next_at <= at)
            && (!r.check_pending || row.manual)
            && (r.turn % 2 == 1 || (r.history_due > at && r.backfill.is_empty()))
        {
            return self.review(s, r, row, false).await;
        }
        if r.history_due > at && r.backfill.is_empty() {
            r.next_at = r.history_due.min(next_review);
            return self.write(s, |tx| {
                guard(tx, &r)?;
                tx.put("rule", &r.id, &r)
            });
        }
        // Alternate new-head reads with a separately durable historical cursor.
        let history =
            !r.check_pending && !r.backfill.is_empty() && (r.history_due > at || r.turn % 4 == 2);
        let from = if history { &r.backfill } else { &r.cursor };
        let cursor = (!from.is_empty()).then_some(from);
        let page = self
            .read(
                s,
                json!({"action":"history","chatId":r.chat_id,"cursor":cursor}),
            )
            .await?;
        let mut next = next_cursor(&page, from)?;
        let head = message_id(&page["headMessageId"]);
        r.head = r.head.max(head);
        self.write(s, |tx| {
            guard(tx, &r)?;
            let mut media = Vec::new();
            let before = r.checked;
            for post in list(&page)? {
                ensure!(text(post, "chatId") == r.chat_id, "频道归属不一致");
                let mid = message_id(&post["messageId"]);
                ensure!(mid > 0, "主帖标识缺失");
                if !history && mid <= r.boundary {
                    next.clear();
                    break;
                }
                let date = post["date"].as_i64().unwrap_or(0);
                if r.since > 0 && date > 0 && date < r.since {
                    next.clear();
                    break;
                }
                let key = required(post, "id")?;
                if tx.get::<Review>(&r.reviews(), key)?.is_some() {
                    continue;
                }
                r.checked += 1;
                let unknown = post["complete"] != true || date <= 0 && r.since > 0;
                if !unknown && !r.accept_post(post) {
                    continue;
                }
                if !unknown {
                    select(
                        tx,
                        &r,
                        post["main"].as_array().context("主帖附件不完整")?,
                        &r.main,
                        0,
                        &mut media,
                    )?
                }
                if unknown || !r.comments.is_empty() {
                    let review = Review {
                        post: post.clone(),
                        next_at: at + if unknown { 300 } else { 0 },
                        cursor: String::new(),
                        head: 0,
                        boundary: 0,
                        thread: String::new(),
                        initial: unknown,
                        reason: if unknown {
                            "主帖时间或相册范围待复查".into()
                        } else {
                            String::new()
                        },
                        ..Default::default()
                    };
                    r.put_review(tx, key, &review)?;
                }
            }
            r.report(CheckReport {
                scope: if r.cursor.is_empty() {
                    "head"
                } else {
                    "continuation"
                }
                .into(),
                posts: r.checked - before,
                new_files: media.len(),
                more: !next.is_empty() || !r.backfill.is_empty(),
                ..Default::default()
            });
            publish(tx, &r, media)?;
            if history {
                r.backfill = next
            } else {
                if r.boundary == 0
                    && r.since >= 0
                    && !next.is_empty()
                    && r.backfill.is_empty()
                    && r.range != "new"
                    && !r.future_only
                {
                    r.backfill = std::mem::take(&mut next)
                }
                if next.is_empty() {
                    r.boundary = r.boundary.max(r.head);
                    r.head = 0;
                    r.history_due = at + 60
                }
                r.cursor = next
            }
            r.turn += 1;
            r.last_at = at;
            r.retries = 0;
            r.review_issue(tx)?;
            r.next_at = at + 1;
            tx.put("rule", &r.id, &r)
        })
    }
    async fn review(
        &self,
        s: &Session,
        mut r: Rule,
        mut row: Review,
        freshly_read: bool,
    ) -> Result<()> {
        let key = required(&row.post, "id")?.to_string();
        let retained = r.kind == "channel"
            && r.future_only
            && message_id(&row.post["messageId"]) <= r.retained_through;
        let prime_only =
            retained && row.thread.is_empty() && row.boundary == 0 && row.cursor.is_empty();
        let mut confirmed = None;
        let read: Result<_> = async {
            let mut p = row.post.clone();
            // A channel author can edit the caption between replies or pages.
            // Test the current post against the rule before claiming comments.
            if row.initial || !r.filter.is_empty() || row.cursor.is_empty() && r.kind == "post" {
                if !freshly_read {
                    p = self
                        .read(
                            s,
                            json!({"action":"post","chatId":r.chat_id,"messageId":p["messageId"]}),
                        )
                        .await?;
                }
                ensure!(
                    p["complete"] == true
                        && text(&p, "id") == key
                        && text(&p, "chatId") == r.chat_id,
                    "尚未核全原主帖或相册"
                );
                ensure!(
                    r.since == 0 || p["date"].as_i64().unwrap_or(0) > 0,
                    "发布时间待核对"
                )
            }
            let matches = r.accept_post(&p);
            // A verified main attachment is independent from any failure to
            // read its discussion. Keep this result even if comments fail.
            if row.initial {
                confirmed = Some((p.clone(), matches));
            }
            let comments = if matches && !r.comments.is_empty() {
                let cursor = (!row.cursor.is_empty()).then_some(&row.cursor);
                let c = self
                    .read(s, json!({"action":"comments","post":p,"cursor":cursor}))
                    .await?;
                let thread = format!("{}:{}", text(&c, "threadChatId"), text(&c, "threadId"));
                ensure!(
                    row.thread.is_empty() || row.thread == thread,
                    "讨论串已改变，请核对来源"
                );
                if prime_only {
                    ensure!(
                        message_id(&c["headMessageId"]) > 0 || c["done"] == true,
                        "无法确认当前评论边界，请稍后重试"
                    );
                }
                next_cursor(&c, &row.cursor)?;
                list(&c)?;
                if c["hasDiscussion"] == true {
                    required(&c, "threadChatId")?;
                    required(&c, "threadId")?;
                    row.thread = thread;
                    if r.kind == "post" {
                        r.initial_thread = row.thread.clone();
                    }
                }
                Some(c)
            } else {
                None
            };
            Ok((p, comments))
        }
        .await;
        self.write(s, |tx| {
            guard(tx, &r)?;
            let mut report = CheckReport {
                scope: "post".into(),
                posts: 1,
                ..Default::default()
            };
            let mut media = vec![];
            if let Some((p, matched)) = confirmed {
                if matched && !retained && !(r.kind == "post" && r.since != 0) {
                    select(
                        tx,
                        &r,
                        p["main"].as_array().context("未读到附件")?,
                        &r.main,
                        0,
                        &mut media,
                    )?;
                }
                if r.kind == "post" {
                    r.checked = 1;
                }
                row.initial = false;
                row.post = p;
            }
            match read {
                Ok((p, comments)) => {
                    row.post = p;
                    row.reason.clear();
                    row.failures = 0;
                    row.manual = false;
                    let checking_comments = comments.is_some();
                    if let Some(c) = comments {
                        report.comments = c["observed"].as_u64();
                        let mut next = next_cursor(&c, &row.cursor)?;
                        row.head = row.head.max(message_id(&c["headMessageId"]));
                        let items = list(&c)?;
                        if prime_only {
                            // No previous thread checkpoint exists. Establish one
                            // without replaying the thread's existing contents.
                            next.clear();
                        } else if retained && !r.added_after.is_empty() {
                            let eligible = items
                                .iter()
                                .filter(|item| {
                                    r.added_after.get(text(item, "kind")).is_none_or(|&cutoff| {
                                        item["date"].as_i64().is_some_and(|d| d > cutoff)
                                    })
                                })
                                .cloned()
                                .collect::<Vec<_>>();
                            select(tx, &r, &eligible, &r.comments, row.boundary, &mut media)?;
                        } else {
                            select(tx, &r, items, &r.comments, row.boundary, &mut media)?;
                        }
                        let tail = message_id(&c["tailMessageId"]);
                        if (tail > 0 && tail <= row.boundary)
                            || items
                                .iter()
                                .any(|m| message_id(&m["messageId"]) <= row.boundary)
                        {
                            next.clear()
                        }
                        row.cursor = next;
                        report.more = !row.cursor.is_empty();
                        if row.cursor.is_empty() {
                            row.boundary = row.head.max(row.boundary);
                            row.head = 0
                        }
                    }
                    row.next_at = now()
                        + if row.cursor.is_empty() || !checking_comments {
                            if r.kind == "post" { 60 } else { 300 }
                        } else {
                            1
                        };
                }
                Err(e) => {
                    row.reason = e.to_string();
                    report.issue = row.reason.clone();
                    row.failures = row.failures.saturating_add(1);
                    let (delay, manual) = scan_error(&e, row.failures);
                    row.manual = manual;
                    row.next_at = now() + if manual { 86400 } else { delay.max(300) };
                    if let Some(until) = retry_deadline(&e) {
                        r.rate_until = r.rate_until.max(until);
                    }
                }
            }
            report.new_files = media.len();
            r.report(report);
            publish(tx, &r, media)?;
            r.put_review(tx, &key, &row)?;
            r.turn += 1;
            r.last_at = now();
            r.retries = 0;
            r.review_issue(tx)?;
            r.next_at = if r.kind == "post" {
                row.next_at
            } else {
                now() + 1
            }
            .max(r.rate_until);
            tx.put("rule", &r.id, &r)
        })
    }
}
fn guard(tx: &Tx, r: &Rule) -> Result<()> {
    let current: Rule = tx.need("rule", &r.id)?;
    ensure!(
        current.revision == r.revision && current.allowed(now()),
        "读取时订阅已更改或离开执行时段"
    );
    Ok(())
}
fn retry_deadline(error: &anyhow::Error) -> Option<i64> {
    error
        .downcast_ref::<crate::telegram::TdError>()?
        .retry_after()
        .map(|delay| now() + delay.max(30) as i64)
}
fn scan_error(error: &anyhow::Error, attempt: u32) -> (i64, bool) {
    if let Some(te) = error.downcast_ref::<crate::telegram::TdError>() {
        if let Some(seconds) = te.retry_after() {
            return (seconds.max(30) as i64, false);
        }
        if matches!(te.code, 401 | 403) {
            return (0, true);
        }
        if (500..=599).contains(&te.code) {
            return (if attempt == 1 { 60 } else { 300 }, false);
        }
    }
    let message = error.to_string();
    if ["网络", "超时", "离线", "断开", "超出等待", "timeout"]
        .iter()
        .any(|s| message.contains(s))
    {
        return (if attempt == 1 { 60 } else { 300 }, false);
    }
    (if attempt == 1 { 60 } else { 300 }, attempt >= 3)
}
fn select(
    tx: &mut Tx,
    r: &Rule,
    items: &[Value],
    kinds: &[String],
    floor: i64,
    out: &mut Vec<Value>,
) -> Result<()> {
    for m in items {
        if !kinds.iter().any(|k| k == text(m, "kind")) || message_id(&m["messageId"]) <= floor {
            continue;
        }
        tasks::validate_media(m)?;
        let key = digest(format!(
            "{}:{}:{}",
            r.id,
            text(m, "id"),
            text(m, "uniqueId")
        ));
        if tx.get::<bool>("claimed", &key)?.is_some() {
            continue;
        }
        tx.put("claimed", &key, &true)?;
        out.push(m.clone());
    }
    Ok(())
}
// Advance the cursor, claim each source and create its batch in the same transaction.
fn publish(tx: &mut Tx, r: &Rule, media: Vec<Value>) -> Result<()> {
    if !media.is_empty() {
        tasks::create(
            tx,
            &json!({"operationId":uid(),"title":r.name,"source":r.channel_title,"media":media,"dir":r.dir,"dup":r.dup}),
            Some(&r.id),
            vec![],
        )?;
    }
    Ok(())
}
