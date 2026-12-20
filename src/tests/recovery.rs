use super::*;
use crate::{engine, tasks::Receipt};

#[tokio::test]
async fn stationary_history_polls_are_scoped_and_invalidated_by_task_changes() {
    let (tmp, _, app) = setup();
    let new = call(&app, create(&tmp, vec![media(1, 6)])).await;
    let id = new["id"].as_str().unwrap();
    let mut sample = get(&app, id).task;
    sample.state = "completed".into();
    sample.saved = 1;
    sample.created = 1;
    app.db
        .write("0", |tx| {
            for i in 0..2048 {
                sample.id = format!("history-{i:04}");
                tx.put("task", &sample.id, &sample)?;
            }
            Ok(())
        })
        .unwrap();
    let mut req = json!({"action":"tasks","state":"completed","offset":1000,"limit":25});
    let first = call(&app, req.clone()).await;
    assert_eq!(first["items"][0]["id"], "history-1000");
    assert_eq!(first["items"][24]["id"], "history-1024");
    assert_eq!(first["counts"]["all"], 2049);
    req["ifUnchanged"] = first["validator"].clone();
    assert_eq!(call(&app, req.clone()).await["unchanged"], true);
    req["offset"] = json!(2040);
    assert_eq!(
        call(&app, req.clone()).await["items"]
            .as_array()
            .unwrap()
            .len(),
        8
    );
    req["offset"] = json!(1000);
    call(&app, json!({"action":"taskAction","op":"pause","id":id})).await;
    let paused = call(&app, req.clone()).await;
    assert_eq!(paused["counts"]["paused"], 1);
    req["ifUnchanged"] = paused["validator"].clone();
    call(&app, json!({"action":"taskAction","op":"remove","id":id})).await;
    assert_eq!(call(&app, req).await["counts"]["all"], 2048);
}

#[tokio::test]
async fn source_is_pinned_to_the_original_post_and_never_opens_a_bot() {
    let (tmp, remote, app) = setup();
    let mut reply = media(7, 6);
    reply["zone"] = json!("comment");
    reply["chatId"] = json!("-100555");
    reply["postId"] = json!("42:4");
    reply["postChatId"] = json!("42");
    reply["postMessageId"] = json!("4");
    let mut wrong = media(8, 6);
    wrong["uniqueId"] = json!("other");
    let mut bot = media(9, 6);
    bot["zone"] = json!("bot");
    let t = call(&app, create(&tmp, vec![media(5, 6), reply, wrong, bot])).await;
    let req = |file| {
        json!({"action":"taskAction","id":t["id"],"op":"source","fileId":format!("42:{file}:0"),
        "accountId":"0","generation":1,"chatId":"wrong","messageId":"456"})
    };
    assert_eq!(call(&app, req(5)).await["messageId"], "5");
    assert_eq!(call(&app, req(7)).await["messageId"], "4");
    assert!(app.call(req(8)).await.is_err());
    assert!(app.call(req(9)).await.is_err());
    let calls = remote.calls.lock().unwrap();
    assert_eq!(calls.len(), 3);
    assert!(
        calls
            .iter()
            .all(|v| v["action"] == "post" && v["chatId"] == "42")
    );
}

#[tokio::test]
async fn missing_copy_recovers_once_and_only_to_its_original_directory() {
    let (tmp, remote, app) = setup();
    let t = call(&app, create(&tmp, vec![media(5, 6), media(7, 6)])).await;
    let id = t["id"].as_str().unwrap();
    let worker = tokio::spawn(app.clone().worker());
    until(|| get(&app, id).task.state == "completed").await;
    let info = json!({"action":"task","id":id});
    let recover = json!({"action":"taskAction","op":"redownload","id":id,"fileId":"42:5:0",
        "accountId":"0","generation":1,"dir":tmp.path().join("other"),"media":[media(9,99)]});
    let file = dir(&tmp).join("5.mp4");
    assert_eq!(call(&app, info.clone()).await["files"][0]["local"], "saved");
    assert!(app.call(recover.clone()).await.is_err());
    fs::write(&file, b"changed").unwrap();
    assert_eq!(
        call(&app, info.clone()).await["files"][0]["local"],
        "invalid"
    );
    assert!(app.call(recover.clone()).await.is_err());
    fs::remove_file(&file).unwrap();
    let preview = call(&app, info.clone()).await;
    assert_eq!(preview["files"][0]["local"], "missing");
    assert_eq!(preview["files"][1]["local"], "saved");
    let repair = call(&app, recover.clone()).await;
    let repair_id = repair["id"].as_str().unwrap();
    until(|| get(&app, repair_id).task.state == "completed").await;
    let batch = get(&app, repair_id);
    assert!(batch.task.repair && batch.task.rule_id.is_none());
    assert_eq!(batch.task.count, 1);
    assert_eq!(batch.files[0].id, "42:5:0");
    assert_eq!(fs::read(file).unwrap(), [5u8; 6]);
    assert_eq!(call(&app, recover).await["id"], repair_id);
    let restored = call(&app, info).await;
    assert_eq!(restored["files"][0]["replacementId"], repair_id);
    assert_eq!(restored["files"][0]["local"], "saved");
    assert_eq!(call(&app, json!({"action":"tasks"})).await["total"], 2);
    assert_eq!(remote.starts.lock().unwrap().len(), 3);
    app.stop();
    worker.await.unwrap();
}

