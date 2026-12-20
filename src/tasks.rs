use crate::{app::*, library, store::Tx, telegram};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct File {
    pub id: String,
    pub media: Value,
    pub name: String,
    pub size: u64,
    pub kind: String,
    pub path: String,
    pub state: String,
    pub bytes: u64,
    pub issue: String,
    pub next_at: i64,
    pub retries: u32,
    pub hash: String,
    pub token: String,
}
impl File {
    pub fn done(&self) -> bool {
        matches!(self.state.as_str(), "completed" | "skipped")
    }
    pub fn identity(&self) -> String {
        format!("{}:{}", text(&self.media, "uniqueId"), self.size)
    }
    pub(crate) fn receipt(&self) -> Receipt {
        Receipt {
            id: self.id.clone(),
            path: self.path.clone(),
            size: self.size,
            hash: self.hash.clone(),
            identity: self.identity(),
        }
    }
    fn post_anchor(&self) -> Option<(&str, &str)> {
        let m = &self.media;
        match text(m, "zone") {
            "main" => Some((text(m, "chatId"), text(m, "messageId"))),
            "comment" => {
                let pair = (text(m, "postChatId"), text(m, "postMessageId"));
                if !pair.0.is_empty() && !pair.1.is_empty() {
                    Some(pair)
                } else {
                    // Older single posts have an unambiguous message ID. Never
                    // interpret the album ID or discussion ID as a channel post.
                    text(m, "postId").split_once(":post:")
                }
            }
            _ => None,
        }
    }
    fn matches_media(&self, m: &Value) -> bool {
        [
            "id",
            "uniqueId",
            "size",
            "kind",
            "zone",
            "chatId",
            "messageId",
            "threadId",
        ]
        .iter()
        .all(|k| m[*k] == self.media[*k])
    }
    fn replacement(&self, tx: &Tx) -> Result<Option<String>> {
        if let Some(id) = tx.get::<String>("replacement", &self.token)?
            && tx.get::<Task>("task", &id)?.is_some()
        {
            return Ok(Some(id));
        }
        Ok(None)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub title: String,
    pub source: String,
    pub rule_id: Option<String>,
    pub state: String,
    pub count: usize,
    pub saved: usize,
    pub skipped: usize,
    pub bytes: u64,
    pub saved_bytes: u64,
    pub total_bytes: u64,
    pub speed: u64,
    pub next_at: i64,
    pub created: i64,
    pub updated: i64,
    pub dir: String,
    pub dup: String,
    pub issue: String,
    pub bot: bool,
    pub needs_entry: bool,
    pub has_entry: bool,
    pub rule_held: bool,
    pub paused: bool,
    pub manual: bool,
    pub repair: bool,
    pub revision: u64,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Batch {
    pub task: Task,
    pub files: Vec<File>,
    pub entry: Vec<u8>,
    pub bot_id: String,
    pub request_bot: bool,
    pub recovering: bool,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Receipt {
    pub id: String,
    pub path: String,
    pub size: u64,
    pub hash: String,
    pub identity: String,
}
impl Batch {
    pub fn save(&mut self, tx: &mut Tx) -> Result<()> {
        let t = &mut self.task;
        t.has_entry = !self.entry.is_empty();
        let files = &self.files;
        t.updated = now();
        t.revision += 1;
        t.saved = files.iter().filter(|f| f.state == "completed").count();
        t.skipped = files.iter().filter(|f| f.state == "skipped").count();
        t.bytes = files
            .iter()
            .filter(|f| f.state != "skipped")
            .map(|f| f.bytes)
            .sum();
        t.saved_bytes = files
            .iter()
            .filter(|f| f.state == "completed")
            .map(|f| f.size)
            .sum();
        t.total_bytes = files
            .iter()
            .filter(|f| f.state != "skipped")
            .map(|f| f.size)
            .sum();
        t.next_at = files
            .iter()
            .map(|f| f.next_at)
            .filter(|&v| v > 0)
            .min()
            .unwrap_or(0);
        let any = |state: &str| files.iter().any(|f| f.state == state);
        let running = any("running") || any("verifying");
        t.state = if t.saved + t.skipped == t.count {
            "completed"
        } else if self.recovering {
            if t.paused { "pausing" } else { "running" }
        } else if t.paused {
            if running { "pausing" } else { "paused" }
        } else if any("attention") || t.needs_entry {
            "attention"
        } else if running {
            if any("running") {
                "running"
            } else {
                "verifying"
            }
        } else if t.rule_held {
            "paused"
        } else if any("queued") {
            "queued"
        } else if any("space") {
            "space"
        } else {
            "retry"
        }
        .into();
        t.issue = files
            .iter()
            .find(|f| f.state == t.state && !f.issue.is_empty())
            .map(|f| f.issue.clone())
            .unwrap_or_default();
        if !running {
            t.speed = 0
        }
        tx.put("task", &t.id, t)?;
        // The page validator changes in the same transaction as each task.
        tx.put("global", "taskVersion", &format!("{}-{}", t.id, t.revision))?;
        if t.state == "completed" {
            tx.del("unfinished", &t.id)?;
        } else {
            tx.put("unfinished", &t.id, t)?;
        }
        tx.put("batch", &self.task.id, self)
    }
}
pub fn operation(v: &Value) -> Result<&str> {
    let id = required(v, "operationId")?;
    ensure!(
        id.len() <= 120 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'),
        "无效的操作标识"
    );
    Ok(id)
}
pub fn validate_media(m: &Value) -> Result<()> {
    for key in ["id", "uniqueId", "chatId", "messageId", "kind"] {
        required(m, key)?;
    }
    ensure!(
        m["size"].as_i64().unwrap_or(0) > 0,
        "文件大小未知，请重新核对来源"
    );
    Ok(())
}
pub fn create(tx: &mut Tx, v: &Value, rule: Option<&str>, secret: Vec<u8>) -> Result<Task> {
    let operation = operation(v)?;
    if let Some(id) = tx.get::<String>("created", operation)? {
        return tx.need("task", &id);
    }
    let id = uid();
    let dir = required(v, "dir")?;
    let dup = required(v, "dup")?;
    ensure!(matches!(dup, "keep" | "skip"), "重复处理策略无效");
    let repair = v["repair"] == true;
    let mut files = Vec::new();
    let mut bot_id = String::new();
    let mut seen = HashSet::new();
    let mut first_job = None;
    for m in v["media"].as_array().context("未指定下载文件")? {
        validate_media(m)?;
        let key = text(m, "id");
        if !seen.insert(key) {
            continue;
        }
        if let Some(prev) = tx.get::<String>("queue", key)? {
            first_job.get_or_insert(prev);
            continue;
        }
        if text(m, "zone") == "bot" {
            let chat = text(m, "chatId");
            ensure!(bot_id.is_empty() || bot_id == chat, "机器人来源不一致");
            bot_id = chat.to_owned()
        }
        let mut file = File {
            id: key.into(),
            media: m.clone(),
            name: text(m, "name").into(),
            size: m["size"].as_u64().unwrap(),
            kind: text(m, "kind").into(),
            path: String::new(),
            state: "queued".into(),
            bytes: 0,
            issue: String::new(),
            next_at: 0,
            retries: 0,
            hash: String::new(),
            token: uid(),
        };
        if dup == "skip"
            && !repair
            && let Some(receipt) = tx.get::<Receipt>("history", &file.identity())?
        {
            file.state = "skipped".into();
            file.path = receipt.path.clone();
            file.hash = receipt.hash.clone();
            file.issue = "根据已确认的文件身份跳过".into();
            tx.put("local", key, &receipt)?;
        } else {
            tx.put("queue", key, &id)?
        }
        files.push(file)
    }
    if files.is_empty()
        && let Some(existing) = first_job
    {
        tx.put("created", operation, &existing)?;
        return tx.need("task", &existing);
    }
    ensure!(!files.is_empty(), "请至少选择一个文件");
    let title = required(v, "title")?.chars().take(240).collect();
    let bot = !bot_id.is_empty();
    let mut job = Batch {
        task: Task {
            id: id.clone(),
            title,
            source: if bot {
                "机器人".into()
            } else {
                text(v, "source").chars().take(240).collect()
            },
            rule_id: rule.map(str::to_string),
            state: "queued".into(),
            count: files.len(),
            saved: 0,
            skipped: 0,
            bytes: 0,
            saved_bytes: 0,
            total_bytes: 0,
            speed: 0,
            next_at: 0,
            created: now(),
            updated: now(),
            dir: dir.into(),
            dup: dup.into(),
            issue: String::new(),
            bot,
            needs_entry: false,
            has_entry: false,
            rule_held: false,
            paused: false,
            manual: false,
            repair,
            revision: 0,
        },
        files,
        bot_id,
        entry: secret,
        request_bot: false,
        recovering: false,
    };
    job.save(tx)?;
    tx.put("created", operation, &id)?;
    Ok(job.task)
}
fn group(t: &Task) -> &str {
    match t.state.as_str() {
        "running" | "verifying" | "pausing" => "active",
        "queued" | "retry" | "space" => "waiting",
        other => other,
    }
}
fn allowed_pause(t: &Task) -> bool {
    !t.paused && !t.rule_held && t.state != "completed"
}
fn task_file(tx: &Tx, id: &str, key: &str) -> Result<File> {
    let batch: Batch = tx.need("batch", id)?;
    batch
        .files
        .into_iter()
        .find(|f| f.id == key)
        .context("未找到这批任务中的文件。")
}
async fn confirm_missing(receipt: Receipt) -> Result<()> {
    match tokio::task::spawn_blocking(move || library::status(&receipt, false)).await? {
        "missing" => Ok(()),
        "offline" => bail!("原目录不可访问，请先检查磁盘和读取权限。"),
        "invalid" => bail!("原文件已变化，不能按缺失文件补下载。"),
        _ => bail!("文件已在原位置，请刷新后再试。"),
    }
}
fn scope(tx: &Tx) -> Result<Value> {
    let rules: Vec<_> = tx
        .list::<crate::rules::Rule>("rule")?
        .into_iter()
        .filter(|r| r.enabled)
        .map(|r| (r.id, r.revision))
        .collect();
    let jobs: Vec<_> = tx
        .list::<Task>("task")?
        .into_iter()
        .filter(allowed_pause)
        .map(|t| t.id)
        .collect();
    let scans: Vec<_> = tx
        .list::<Value>("scan")?
        .into_iter()
        .filter(|v| v["kind"] == "download" && v["state"] == "ready")
        .map(|v| v["id"].clone())
        .collect();
    Ok(json!({"rules":rules,"tasks":jobs,"scans":scans}))
}
impl App {
    pub fn summary(&self, s: &Session) -> Result<Value> {
        self.db.read(&s.0, |tx| {
            let tasks = tx.list::<Task>("unfinished")?;
            let rules = tx.list::<crate::rules::Rule>("rule")?;
            Ok(json!({
                "active":tasks.iter().filter(|t|group(t)=="active").count(),
                "pending":tasks.len(),
                "subscriptions":rules.iter().filter(|r|r.enabled).count(),
                "attention":tasks.iter().filter(|t|group(t)=="attention").count()
                  +rules.iter().filter(|r|!r.issue.is_empty()&&r.enabled).count()
            }))
        })
    }
    pub async fn task_api(&self, s: &Session, v: &Value) -> Result<Value> {
        match text(v, "action") {
            "create" => self.create_task(s, v).await,
            "lookup" => self.db.read(&s.0, |tx| {
                let op = operation(v)?;
                if let Some(id) = tx.get::<String>("created", op)? {
                    return Ok(json!({"task":tx.need::<Task>("task",&id)?}));
                }
                if let Some(id) = tx.get::<String>("ruleOp", op)? {
                    return Ok(json!({"rule":tx.need::<crate::rules::Rule>("rule",&id)?}));
                }
                Ok(json!({}))
            }),
            "tasks" => self.db.read(&s.0, |tx| self.task_list(tx, v)),
            "task" => self.task_detail(s, v).await,
            "taskAction" if text(v, "op") == "source" => self.task_source(s, v).await,
            "taskAction" if text(v, "op") == "redownload" => self.redownload(s, v).await,
            "pauseScope" => self.db.read(&s.0, |tx| {
                let scope = scope(tx)?;
                Ok(json!({
                    "rules":scope["rules"].as_array().unwrap().len(),
                    "tasks":scope["tasks"].as_array().unwrap().len(),
                    "scans":scope["scans"].as_array().unwrap().len(),
                    "token":digest(scope.to_string())
                }))
            }),
            "pauseAll" | "restoreAll" => self.pause_all(s, v),
            _ => self.task_action(s, v).await,
        }
    }
    async fn create_task(&self, s: &Session, v: &Value) -> Result<Value> {
        let op = operation(v)?;
        let fp = digest(serde_json::to_vec(&json!([
            v["title"],
            v["dir"],
            v["media"],
            v["dup"],
            v["repair"]
        ]))?);
        if let Some(task) = self.db.read(&s.0, |tx| {
            if let Some(previous) = tx.get::<String>("fingerprint", op)? {
                ensure!(fp == previous, "创建参数已更改，请核对原任务");
                let id: String = tx.need("created", op)?;
                return tx.get::<Task>("task", &id);
            }
            Ok(None)
        })? {
            return Ok(json!(task));
        }
        folder(required(v, "dir")?)?;
        let entry = text(v, "entry");
        let secret = if !entry.is_empty() {
            ensure!(entry.len() <= 4096, "入口过长");
            let media = v["media"].as_array().context("缺少文件")?;
            let source = required(media.first().context("缺少机器人文件")?, "chatId")?;
            ensure!(
                media
                    .iter()
                    .all(|m| m["zone"] == "bot" && text(m, "chatId") == source),
                "请仅选择原机器人的文件"
            );
            let reply = self
                .read(
                    s,
                    json!({"action":"bot","step":"resolve","source":source,"entry":entry}),
                )
                .await?;
            ensure!(text(&reply, "botId") == source, "与原机器人不一致");
            telegram::protect(&self.root, entry.as_bytes())?
        } else {
            vec![]
        };
        self.write(s, |tx| {
            if let Some(prev) = tx.get::<String>("fingerprint", op)? {
                ensure!(fp == prev, "创建参数已更改，请核对原任务")
            }
            tx.put("fingerprint", op, &fp)?;
            Ok(json!(create(tx, v, None, secret)?))
        })
    }
    fn task_list(&self, tx: &Tx, v: &Value) -> Result<Value> {
        let (offset, limit) = page(v);
        let (rule, query, state) = (text(v, "ruleId"), text(v, "q"), text(v, "state"));
        let can_restore = tx.get::<Value>("global", "held")?.is_some();
        let version = tx.get::<String>("global", "taskVersion")?;
        let validator =
            digest(json!([version, rule, query, state, offset, limit, can_restore]).to_string());
        if text(v, "ifUnchanged") == validator {
            return Ok(json!({"unchanged":true}));
        }
        let mut counts =
            json!({"all":0,"active":0,"waiting":0,"paused":0,"attention":0,"completed":0});
        let mut rows = Vec::new();
        for task in tx.list::<Task>("task")? {
            if !rule.is_empty() && task.rule_id.as_deref() != Some(rule) {
                continue;
            }
            if !query.is_empty()
                && !matches(
                    &format!("{} {} {}", task.title, task.source, task.dir),
                    query,
                )
            {
                continue;
            }
            let k = group(&task);
            for x in ["all", k] {
                counts[x] = json!(counts[x].as_u64().unwrap_or(0) + 1);
            }
            if state.is_empty() || state == "all" || state == k {
                rows.push(task)
            }
        }
        fn order(t: &Task) -> (u8, std::cmp::Reverse<i64>, &str) {
            let priority = match group(t) {
                "attention" => 0,
                "active" => 1,
                "waiting" => 2,
                "paused" => 3,
                _ => 4,
            };
            (priority, std::cmp::Reverse(t.created), &t.id)
        }
        let cmp = |a: &Task, b: &Task| order(a).cmp(&order(b));
        let total = rows.len();
        // Partition on page boundaries and sort just the visible page. The
        // unique ID is a stable tie-breaker for batches from the same second.
        if offset > 0 && offset < total {
            rows.select_nth_unstable_by(offset, cmp);
        }
        let rest = &mut rows[offset.min(total)..];
        if limit < rest.len() {
            rest.select_nth_unstable_by(limit, cmp);
        }
        let n = rest.len().min(limit);
        let items = &mut rest[..n];
        items.sort_unstable_by(cmp);
        let stationary = items
            .iter()
            .all(|t| matches!(t.state.as_str(), "completed" | "paused"));
        for task in items.iter_mut() {
            if task.speed > 0 {
                task.speed = self.current_speed(&task.id);
            }
            if !task.manual
                && task.state == "queued"
                && let Some(id) = &task.rule_id
                && let Some(r) = tx.get::<crate::rules::Rule>("rule", id)?
                && !r.allowed(now())
            {
                task.issue = if r.enabled {
                    "等待订阅执行时段".into()
                } else {
                    "订阅已暂停".into()
                };
            }
        }
        Ok(
            json!({"items":items,"total":total,"counts":counts,"canRestore":can_restore,
                "validator":stationary.then_some(validator)}),
        )
    }
    async fn task_detail(&self, s: &Session, v: &Value) -> Result<Value> {
        let (offset, limit) = page(v);
        let mut checks = Vec::new();
        let mut row = self.db.read(&s.0, |tx| {
            let job: Batch = tx.need("batch", required(v, "id")?)?;
            let mut row = json!(job.task);
            let partial = job
                .files
                .iter()
                .filter(|f| !f.done())
                .map(|f| f.bytes)
                .sum::<u64>();
            row["partialBytes"] = json!(partial);
            row["speed"] = json!(self.current_speed(&job.task.id));
            row["totalFiles"] = json!(job.files.len());
            let mut files = Vec::new();
            for f in job.files.iter().skip(offset).take(limit) {
                let mut item = json!({
                    "id":f.id,"name":f.name,"size":f.size,"kind":f.kind,
                    "path":f.path,"state":f.state,"bytes":f.bytes,"issue":f.issue,
                    "hasSource":f.post_anchor().is_some()
                });
                if f.done() {
                    let receipt = f.receipt();
                    let bad = tx
                        .get::<String>("invalid", &f.id)?
                        .is_some_and(|value| value == library::fingerprint(&receipt));
                    checks.push((files.len(), receipt, bad));
                    item["replacementId"] = json!(f.replacement(tx)?);
                }
                files.push(item);
            }
            row["files"] = Value::Array(files);
            Ok(row)
        })?;
        // Inspect only the page being viewed. A sleeping drive must not hold
        // a database transaction or block a runtime worker.
        if !checks.is_empty() {
            row = tokio::task::spawn_blocking(move || {
                for (index, receipt, bad) in checks {
                    row["files"][index]["local"] = json!(library::status(&receipt, bad));
                }
                row
            })
            .await?;
        }
        Ok(row)
    }
    async fn task_source(&self, s: &Session, v: &Value) -> Result<Value> {
        let id = required(v, "id")?;
        let key = required(v, "fileId")?;
        let f = self.db.read(&s.0, |tx| task_file(tx, id, key))?;
        let (chat, mid) = f.post_anchor().context("未记录可核对的原主帖。")?;
        let post = self
            .read(s, json!({"action":"post","chatId":chat,"messageId":mid}))
            .await?;
        let expected = text(&f.media, "postId");
        ensure!(
            post["chatId"] == chat
                && (expected.is_empty() || post["id"] == expected)
                && if f.media["zone"] == "comment" {
                    !expected.is_empty() && post["messageId"] == mid
                } else {
                    post["main"]
                        .as_array()
                        .is_some_and(|items| items.iter().any(|m| f.matches_media(m)))
                },
            "原主帖或附件身份已变化，请在 Telegram 中核对。"
        );
        Ok(post)
    }
    async fn redownload(&self, s: &Session, v: &Value) -> Result<Value> {
        let id = required(v, "id")?;
        let key = required(v, "fileId")?;
        let (f, existing, source) = self.db.read(&s.0, |tx| {
            let f = task_file(tx, id, key)?;
            ensure!(f.done(), "只能补下载已确认缺失的成品。");
            let existing = f.replacement(tx)?;
            Ok((f, existing, tx.need::<Task>("task", id)?.source))
        })?;
        if let Some(existing) = existing {
            return Ok(json!({"id":existing,"existing":true}));
        }
        let path = Path::new(&f.path);
        let dir = path
            .parent()
            .and_then(Path::to_str)
            .context("原目录无效。")?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .context("原文件名无效。")?;
        confirm_missing(f.receipt()).await?;
        self.check_dir(s, &json!({"dir":dir})).await?;
        // Do not ask a bot to send any messages. Refresh only the existing
        // reference, then compare the pinned identity before creating a task.
        let refreshed = self
            .read(s, json!({"action":"refreshFile","media":f.media}))
            .await?;
        ensure!(
            f.matches_media(&refreshed),
            "原文件身份发生变化，已停止补下载。"
        );
        confirm_missing(f.receipt()).await?;
        self.write(s, |tx| {
            let current = task_file(tx, id, key)?;
            ensure!(
                current.done()
                    && current.token == f.token
                    && current.path == f.path
                    && current.matches_media(&f.media),
                "文件记录已更新，请重新打开详情。"
            );
            if let Some(existing) = f.replacement(tx)? {
                return Ok(json!({"id":existing,"existing":true}));
            }
            ensure!(
                tx.get::<String>("queue", key)?.is_none(),
                "此文件已有下载进行中，请先核对下载任务。"
            );
            let mut media = f.media.clone();
            media["name"] = json!(name);
            let request = json!({
                "operationId":uid(),"title":format!("补下载 · {name}"),"source":source,
                "media":[media],"dir":dir,"repair":true,"dup":"skip"
            });
            let new = create(tx, &request, None, vec![])?;
            // The per-copy token survives a lost HTTP response. Repeating a
            // request opens its replacement instead of creating another copy.
            tx.put("replacement", &f.token, &new.id)?;
            Ok(json!({"id":new.id,"existing":false}))
        })
    }

    fn pause_all(&self, s: &Session, v: &Value) -> Result<Value> {
        self.write(s, |tx| {
            let resume = text(v, "action") == "restoreAll";
            let mut applied = 0;
            let mut unchanged = 0;
            let mut stopping = 0;
            let targets = if resume {
                tx.need::<Value>("global", "held")?
            } else {
                ensure!(
                    tx.get::<Value>("global", "held")?.is_none(),
                    "已有一组暂停记录，请先核对"
                );
                let scope = scope(tx)?;
                ensure!(
                    digest(scope.to_string()) == required(v, "token")?,
                    "暂停范围已改变，请重新确认"
                );
                scope
            };
            for obj in targets["rules"].as_array().context("订阅范围无效")? {
                let mut r: crate::rules::Rule = tx.need("rule", obj[0].as_str().unwrap())?;
                if r.revision != obj[1].as_u64().unwrap() + resume as u64 || r.enabled == resume {
                    unchanged += 1;
                    continue;
                }
                r.enabled = resume;
                r.revision += 1;
                r.next_at = now();
                r.hold(tx)?;
                tx.put("rule", &r.id, &r)?;
                applied += 1;
            }
            for id in targets["tasks"].as_array().context("任务范围无效")? {
                let id = id.as_str().unwrap();
                if let Some(mut b) = tx.get::<Batch>("batch", id)? {
                    if resume && tx.get::<bool>("heldByAll", id)?.is_none() {
                        unchanged += 1;
                        continue;
                    }
                    if b.task.state != "completed" {
                        ensure!(
                            !resume || b.task.state != "pausing",
                            "还有下载正在保存断点，请稍后再恢复。"
                        );
                        b.task.paused = !resume;
                        if !resume && (b.request_bot || b.recovering) {
                            b.request_bot = false;
                            b.task.needs_entry = true;
                        }
                        if !b.task.manual
                            && let Some(rule) = &b.task.rule_id
                        {
                            b.task.rule_held =
                                !tx.need::<crate::rules::Rule>("rule", rule)?.enabled;
                        }
                        if resume {
                            tx.del("heldByAll", id)?
                        } else {
                            tx.put("heldByAll", id, &true)?
                        }
                        b.save(tx)?;
                        if b.task.state == "pausing" {
                            stopping += 1
                        }
                        applied += 1;
                        continue;
                    }
                }
                unchanged += 1;
            }
            for id in targets["scans"].as_array().context("扫描范围无效")? {
                let id = id.as_str().unwrap();
                if let Some(mut scan) = tx.get::<Value>("scan", id)?
                    && scan["kind"] == "download"
                    && (!resume || scan["pauseAll"] == true)
                {
                    scan["state"] = json!(if resume { "ready" } else { "paused" });
                    scan["pauseAll"] = json!(!resume);
                    tx.put("scan", id, &scan)?;
                    applied += 1;
                } else {
                    unchanged += 1
                }
            }
            if resume {
                tx.del("global", "held")?
            } else if applied > 0 {
                tx.put("global", "held", &targets)?
            }
            Ok(json!({"applied":applied,"unchanged":unchanged,"stopping":stopping}))
        })
    }
    async fn task_action(&self, s: &Session, v: &Value) -> Result<Value> {
        let op = required(v, "op")?;
        let id = required(v, "id")?;
        let mut secret = None;
        if op == "repair" {
            let entry = required(v, "entry")?;
            ensure!(entry.len() <= 4096, "入口过长");
            let b: Batch = self.db.read(&s.0, |tx| tx.need("batch", id))?;
            ensure!(b.task.bot && !b.bot_id.is_empty(), "不是机器人任务");
            let source = &b.bot_id;
            let result = self
                .read(
                    s,
                    json!({"action":"bot","source":source,"entry":entry,"step":"resolve"}),
                )
                .await?;
            ensure!(text(&result, "botId") == b.bot_id, "与原机器人不一致");
            secret = Some(telegram::protect(&self.root, entry.as_bytes())?);
        }
        let out = self.write(s, |tx| {
            let mut b: Batch = tx.need("batch", id)?;
            let t = &mut b.task;
            ensure!(t.state != "completed", "任务已完成");
            match op {
                "pause" => {
                    t.paused = true;
                    if b.request_bot || b.recovering {
                        b.request_bot = false;
                        t.needs_entry = true;
                    }
                }
                "manual" => {
                    ensure!(
                        t.rule_id.is_some() && matches!(t.state.as_str(), "paused" | "attention"),
                        "请先暂停规则任务"
                    );
                    t.manual = true;
                    t.rule_held = false;
                    t.paused = true
                }
                "resume" | "retry" | "checkSpace" | "recover" => {
                    ensure!(
                        !matches!(t.state.as_str(), "pausing" | "running" | "verifying")
                            && !t.rule_held,
                        "请等待任务停稳，并确认所属订阅已启用"
                    );
                    ensure!(
                        !b.recovering && !b.request_bot,
                        "已确认恢复，请等待原请求结束"
                    );
                    if op == "recover" {
                        ensure!(t.needs_entry, "此任务不需要重新请求机器人")
                    }
                    if t.needs_entry || op == "recover" {
                        ensure!(
                            op == "recover" && t.bot && !b.entry.is_empty(),
                            "请先补充原机器人入口并确认重新请求"
                        );
                        b.request_bot = true;
                        t.needs_entry = false
                    }
                    t.paused = false;
                    for f in &mut b.files {
                        if matches!(f.state.as_str(), "attention" | "space") {
                            f.state = "queued".into();
                            f.issue.clear();
                            f.next_at = 0
                        }
                    }
                }
                "repair" => {
                    ensure!(
                        !b.recovering
                            && !b.request_bot
                            && matches!(t.state.as_str(), "paused" | "attention"),
                        "请先暂停任务"
                    );
                    t.paused = true;
                    t.needs_entry = true;
                    b.entry = secret.unwrap()
                }
                "remove" => {
                    ensure!(
                        t.state == "paused" && t.rule_id.is_none(),
                        "只能移除已停稳的独立任务"
                    );
                    for f in &b.files {
                        if tx.get::<String>("queue", &f.id)?.as_deref() == Some(id) {
                            tx.del("queue", &f.id)?
                        }
                        tx.del("publishing", &f.token)?;
                    }
                    tx.del("batch", id)?;
                    tx.del("task", id)?;
                    tx.put("global", "taskVersion", &uid())?;
                    tx.del("unfinished", id)?;
                    tx.del("heldByAll", id)?;
                    return Ok(Some(b));
                }
                _ => bail!("不支持的任务操作"),
            }
            tx.del("heldByAll", id)?;
            b.save(tx)?;
            Ok(None)
        })?;
        if let Some(b) = out {
            crate::engine::clean_parts(&b)
        }
        Ok(json!({"ok":true}))
    }
}
