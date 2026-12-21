use super::*;
use std::time::Duration;
mod recovery;
mod task_groups;

#[tokio::test]
async fn check_records_is_read_only_account_scoped_and_detects_broken_links() {
    let (tmp, _, app) = setup();
    let t = call(&app, create(&tmp, vec![media(7, 30)])).await;
    let id = t["id"].as_str().unwrap();
    app.db
        .write("other", |tx| tx.put("queue", "item", "absent"))
        .unwrap();
    let report = call(&app, json!({"action":"inspectRecords"})).await;
    assert_eq!(report["batches"], 1);
    assert_eq!(report["files"], 1);
    let f = get(&app, id).files[0].id.clone();
    app.db.write("0", |tx| tx.del("queue", &f)).unwrap();
    assert!(
        app.call(json!({"action":"inspectRecords","accountId":"0","generation":1}))
            .await
            .is_err()
    );
    assert!(
        app.db
            .read("0", |tx| tx.get::<String>("queue", &f))
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn missing_creation_response_is_recoverable_after_process_restart() {
    let (tmp, remote, app) = setup();
    let mut first = create(&tmp, vec![media(6, 80)]);
    first["trackResult"] = json!(true);
    first["dup"] = json!("keep");
    let item = call(&app, first.clone()).await;
    let op = &first["operationId"];
    assert_eq!(item["deliveryId"], *op);
    drop(app);
    let app = App::new(tmp.path().join("data"), remote.clone()).unwrap();
    let status = call(&app, json!({"action":"status"})).await;
    assert_eq!(
        status["pendingWrite"],
        json!({"operationId":op,"action":"create"})
    );
    remote.account.store(2, Ordering::SeqCst);
    assert!(call(&app, json!({"action":"status"})).await["pendingWrite"].is_null());
    remote.account.store(0, Ordering::SeqCst);
    let mut second = first.clone();
    second["operationId"] = json!(uid());
    second["accountId"] = json!("0");
    second["generation"] = json!(1);
    assert!(app.call(second).await.is_err());
    let lookup = call(
        &app,
        json!({"action":"lookup","trackResult":true,"operationId":op}),
    )
    .await;
    assert_eq!(lookup["task"]["id"], item["id"]);
    assert_eq!(lookup["deliveryId"], *op);
    let ack = call(&app, json!({"action":"acknowledge","operationId":op})).await;
    assert_eq!(ack["id"], item["id"]);
    assert!(call(&app, json!({"action":"status"})).await["pendingWrite"].is_null());
    let mut sub = rule(&tmp);
    sub["trackResult"] = json!(true);
    let saved = call(&app, sub.clone()).await;
    let ack = call(
        &app,
        json!({"action":"acknowledge","operationId":sub["operationId"]}),
    )
    .await;
    assert_eq!(ack, json!({"rule":true,"id":saved["id"]}));
    assert_eq!(call(&app, json!({"action":"tasks"})).await["total"], 1);
}

use crate::{
    app::{Remote, Session, now, uid},
    rules::Rule,
    tasks::{Batch, Task},
};
use anyhow::{Result, bail};
use serde_json::{Value as V, json};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use tempfile::TempDir;
use tokio::time::{sleep, timeout};

#[derive(Default)]
struct Fixture {
    account: AtomicU64,
    calls: Mutex<Vec<V>>,
    history: Mutex<Vec<V>>,
    pages: Mutex<std::collections::VecDeque<V>>,
    replies: Mutex<Vec<V>>,
    starts: Mutex<Vec<(i32, i64)>>,
    reject_finish: AtomicBool,
    block_first: AtomicBool,
    network: AtomicBool,
}
fn media(id: i32, size: u64) -> V {
    json!({"id":format!("42:{id}:0"),"chatId":"42","messageId":id.to_string(),"part":0,"fileId":id,
 "kind":"video","name":format!("{id}.mp4"),"zone":"main","size":size,"uniqueId":format!("file-{id}"),"date":now()})
}
fn post(id: i32) -> V {
    json!({"id":format!("42:{id}"),"title":format!("Post {id}"),"text":"冬季 #徒步","channelTitle":"旅行","chatId":"42","messageId":id.to_string(),
 "date":now(),"complete":true,"main":[media(id,6)],"managed":true})
}
fn page(rows: Vec<V>) -> V {
    let head = rows.first().map(|p| p["messageId"].clone());
    json!({"headMessageId":head,"items":rows,"done":true,"cursor":null,"hasDiscussion":true,"threadId":"4","threadChatId":"42"})
}
#[async_trait::async_trait]
impl Remote for Fixture {
    fn session(&self) -> Result<Session> {
        Ok((self.account.load(Ordering::SeqCst).to_string(), 1))
    }
    fn status(&self) -> V {
        json!({"accountId":"0","generation":1,"authorized":true,"online":true})
    }
    async fn auth(&self, _: V) -> Result<V> {
        bail!("no login")
    }
    async fn read(&self, _: u64, v: V) -> Result<V> {
        self.calls.lock().unwrap().push(v.clone());
        Ok(match v["action"].as_str().unwrap() {
            "resolve" => json!({"id":"42","title":"旅行","managed":true}),
            "history" => self
                .pages
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| page(self.history.lock().unwrap().clone())),
            "bot" if v["step"] == "resolve" => json!({"botId":"42"}),
            "post" => post(v["messageId"].as_str().unwrap_or("10").parse()?),
            "comments" => page(self.replies.lock().unwrap().clone()),
            "refreshFile" => v["media"].clone(),
            other => bail!("unexpected {other}"),
        })
    }
    async fn chunk(&self, _: u64, f: i32, offset: i64, count: i32) -> Result<Vec<u8>> {
        self.starts.lock().unwrap().push((f, offset));
        if self.network.load(Ordering::SeqCst) {
            bail!("网络断开")
        }
        if self.block_first.load(Ordering::SeqCst) && f == 1 {
            sleep(Duration::from_secs(20)).await
        }
        Ok(vec![f as u8; count as usize])
    }
    async fn finish(&self, _: u64, _: i32, _: i64) -> Result<()> {
        if self.reject_finish.load(Ordering::SeqCst) {
            bail!("最终回执超时")
        }
        Ok(())
    }
    async fn cancel(&self, _: u64, _: i32) {}
}
fn setup() -> (TempDir, Arc<Fixture>, Arc<App>) {
    let root = tempfile::tempdir().unwrap();
    let remote = Arc::new(Fixture::default());
    let app = App::new(root.path().join("data"), remote.clone()).unwrap();
    (root, remote, app)
}
fn dir(tmp: &TempDir) -> PathBuf {
    tmp.path().join("输出")
}
fn rule(tmp: &TempDir) -> V {
    json!({"action":"saveRule","operationId":uid(),"rule":{"kind":"channel","name":"我的频道","source":"@example","range":"new",
 "dir":dir(tmp),"dup":"skip","main":["video"],"comments":[],"enabled":true}})
}
fn create(tmp: &TempDir, items: Vec<V>) -> V {
    json!({"action":"create","operationId":uid(),"title":"一次下载","source":"sample","dir":dir(tmp),"media":items,"dup":"skip"})
}
async fn call(app: &App, mut v: V) -> V {
    v["accountId"] = json!("0");
    v["generation"] = json!(1);
    app.call(v).await.unwrap()
}
fn get(app: &App, id: &str) -> Batch {
    app.db.read("0", |tx| tx.need("batch", id)).unwrap()
}
fn getrule(app: &App, id: &str) -> Rule {
    app.db.read("0", |tx| tx.need("rule", id)).unwrap()
}
async fn until(mut condition: impl FnMut() -> bool) {
    timeout(Duration::from_secs(10), async {
        while !condition() {
            sleep(Duration::from_millis(35)).await
        }
    })
    .await
    .expect("worker stalled")
}
#[tokio::test]
async fn channel_boundary_and_name_edit_preserve_progress_and_atomic_claims() {
    let (tmp, remote, app) = setup();
    *remote.history.lock().unwrap() = vec![post(10), post(9)];
    let input = rule(&tmp);
    let r = call(&app, input.clone()).await;
    assert_eq!(call(&app, input).await["id"], r["id"]);
    let id = r["id"].as_str().unwrap();
    let s = remote.session().unwrap();
    assert_eq!(getrule(&app, id).boundary, 10);
    *remote.history.lock().unwrap() = vec![post(12), post(11), post(10)];
    app.scan_step(&s, getrule(&app, id)).await.unwrap();
    let jobs: Vec<Task> = app.db.read("0", |tx| tx.list("task")).unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].count, 2);
    assert_eq!(getrule(&app, id).boundary, 12);
    assert!(
        !remote
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|v| v["action"] == "comments")
    );
    let mut renamed = r.clone();
    renamed["name"] = json!("我的新名称");
    let edit = call(
        &app,
        json!({"action":"saveRule","operationId":uid(),"rule":renamed}),
    )
    .await;
    assert_eq!(edit["enabled"], true);
    assert_eq!(getrule(&app, id).boundary, 12);
    assert_eq!(edit["checked"], 2);
    let last = getrule(&app, id);
    call(
        &app,
        json!({"action":"ruleAction","id":id,"revision":last.revision,"op":"pause"}),
    )
    .await;
    assert!(app.scan_step(&s, last).await.is_err());
    let job = get(&app, &jobs[0].id);
    assert!(job.task.rule_held);
}
#[tokio::test]
async fn paused_scope_edit_applies_to_future_only_unless_rescan_requested() {
    let (tmp, remote, app) = setup();
    let mut v = rule(&tmp);
    v["rule"]["enabled"] = json!(false);
    let mut r = call(&app, v).await;
    r["range"] = json!("all");
    let saved = call(
        &app,
        json!({"action":"saveRule","operationId":uid(),"rule":r,"rescan":false}),
    )
    .await;
    *remote.history.lock().unwrap() = vec![post(123)];
    let id = saved["id"].as_str().unwrap();
    call(
        &app,
        json!({"action":"ruleAction","id":id,"revision":saved["revision"],"op":"enable"}),
    )
    .await;
    assert_eq!(getrule(&app, id).boundary, 123)
}
#[tokio::test]
async fn single_post_added_comments_never_take_existing_or_expand_to_channel() {
    let (tmp, remote, app) = setup();
    let mut v = rule(&tmp);
    v["rule"]["kind"] = json!("post");
    v["rule"]["main"] = json!([]);
    v["rule"]["comments"] = json!(["video"]);
    *remote.replies.lock().unwrap() = vec![media(30, 50)];
    let r = call(&app, v).await;
    let id = r["id"].as_str().unwrap();
    *remote.replies.lock().unwrap() = vec![media(31, 40), media(30, 50)];
    for _ in 0..2 {
        app.scan_step(&remote.session().unwrap(), getrule(&app, id))
            .await
            .unwrap()
    }
    let rows = call(&app, json!({"action":"tasks"})).await;
    assert_eq!(rows["total"], 1);
    assert_eq!(rows["items"][0]["totalBytes"], 40);
    assert!(
        !remote
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|v| v["action"] == "history")
    );
}
#[tokio::test]
async fn isolated_tasks_idempotency_and_pause_scope() {
    let (tmp, remote, app) = setup();
    let v = create(&tmp, vec![media(1, 20)]);
    let first = call(&app, v.clone()).await;
    assert_eq!(first["id"], call(&app, v).await["id"]);
    let second = call(&app, create(&tmp, vec![media(2, 20)])).await;
    call(
        &app,
        json!({"action":"taskAction","id":first["id"],"op":"pause"}),
    )
    .await;
    let scope = call(&app, json!({"action":"pauseScope"})).await;
    assert_eq!(scope["tasks"], 1);
    call(&app, json!({"action":"pauseAll","token":scope["token"]})).await;
    assert!(get(&app, second["id"].as_str().unwrap()).task.paused);
    call(&app, json!({"action":"restoreAll"})).await;
    assert!(get(&app, first["id"].as_str().unwrap()).task.paused);
    assert!(!get(&app, second["id"].as_str().unwrap()).task.paused);
    remote.account.store(1, Ordering::SeqCst);
    assert!(
        app.call(json!({"action":"tasks","accountId":"0","generation":1}))
            .await
            .is_err()
    );
    assert_eq!(
        app.call(json!({"action":"tasks","accountId":"1","generation":1}))
            .await
            .unwrap()["total"],
        0
    )
}
#[tokio::test]
async fn slot_refill_saves_bytes_while_slow_file_is_paused() {
    let (tmp, remote, app) = setup();
    remote.block_first.store(true, Ordering::SeqCst);
    let v = call(
        &app,
        create(
            &tmp,
            vec![media(1, 64), media(2, 50), media(3, 60), media(4, 66)],
        ),
    )
    .await;
    let id = v["id"].as_str().unwrap();
    let worker = tokio::spawn(app.clone().worker());
    until(|| get(&app, id).task.saved == 3).await;
    assert_eq!(fs::read(dir(&tmp).join("4.mp4")).unwrap(), vec![4; 66]);
    call(&app, json!({"action":"taskAction","id":id,"op":"pause"})).await;
    until(|| get(&app, id).task.state == "paused").await;
    assert!(!dir(&tmp).join("1.mp4").exists());
    app.stop();
    worker.await.unwrap();
}
#[tokio::test]
async fn no_publish_until_final_receipt_and_resumption_after_real_reopen() {
    let (tmp, remote, app) = setup();
    remote.reject_finish.store(true, Ordering::SeqCst);
    let v = call(&app, create(&tmp, vec![media(5, 1048579)])).await;
    let id = v["id"].as_str().unwrap();
    let worker = tokio::spawn(app.clone().worker());
    until(|| get(&app, id).task.state == "retry").await;
    assert!(!dir(&tmp).join("5.mp4").exists());
    assert_eq!(get(&app, id).files[0].bytes, 1048579);
    app.stop();
    worker.await.unwrap();
    drop(app);
    remote.reject_finish.store(false, Ordering::SeqCst);
    remote.starts.lock().unwrap().clear();
    let app = App::new(tmp.path().join("data"), remote.clone()).unwrap();
    app.db
        .write("0", |tx| {
            let mut b: Batch = tx.need("batch", id)?;
            b.files[0].next_at = now() - 1;
            b.save(tx)
        })
        .unwrap();
    fs::write(dir(&tmp).join("5.mp4"), b"original").unwrap();
    let worker = tokio::spawn(app.clone().worker());
    until(|| get(&app, id).task.state == "completed").await;
    assert!(remote.starts.lock().unwrap().is_empty());
    assert_eq!(fs::read(dir(&tmp).join("5.mp4")).unwrap(), b"original");
    assert_eq!(
        fs::read(dir(&tmp).join("5 (1).mp4")).unwrap(),
        vec![5; 1048579]
    );
    let skip = call(&app, create(&tmp, vec![media(5, 1048579)])).await;
    assert_eq!(skip["skipped"], 1);
    assert_eq!(skip["saved"], 0);
    app.stop();
    worker.await.unwrap();
}
#[tokio::test]
async fn disk_shortage_and_network_error_do_not_leak_across_manual_pause() {
    let (tmp, remote, app) = setup();
    call(&app,json!({"action":"savePrefs","prefs":{"dir":dir(&tmp),"parallel":2,"dup":"skip","cacheMb":128,"reserveMb":0}})).await;
    remote.network.store(true, Ordering::SeqCst);
    let v = call(
        &app,
        create(&tmp, vec![media(7, 8_000_000_000_000_000), media(8, 50)]),
    )
    .await;
    let id = v["id"].as_str().unwrap();
    let worker = tokio::spawn(app.clone().worker());
    until(|| get(&app, id).files[1].state == "retry").await;
    let job = get(&app, id);
    assert_eq!(job.files[0].state, "space");
    assert_eq!(job.files[0].retries, 0);
    assert!(job.files[1].next_at - now() >= 295);
    app.stop();
    worker.await.unwrap();
}