#[tokio::test]
async fn missing_and_offline_are_not_interchangeable() {
    let (tmp, remote, app) = setup();
    let t = call(&app, create(&tmp, vec![media(3, 7)])).await;
    let id = t["id"].as_str().unwrap();
    let mut b = get(&app, id);
    b.files[0].state = "completed".into();
    b.files[0].path = "invalid-relative-location".into();
    app.db.write("0", |tx| b.save(tx)).unwrap();
    assert_eq!(
        call(&app, json!({"action":"task","id":id})).await["files"][0]["local"],
        "offline"
    );
    assert!(
        app.call(
            json!({"action":"taskAction","op":"redownload","id":id,"fileId":"42:3:0",
        "accountId":"0","generation":1})
        )
        .await
        .unwrap_err()
        .to_string()
        .contains("不可访问")
    );
    assert!(remote.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn bulk_pause_never_overrides_a_manual_hold_on_an_automatic_batch() {
    let (tmp, remote, app) = setup();
    let subscription = call(&app, rule(&tmp)).await;
    let id = subscription["id"].as_str().unwrap();
    *remote.history.lock().unwrap() = vec![post(9)];
    app.scan_step(&remote.session().unwrap(), getrule(&app, id))
        .await
        .unwrap();
    let jobs = call(&app, json!({"action":"tasks"})).await;
    let task = jobs["items"][0]["id"].as_str().unwrap();
    call(&app, json!({"action":"taskAction","id":task,"op":"pause"})).await;
    let scope = call(&app, json!({"action":"pauseScope"})).await;
    assert_eq!(scope["rules"], 1);
    assert_eq!(scope["tasks"], 0);
    call(&app, json!({"action":"pauseAll","token":scope["token"]})).await;
    assert!(get(&app, task).task.rule_held);
    call(&app, json!({"action":"restoreAll"})).await;
    let t = get(&app, task).task;
    assert!(t.paused && !t.rule_held);
    assert!(getrule(&app, id).enabled);
}

#[tokio::test]
async fn a_corrupt_local_bot_checkpoint_never_requests_another_message() {
    let (tmp, remote, app) = setup();
    let mut m = media(6, 512);
    m["zone"] = json!("bot");
    let v = call(&app, create(&tmp, vec![m])).await;
    let id = v["id"].as_str().unwrap();
    let mut b = get(&app, id);
    b.files[0].bytes = 32;
    b.files[0].hash = app::digest([6u8; 32]);
    fs::create_dir_all(dir(&tmp)).unwrap();
    fs::write(engine::temp(&dir(&tmp), &b.files[0]), [8u8; 32]).unwrap();
    app.db.write("0", |tx| b.save(tx)).unwrap();
    let worker = tokio::spawn(app.clone().worker());
    until(|| get(&app, id).task.state == "attention").await;
    let task = get(&app, id).task;
    assert!(!task.needs_entry);
    assert!(task.issue.contains("断点"));
    assert!(
        remote
            .calls
            .lock()
            .unwrap()
            .iter()
            .all(|v| v["action"] == "refreshFile")
    );
    app.stop();
    worker.await.unwrap();
}

#[tokio::test]
async fn scan_headers_are_small_and_detailed_state_survives_a_bulk_pause() {
    let (_tmp, _, app) = setup();
    let id = uid();
    let snapshot = json!({
        "form":{"kind":"channel"},
        "read":{"posts":[post(5),post(4)],"selected":["42:5"],"done":false},
        "prepared":{"selected":["42:5:0"],"positions":{"42:5":{"done":false,"cursor":"next"}}}
    });
    call(&app,json!({"action":"saveScan","id":id,"kind":"download","state":"ready","title":"测试","snapshot":snapshot})).await;
    let headers = call(&app, json!({"action":"scans","summary":true})).await;
    let first = &headers["items"][0];
    assert_eq!(first["progress"], json!({"posts":2,"selected":1,"files":1}));
    assert!(first.get("snapshot").is_none());
    let scope = call(&app, json!({"action":"pauseScope"})).await;
    call(&app, json!({"action":"pauseAll","token":scope["token"]})).await;
    let full = call(&app, json!({"action":"scans","id":id})).await;
    assert_eq!(full["items"][0]["state"], "paused");
    assert_eq!(full["items"][0]["snapshot"], snapshot);
    call(&app, json!({"action":"restoreAll"})).await;
    call(&app, json!({"action":"forgetScan","id":id})).await;
    assert!(
        app.db
            .read("0", |tx| tx.get::<V>("scanPayload", &id))
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn library_drafts_stay_out_of_download_controls() {
    let (_tmp, _, app) = setup();
    let id = uid();
    let snapshot = json!({
        "read":{"posts":[post(5)],"selected":["42:5"],"done":true},
        "imported":[],"unconfirmed":["42:5"]
    });
    call(&app, json!({"action":"saveScan","id":id,"kind":"import","state":"ready","title":"导入 · 旅行","snapshot":snapshot})).await;
    let downloads = call(
        &app,
        json!({"action":"scans","kind":"download","summary":true}),
    )
    .await;
    assert_eq!(downloads["items"], json!([]));
    assert_eq!(call(&app, json!({"action":"pauseScope"})).await["scans"], 0);
    let summary = json!({"action":"scans","summary":true,"kind":"import"});
    let header = call(&app, summary.clone()).await;
    assert_eq!(header["items"][0]["progress"]["postTitle"], "Post 5");
    assert_eq!(header["items"][0]["progress"]["unconfirmed"], 1);
    assert!(header["items"][0].get("snapshot").is_none());
    // Earlier versions saved only the channel name and selection counts.
    app.db
        .write("0", |tx| {
            let mut old: V = tx.need("scan", &id)?;
            old["progress"] = json!({"posts":1,"selected":1,"files":null});
            tx.put("scan", &id, &old)
        })
        .unwrap();
    assert_eq!(call(&app, summary).await, header);
    assert_eq!(
        call(&app, json!({"action":"scans","id":id})).await["items"][0]["snapshot"],
        snapshot
    );
}

#[tokio::test]
async fn work_index_rebuilds_and_drops_removed_and_finished_tasks() {
    let (tmp, _, app) = setup();
    let manual = call(&app, create(&tmp, vec![media(1, 7)])).await;
    let queued = call(&app, create(&tmp, vec![media(2, 7)])).await;
    assert_eq!(
        call(&app, json!({"action":"status"})).await["summary"]["pending"],
        2
    );
    for op in ["pause", "remove"] {
        call(
            &app,
            json!({"action":"taskAction","id":manual["id"],"op":op}),
        )
        .await;
    }
    assert_eq!(
        call(&app, json!({"action":"status"})).await["summary"]["pending"],
        1
    );
    let id = queued["id"].as_str().unwrap();
    app.db.write("0", |tx| tx.del("unfinished", id)).unwrap();
    let worker = tokio::spawn(app.clone().worker());
    until(|| get(&app, id).task.state == "completed").await;
    assert_eq!(
        call(&app, json!({"action":"status"})).await["summary"]["pending"],
        0
    );
    assert_eq!(
        call(&app, json!({"action":"tasks","state":"completed"})).await["total"],
        1
    );
    app.stop();
    worker.await.unwrap();
}

#[tokio::test]
async fn folder_probe_rejects_conflicts_without_creating_user_folders() {
    let (tmp, _, app) = setup();
    let root = dir(&tmp);
    fs::create_dir_all(&root).unwrap();
    let occupied = root.join("sample.txt");
    fs::write(&occupied, "original").unwrap();
    for path in [
        occupied.join("x"),
        tmp.path().join("data/cache"),
        root.join("a/../b"),
    ] {
        let result = app
            .call(json!({"action":"checkDir","accountId":"0","generation":1,"dir":path}))
            .await;
        assert!(result.is_err(), "{}", path.display());
    }
    let new = root.join("new/sub");
    let result = call(&app, json!({"action":"checkDir","dir":new})).await;
    assert_eq!(result["exists"], false);
    assert!(!new.exists());
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    assert_eq!(fs::read_to_string(occupied).unwrap(), "original");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn folder_probe_uses_parent_device_and_rejects_dangling_symlinks() {
    use std::os::unix::fs::{MetadataExt, symlink};
    let (tmp, _, app) = setup();
    let path = dir(&tmp);
    assert_eq!(
        engine::volume(&path.join("new")).unwrap(),
        tmp.path().metadata().unwrap().dev().to_string()
    );
    symlink(tmp.path().join("offline"), &path).unwrap();
    let request =
        json!({"action":"checkDir","accountId":"0","generation":1,"dir":path.join("new")});
    assert!(app.call(request).await.is_err());
    assert!(!tmp.path().join("offline").exists());
}

#[tokio::test]
async fn confirmation_separates_known_queued_and_in_batch_duplicates_and_checks_reserve() {
    let (tmp, remote, app) = setup();
    let m = media(1, 50);
    let queued = media(2, 16);
    let new = media(3, 30);
    let mut duplicate = media(4, 30);
    duplicate["uniqueId"] = new["uniqueId"].clone();
    let receipt = Receipt {
        id: "42:1:0".into(),
        size: 50,
        path: "former".into(),
        hash: "hash".into(),
        identity: "file-1:50".into(),
    };
    app.db
        .write("0", |tx| tx.put("history", "file-1:50", &receipt))
        .unwrap();
    call(&app, create(&tmp, vec![queued.clone()])).await;
    let mut input =
        json!({"action":"checkDir","dir":dir(&tmp),"media":[m,queued,new,duplicate],"dup":"skip"});
    let estimate = call(&app, input.clone()).await["estimate"].clone();
    assert_eq!(estimate["count"], 1);
    assert_eq!(estimate["bytes"], 30);
    for field in ["known", "within", "queued"] {
        assert_eq!(estimate[field], 1);
    }
    input["dup"] = json!("keep");
    let estimate = call(&app, input.clone()).await["estimate"].clone();
    assert_eq!(estimate["count"], 3);
    assert_eq!(estimate["bytes"], 110);
    input["media"] = json!([media(5, 8_000_000_000_000_000)]);
    let huge = call(&app, input).await;
    assert!(huge["estimate"]["targetShort"].as_u64().unwrap() > 0);
    assert!(remote.calls.lock().unwrap().is_empty());
    assert_eq!(call(&app, json!({"action":"tasks"})).await["total"], 1);
}
#[tokio::test]
async fn quitting_mid_download_resumes_from_the_last_saved_block_after_reopen() {
    // Hold the second read until shutdown so the worker cannot race to completion.
    struct FirstBlockOnly(Fixture);
    #[async_trait::async_trait]
    impl Remote for FirstBlockOnly {
        fn session(&self) -> Result<Session> {
            self.0.session()
        }
        fn status(&self) -> V {
            self.0.status()
        }
        async fn auth(&self, input: V) -> Result<V> {
            self.0.auth(input).await
        }
        async fn read(&self, g: u64, req: V) -> Result<V> {
            self.0.read(g, req).await
        }
        async fn chunk(&self, g: u64, f: i32, offset: i64, count: i32) -> Result<Vec<u8>> {
            if offset > 0 {
                std::future::pending::<()>().await;
            }
            self.0.chunk(g, f, offset, count).await
        }
        async fn finish(&self, _: u64, _: i32, _: i64) -> Result<()> {
            panic!("unexpected completion before shutdown")
        }
        async fn cancel(&self, _: u64, _: i32) {}
    }

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let app = App::new(root.clone(), Arc::new(FirstBlockOnly(Fixture::default()))).unwrap();
    let size = 1024 * 1024 + 137;
    let t = call(&app, create(&tmp, vec![media(5, size)])).await;
    let id = t["id"].as_str().unwrap();
    let worker = tokio::spawn(app.clone().worker());
    until(|| get(&app, id).files[0].bytes > 0).await;
    call(&app, json!({"action":"quit"})).await;
    timeout(Duration::from_secs(5), worker)
        .await
        .unwrap()
        .unwrap();
    drop(app);

    let remote = Arc::new(Fixture::default());
    let app = App::new(root, remote.clone()).unwrap();
    let saved = &get(&app, id).files[0];
    let part = engine::temp(&dir(&tmp), saved);
    let file = dir(&tmp).join("5.mp4");
    assert!(saved.bytes > 0 && saved.bytes < size);
    assert_eq!(fs::metadata(&part).unwrap().len(), saved.bytes);
    assert!(!file.exists());

    let worker = tokio::spawn(app.clone().worker());
    until(|| get(&app, id).task.state == "completed").await;
    assert_eq!(*remote.starts.lock().unwrap(), [(5, saved.bytes as i64)]);
    assert_eq!(fs::read(file).unwrap(), vec![5; size as usize]);
    assert_eq!(fs::read_dir(dir(&tmp)).unwrap().count(), 1);
    assert_eq!(call(&app, json!({"action":"tasks"})).await["total"], 1);
    app.stop();
    worker.await.unwrap();
}

#[tokio::test]
async fn paused_relocation_continues_from_a_verified_prefix_and_preserves_completed_paths() {
    let (tmp, remote, app) = setup();
    fs::create_dir_all(dir(&tmp)).unwrap();
    let v = call(&app, create(&tmp, vec![media(6, 100), media(7, 38)])).await;
    let id = v["id"].as_str().unwrap();
    let new = tmp.path().join("另一目录");
    let request = |revision| json!({"action":"taskAction","op":"relocate","revision":revision,"id":id,"dir":new,"accountId":"0","generation":1});
    assert!(app.call(request(1)).await.is_err());
    let completed = dir(&tmp).join("6.mp4");
    fs::write(&completed, [6; 100]).unwrap();
    let mut b = get(&app, id);
    b.task.paused = true;
    b.files[0].path = completed.display().to_string();
    b.files[0].state = "completed".into();
    b.files[0].bytes = 100;
    b.files[1].bytes = 11;
    b.files[1].hash = app::digest([7; 11]);
    let original = engine::temp(&dir(&tmp), &b.files[1]);
    fs::write(&original, [7; 11]).unwrap();
    app.db
        .write("0", |tx| {
            tx.del("queue", &b.files[0].id)?;
            b.save(tx)
        })
        .unwrap();
    let revision = b.task.revision;
    assert!(app.call(request(revision - 1)).await.is_err());
    assert_eq!(call(&app, request(revision)).await["copied"], 1);
    let moved = get(&app, id);
    assert!(moved.task.paused);
    assert_eq!(moved.task.saved, 1);
    assert_eq!(moved.files[0].path, completed.display().to_string());
    assert!(app.call(request(revision)).await.is_err());
    assert_eq!(fs::read(&original).unwrap(), [7; 11]);
    call(&app, json!({"action":"taskAction","op":"resume","id":id})).await;
    let worker = tokio::spawn(app.clone().worker());
    until(|| get(&app, id).task.state == "completed").await;
    assert_eq!(*remote.starts.lock().unwrap(), [(7, 11)]);
    assert_eq!(fs::read(new.join("7.mp4")).unwrap(), [7; 38]);
    assert_eq!(fs::read(completed).unwrap(), [6; 100]);
    assert_eq!(fs::read_dir(new).unwrap().count(), 1);
    app.stop();
    worker.await.unwrap();
}
#[tokio::test]
async fn bad_prefix_fails_the_whole_directory_change_until_explicit_restart() {
    let (tmp, _, app) = setup();
    fs::create_dir_all(dir(&tmp)).unwrap();
    let v = call(&app, create(&tmp, vec![media(6, 100), media(7, 38)])).await;
    let id = v["id"].as_str().unwrap();
    let mut b = get(&app, id);
    b.task.paused = true;
    for f in &mut b.files {
        f.bytes = 11;
        f.hash = app::digest([6; 11]);
        fs::write(
            engine::temp(&dir(&tmp), f),
            [f.media["fileId"].as_u64().unwrap() as u8; 11],
        )
        .unwrap();
    }
    app.db.write("0", |tx| b.save(tx)).unwrap();
    let new = tmp.path().join("另存");
    let mut input = json!({"action":"taskAction","op":"relocate","revision":b.task.revision,"id":id,"dir":new,"accountId":"0","generation":1});
    assert!(app.call(input.clone()).await.is_err());
    assert_eq!(get(&app, id).task.dir, b.task.dir);
    assert_eq!(fs::read_dir(&new).unwrap().count(), 0);
    assert_eq!(fs::read_dir(dir(&tmp)).unwrap().count(), 2);
    input["restartPartial"] = json!(true);
    call(&app, input).await;
    let job = get(&app, id);
    assert!(job.task.paused && job.files.iter().all(|f| f.bytes == 0 && f.hash.is_empty()));
    assert_eq!(fs::read_dir(dir(&tmp)).unwrap().count(), 2);
}
