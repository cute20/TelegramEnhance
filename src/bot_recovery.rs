//! Reacquire references only for the unresolved members of an explicitly
//! confirmed bot batch. Discovery is read-only until the worker has durably
//! claimed that confirmation. No file bytes or checkpoints are discarded.
use crate::{
    app::{App, Session, list, text},
    tasks::{Batch, File, Task, validate_media},
    telegram::unprotect,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    future::poll_fn,
};
use tokio::time::{Duration, Instant, sleep, sleep_until};

#[derive(Hash, PartialEq, Eq)]
struct Key(String, String, u64);
impl Key {
    fn media(v: &Value) -> Result<Self> {
        validate_media(v)?;
        Ok(Self(
            text(v, "uniqueId").to_owned(),
            text(v, "kind").to_owned(),
            v["size"].as_u64().context("原文件大小无效")?,
        ))
    }
    fn original(f: &File, bot: &str) -> Result<Self> {
        let key = Self::media(&f.media)?;
        ensure!(
            key.1 == f.kind
                && key.2 == f.size
                && f.media["zone"] == "bot"
                && text(&f.media, "chatId") == bot,
            "原机器人文件身份不一致，未重新发送请求"
        );
        Ok(key)
    }
}
struct Matches {
    references: HashMap<Key, Option<Value>>,
    remaining: usize,
    seen: HashSet<Vec<String>>,
}
impl Matches {
    fn collect(files: &[File], bot: &str) -> Result<Self> {
        let mut references = HashMap::new();
        for file in files.iter().filter(|f| !f.done()) {
            references.insert(Key::original(file, bot)?, None);
        }
        ensure!(!references.is_empty(), "没有尚未完成的机器人文件");
        Ok(Self {
            remaining: references.len(),
            references,
            seen: HashSet::new(),
        })
    }
    fn accept(&mut self, page: &Value, bot: &str) -> Result<()> {
        ensure!(text(page, "botId") == bot, "机器人身份已改变，未替换原文件");
        let mut ids = vec![];
        for media in list(page)? {
            ensure!(
                text(media, "chatId") == bot
                    && text(media, "zone") == "bot"
                    && media["fileId"].as_i64().is_some_and(|n| n > 0),
                "机器人媒体来源不符"
            );
            let key = Key::media(media)?;
            ids.push(format!("{}:{}:{}", text(media, "id"), key.0, key.2));
            if let Some(slot) = self.references.get_mut(&key)
                && slot.is_none()
            {
                *slot = Some(media.clone());
                self.remaining -= 1;
            }
        }
        ensure!(
            !ids.is_empty() && self.seen.insert(ids),
            "未能确认新一页机器人媒体，停止继续翻页"
        );
        Ok(())
    }
    fn install(self, files: &mut [File], bot: &str) -> Result<()> {
        ensure!(
            self.remaining == 0,
            "机器人没有返回所有原文件，已保留下载进度"
        );
        for file in files.iter_mut().filter(|f| !f.done()) {
            let key = Key::original(file, bot)?;
            file.media = self
                .references
                .get(&key)
                .and_then(Option::as_ref)
                .context("未找到匹配的原文件")?
                .clone();
            // File.id is the original queue key. Only Media carries the refreshed
            // TDLib message binding. Preserve the existing partial path, hash and length.
            file.state = "queued".into();
            file.next_at = 0;
            file.issue.clear();
        }
        Ok(())
    }
}

struct Claim<'a> {
    app: &'a App,
    session: &'a Session,
    job: &'a Batch,
}
impl Claim<'_> {
    fn verify(&self, b: &Batch) -> Result<()> {
        ensure!(
            b.task.bot
                && !b.bot_id.is_empty()
                && !b.entry.is_empty()
                && b.recovering
                && !b.request_bot
                && !b
                    .files
                    .iter()
                    .any(|f| matches!(f.state.as_str(), "running" | "verifying"))
                && !b.task.paused
                && !b.task.rule_held
                && b.task.id == self.job.task.id
                && b.task.revision == self.job.task.revision
                && b.bot_id == self.job.bot_id
                && b.entry == self.job.entry,
            "机器人请求已暂停或来源已改变，已保留原进度"
        );
        Ok(())
    }
    fn current(&self) -> Result<()> {
        self.app.current(self.session)?;
        // Batch::save atomically increments this header on every modification.
        // Avoid re-reading all media during a long rate-limit wait.
        self.app.db.read(&self.session.0, |tx| {
            let t: Task = tx.need("task", &self.job.task.id)?;
            ensure!(
                t.id == self.job.task.id
                    && t.revision == self.job.task.revision
                    && t.bot
                    && !t.paused
                    && !t.rule_held,
                "机器人请求已暂停或任务状态已变化，已保留原进度"
            );
            Ok(())
        })
    }
    /// Also observe cancellation while waiting for Telegram or for a group rate limit.
    async fn guarded<T>(&self, operation: impl Future<Output = T>) -> Result<T> {
        tokio::pin!(operation);
        let guarded = poll_fn(|cx| {
            self.current()?;
            operation.as_mut().poll(cx).map(Ok::<_, anyhow::Error>)
        });
        tokio::pin!(guarded);
        loop {
            tokio::select! {
                biased;
                _=sleep(Duration::from_millis(300))=>self.current()?,
                answer=&mut guarded=>{self.current()?;return answer}
            }
        }
    }
    async fn request(&self, body: Value) -> Result<Value> {
        self.guarded(self.app.read(self.session, body)).await?
    }
}