#[tokio::test]
async fn interrupted_publication_reconciles_only_the_verified_destination() {
    let (tmp, remote, app) = setup();
    let v = call(&app, create(&tmp, vec![media(8, 4), media(9, 4)])).await;
    let id = v["id"].as_str().unwrap();
    fs::create_dir_all(dir(&tmp)).unwrap();
    let mut b = get(&app, id);
    app.db
        .write("0", |tx| {
            for (i, f) in b.files.iter_mut().enumerate() {
                f.state = "verifying".into();
                f.bytes = 4;
                f.hash = app::digest([8 + i as u8; 4]);
                let path = dir(&tmp).join(&f.name);
                fs::write(&path, [8u8; 4])?;
                tx.put(
                    "publishing",
                    &f.token,
                    &tasks::Receipt {
                        id: f.id.clone(),
                        path: path.display().to_string(),
                        identity: f.identity(),
                        size: 4,
                        hash: f.hash.clone(),
                    },
                )?;
            }
            b.save(tx)
        })
        .unwrap();
    let worker = tokio::spawn(app.clone().worker());
    until(|| {
        let t = get(&app, id);
        t.task.saved == 1 && t.files[1].state == "attention"
    })
    .await;
    assert_eq!(fs::read_dir(dir(&tmp)).unwrap().count(), 2);
    assert!(remote.starts.lock().unwrap().is_empty());
    assert_eq!(fs::read(dir(&tmp).join("9.mp4")).unwrap(), [8; 4]);
    assert!(
        app.db
            .read("0", |tx| tx.get::<V>("publishing", &b.files[0].token))
            .unwrap()
            .is_none()
    );
    app.stop();
    worker.await.unwrap();
}
#[tokio::test]
async fn backfill_does_not_hide_new_posts_or_advance_the_live_cursor() {
    let (tmp, remote, app) = setup();
    let session = remote.session().unwrap();
    let mut v = rule(&tmp);
    v["rule"]["range"] = json!("all");
    let r = call(&app, v).await;
    let id = r["id"].as_str().unwrap();
    let mut head = page(vec![post(20), post(19)]);
    head["done"] = json!(false);
    head["cursor"] = json!("older");
    remote.pages.lock().unwrap().extend([
        head,
        page(vec![post(21), post(20)]),
        page(vec![post(18)]),
    ]);
    app.scan_step(&session, getrule(&app, id)).await.unwrap();
    let mut current = getrule(&app, id);
    assert_eq!(current.boundary, 20);
    assert_eq!(current.backfill, "older");
    current.history_due = 0;
    app.scan_step(&session, current).await.unwrap();
    assert_eq!(getrule(&app, id).boundary, 21);
    app.scan_step(&session, getrule(&app, id)).await.unwrap();
    let current = getrule(&app, id);
    assert!(current.backfill.is_empty());
    assert_eq!(current.boundary, 21);
    assert_eq!(current.checked, 4);
    let calls = remote.calls.lock().unwrap();
    assert_eq!(calls.last().unwrap()["cursor"], "older");
}
#[test]
fn beijing_schedule_across_midnight_has_exclusive_end() {
    let r = Rule {
        enabled: true,
        start: "23:00".into(),
        end: "02:00".into(),
        ..Default::default()
    };
    assert!(!r.allowed(15 * 3600 - 1));
    assert!(r.allowed(15 * 3600));
    assert!(r.allowed(16 * 3600));
    assert!(r.allowed(18 * 3600 - 1));
    assert!(!r.allowed(18 * 3600));
}
#[tokio::test]
async fn robot_recovery_is_single_use_and_pausing_revokes_a_pending_confirmation() {
    let (tmp, remote, app) = setup();
    let mut file = media(1, 20);
    file["zone"] = json!("bot");
    let mut request = create(&tmp, vec![file]);
    request["entry"] = json!("fixture");
    let row = call(&app, request.clone()).await;
    let id = row["id"].as_str().unwrap();
    assert_eq!(call(&app, request).await["id"], id);
    let action =
        |op: &str| json!({"action":"taskAction","accountId":"0","generation":1,"id":id,"op":op});
    assert!(app.call(action("recover")).await.is_err());
    app.db
        .write("0", |tx| {
            let mut b: Batch = tx.need("batch", id)?;
            b.files[0].state = "attention".into();
            b.task.needs_entry = true;
            b.save(tx)
        })
        .unwrap();
    call(&app, action("recover")).await;
    assert!(get(&app, id).request_bot);
    assert!(app.call(action("recover")).await.is_err());
    call(&app, action("pause")).await;
    let b = get(&app, id);
    assert!(!b.request_bot && b.task.needs_entry && b.task.paused);
    assert!(app.call(action("resume")).await.is_err());
    assert_eq!(remote.calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn incomplete_post_is_rechecked_once_before_its_files_are_enqueued() {
    let (tmp, remote, app) = setup();
    let session = remote.session().unwrap();
    let mut v = rule(&tmp);
    v["rule"]["range"] = json!("all");
    let r = call(&app, v).await;
    let id = r["id"].as_str().unwrap();
    let mut incomplete = post(24);
    incomplete["complete"] = json!(false);
    *remote.history.lock().unwrap() = vec![incomplete];
    app.scan_step(&session, getrule(&app, id)).await.unwrap();
    assert_eq!(
        call(&app, json!({"action":"rules"})).await["items"][0]["review"],
        1
    );
    assert_eq!(call(&app, json!({"action":"tasks"})).await["total"], 0);
    let rule = getrule(&app, id);
    let reviews = format!("reviews-{}-{}", id, rule.epoch);
    let queue = format!("due-{}-{}", id, rule.epoch);
    app.db
        .write("0", |tx| {
            let mut row: V = tx.need(&reviews, "42:24")?;
            let timestamp = row["next_at"].as_i64().unwrap();
            tx.del(&queue, &format!("{timestamp:020}-42:24"))?;
            row["next_at"] = json!(0);
            tx.put(&reviews, "42:24", &row)?;
            tx.put(&queue, "00000000000000000000-42:24", "42:24")
        })
        .unwrap();
    app.scan_step(&session, rule).await.unwrap();
    assert_eq!(
        call(&app, json!({"action":"rules"})).await["items"][0]["review"],
        0
    );
    assert_eq!(call(&app, json!({"action":"tasks"})).await["total"], 1);
    assert_eq!(
        app.db
            .read("0", |tx| tx.list::<String>(&queue))
            .unwrap()
            .len(),
        1
    );
}