pub async fn recover(app: &App, s: &Session, job: &Batch) -> Result<()> {
    let claim = Claim {
        app,
        session: s,
        job,
    };
    claim.app.current(s)?;
    claim.verify(job)?;
    app.db
        .read(&s.0, |tx| claim.verify(&tx.need("batch", &job.task.id)?))?;
    let bot = job.bot_id.as_str();
    let mut found = Matches::collect(&job.files, bot)?;
    let mut response = {
        let bytes = unprotect(&app.root, &job.entry)?;
        let entry = std::str::from_utf8(&bytes).context("已保存的资源入口无法读取")?;
        claim
            .request(json!({"action":"bot","step":"recover","source":bot,"entry":entry}))
            .await?
    };
    let mut deadline = Instant::now() + Duration::from_secs(120);
    loop {
        ensure!(text(&response, "botId") == bot, "机器人回执身份不符");
        let waiting = response["waiting"]
            .as_bool()
            .context("机器人回执状态无法确认")?;
        if !waiting {
            found.accept(&response, bot)?;
            if found.remaining == 0 {
                break;
            }
            ensure!(
                response["hasNext"] == true,
                "本次回复未找到全部未完成文件，原进度保留"
            );
        }
        let token = text(&response, "token");
        ensure!(!token.is_empty(), "机器人回执缺少操作标识，不重复提交");
        let wait = response["waitSeconds"]
            .as_u64()
            .unwrap_or(2)
            .max(if waiting { 1 } else { 0 });
        ensure!(wait <= 3600, "机器人要求等待较长时间，请稍后核对");
        let until = Instant::now() + Duration::from_secs(wait);
        ensure!(
            !waiting || (until <= deadline && response["timedOut"] != true),
            "等待机器人回复超时，请先核对原操作，不会自动重发"
        );
        if wait > 0 {
            claim.guarded(sleep_until(until)).await?
        }
        let step = if waiting { "check" } else { "next" };
        response = claim
            .request(json!({"action":"bot","step":step,"source":bot,"token":token}))
            .await?;
        if !waiting {
            deadline = Instant::now() + Duration::from_secs(120)
        }
    }
    app.write(s, |tx| {
        let mut b: Batch = tx.need("batch", &job.task.id)?;
        claim.verify(&b)?;
        found.install(&mut b.files, bot)?;
        b.recovering = false;
        b.request_bot = false;
        b.task.needs_entry = false;
        b.save(tx)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn media(id: &str, uid: &str) -> Value {
        json!({"id":id,"kind":"video","uniqueId":uid,"size":123,"fileId":19,"chatId":"42","zone":"bot","messageId":"120"})
    }
    fn file(id: &str, uid: &str, state: &str) -> File {
        File {
            id: id.into(),
            media: media(id, uid),
            name: "sample.mp4".into(),
            size: 123,
            kind: "video".into(),
            path: "original.part".into(),
            state: state.into(),
            bytes: 12,
            issue: "expired".into(),
            next_at: 88,
            retries: 2,
            hash: "verified".into(),
            token: "original".into(),
        }
    }
    #[test]
    fn rematches_across_pages_without_touching_saved_members_or_checkpoints() {
        let mut files = vec![
            file("old1", "a", "completed"),
            file("old2", "b", "queued"),
            file("old3", "c", "queued"),
        ];
        let mut fresh = Matches::collect(&files, "42").unwrap();
        fresh
            .accept(&json!({"botId":"42","items":[media("5","c")]}), "42")
            .unwrap();
        assert_eq!(fresh.remaining, 1);
        fresh
            .accept(&json!({"botId":"42","items":[media("6","b")]}), "42")
            .unwrap();
        fresh.install(&mut files, "42").unwrap();
        assert_eq!(files[0].media["id"], "old1");
        assert_eq!(files[1].media["id"], "6");
        assert_eq!(files[1].id, "old2");
        assert_eq!(files[2].media["id"], "5");
        assert_eq!(files[2].bytes, 12);
        assert_eq!(files[2].hash, "verified");
        assert_eq!(files[2].path, "original.part");
        assert_eq!(files[2].next_at, 0);
        assert!(files[2].issue.is_empty())
    }
    #[test]
    fn foreign_bot_or_changed_file_never_replaces_a_reference() {
        let mut files = vec![file("old", "b", "queued")];
        let mut fresh = Matches::collect(&files, "42").unwrap();
        assert!(
            fresh
                .accept(&json!({"botId":"90","items":[media("6","b")]}), "42")
                .is_err()
        );
        let mut item = media("7", "b");
        item["size"] = json!(124);
        let page = json!({"botId":"42","items":[item]});
        fresh.accept(&page, "42").unwrap();
        assert!(fresh.accept(&page, "42").is_err());
        assert!(fresh.install(&mut files, "42").is_err());
        assert_eq!(files[0].media["id"], "old");
    }

    #[cfg(windows)]
    mod worker {
        use super::*;
        use crate::app::Remote;
        use std::sync::{Arc, Mutex};
        use tempfile::TempDir;

        #[derive(Default)]
        struct Receipts(Mutex<Vec<String>>);
        #[async_trait::async_trait]
        impl Remote for Receipts {
            fn status(&self) -> Value {
                unreachable!()
            }
            fn session(&self) -> Result<Session> {
                Ok(("test".into(), 1))
            }
            async fn auth(&self, _: Value) -> Result<Value> {
                unreachable!()
            }
            async fn read(&self, g: u64, v: Value) -> Result<Value> {
                assert_eq!(g, 1);
                assert_eq!(v["action"], "bot");
                assert_eq!(v["source"], "42");
                let step = text(&v, "step");
                self.0.lock().unwrap().push(step.into());
                Ok(match step {
                    "recover" => {
                        assert_eq!(v["entry"], "sample-entry");
                        json!({"botId":"42","waiting":true,"token":"submitted","waitSeconds":1})
                    }
                    "check" => {
                        assert_eq!(v["token"], "submitted");
                        json!({"botId":"42","waiting":false,"token":"next","waitSeconds":0,"hasNext":true,"items":[media("new1","c")]})
                    }
                    "next" => {
                        assert_eq!(v["token"], "next");
                        json!({"botId":"42","waiting":false,"hasNext":false,"items":[media("new2","b")]})
                    }
                    _ => unreachable!(),
                })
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
        type TestContext = (TempDir, Arc<Receipts>, Arc<App>, Session, Batch);
        fn claimed() -> Result<TestContext> {
            let tmp = tempfile::tempdir()?;
            let remote = Arc::new(Receipts::default());
            let app = App::new(tmp.path().join("app"), remote.clone())?;
            let s = remote.session()?;
            let batch=app.write(&s,|tx|{
                let v=json!({"operationId":"sample","dir":tmp.path().join("sample"),"title":"sample","dup":"skip","media":[media("old1","b"),media("old2","c")]});
                let t=crate::tasks::create(tx,&v,None,crate::telegram::protect(&app.root,b"sample-entry")?)?;
                let mut b:Batch=tx.need("batch",&t.id)?;
                b.recovering=true;
                b.files[0].bytes=11;
                b.files[0].hash="checkpoint".into();
                b.save(tx)?;
                Ok(b)
            })?;
            Ok((tmp, remote, app, s, batch))
        }
        #[tokio::test]
        async fn explicit_single_request_reconciles_replies_and_commits_once() -> Result<()> {
            let (_tmp, wire, app, s, job) = claimed()?;
            let mut unclaimed = job.clone();
            unclaimed.recovering = false;
            assert!(recover(&app, &s, &unclaimed).await.is_err());
            let mut busy = job.clone();
            busy.files[0].state = "running".into();
            assert!(recover(&app, &s, &busy).await.is_err());
            assert!(wire.0.lock().unwrap().is_empty());
            recover(&app, &s, &job).await?;
            let done: Batch = app.db.read(&s.0, |tx| tx.need("batch", &job.task.id))?;
            assert!(!done.recovering && !done.task.needs_entry);
            assert_eq!(done.files[0].id, "old1");
            assert_eq!(done.files[0].media["id"], "new2");
            assert_eq!(done.files[0].bytes, 11);
            assert_eq!(done.files[0].hash, "checkpoint");
            assert_eq!(done.files[1].media["id"], "new1");
            assert!(recover(&app, &s, &job).await.is_err());
            assert_eq!(*wire.0.lock().unwrap(), ["recover", "check", "next"]);
            Ok(())
        }
        #[tokio::test]
        async fn paused_while_waiting_cannot_check_or_click_later() -> Result<()> {
            let (_tmp, wire, app, s, job) = claimed()?;
            let pause = async {
                tokio::time::sleep(Duration::from_millis(50)).await;
                app.write(&s, |tx| {
                    let mut b: Batch = tx.need("batch", &job.task.id)?;
                    b.task.paused = true;
                    b.save(tx)
                })
            };
            let (result, stopped) = tokio::join!(recover(&app, &s, &job), pause);
            stopped?;
            assert!(result.is_err());
            assert_eq!(*wire.0.lock().unwrap(), ["recover"]);
            let b: Batch = app.db.read(&s.0, |tx| tx.need("batch", &job.task.id))?;
            assert_eq!(b.files[0].media["id"], "old1");
            assert_eq!(b.files[0].bytes, 11);
            Ok(())
        }
    }
}
