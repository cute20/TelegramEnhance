use super::{model::Form, *};

fn media(id: &str, zone: &str, kind: &str) -> V {
    json!({"id":id,"chatId":"-12","messageId":id,"kind":kind,"zone":zone,
        "uniqueId":format!("file-{id}"),"name":"sample","size":100})
}

#[test]
fn an_open_draft_is_protected_during_restore_and_after_a_failed_save() {
    let mut download = Download {
        scan_id: "editing".into(),
        step: Step::Restore,
        active: Some(Request::Load),
        ..Download::default()
    };
    assert_eq!(download.active_scan(), "editing");
    download.resume_scan("editing");
    assert!(download.restore_id.is_none());
    download.resume_scan("other");
    assert!(download.restore_id.is_none());
    download.step = Step::Posts;
    download.active = None;
    download.save_failed = true;
    download.resume_scan("other");
    assert!(download.restore_id.is_none());
    download.save_failed = false;
    download.resume_scan("other");
    assert_eq!(download.restore_id.as_deref(), Some("other"));
}

#[test]
fn single_links_never_expand_to_channels_and_ranges_use_beijing_dates() -> Result<()> {
    let mut form = Form {
        source: " t.me/c/12345/12?single ".into(),
        kind: Source::Channel,
        ..Form::default()
    };
    form.normalise();
    assert!(form.kind == Source::Post);
    assert_eq!(form.source, "https://t.me/c/12345/12?single");
    form.kind = Source::Channel;
    form.source = "@travel".into();
    form.range = "new".into();
    assert!(form.bounds().is_err());
    form.from = "2024-01-01".into();
    form.to = "2024-01-01".into();
    let day = form.bounds()?;
    let mut post = json!({"date":1704038400,"text":"#Travel 山谷"});
    assert!(day.accepts(&post, "#travel 谷"));
    assert!(!day.accepts(&post, "#tra"));
    post["date"] = json!(1704038399);
    assert!(!day.accepts(&post, ""));
    post["date"] = json!(1704124800);
    assert!(!day.accepts(&post, ""));
    Ok(())
}

#[test]
fn overlapping_history_pages_preserve_the_selected_album_and_cursor() -> Result<()> {
    let mut h = History {
        channel: json!({"id":"-1"}),
        ..Default::default()
    };
    let mut page = json!({"channel":{"id":"-1"},"cursor":"C1","done":false,
        "items":[{"chatId":"-1","id":"a","title":"original"}]});
    let mut next = page.clone();
    h.append(&mut page, &Bounds::default())?;
    h.selected.insert("a".into());
    assert!(h.append(&mut next, &Bounds::default()).is_err());
    assert_eq!(h.cursor.as_deref(), Some("C1"));
    next["cursor"] = json!("C2");
    next["items"][0]["chatId"] = json!("-2");
    assert!(h.append(&mut next, &Bounds::default()).is_err());
    assert_eq!(h.cursor.as_deref(), Some("C1"));
    next["items"] = json!([{"chatId":"-1","id":"a","title":"changed"},{"chatId":"-1","id":"b"}]);
    h.append(&mut next, &Bounds::default())?;
    assert_eq!(h.posts.len(), 2);
    assert_eq!(h.wanted().next().unwrap()["title"], "original");
    Ok(())
}

#[test]
fn reply_boundaries_reject_different_threads_and_stalled_tails() -> Result<()> {
    let mut p = Progress::default();
    let kinds = ["video".to_owned()];
    let mut response = json!({"cursor":"C1","hasDiscussion":true,"threadId":"1","threadChatId":"-2",
        "tailMessageId":"108","items":[media("x","comment","video"),media("y","comment","audio")]});
    p.append(response.clone(), &kinds)?;
    assert_eq!(p.comments.len(), 1);
    response["cursor"] = json!("C2");
    assert!(p.append(response.clone(), &kinds).is_err());
    response["tailMessageId"] = json!("101");
    response["threadId"] = json!("7");
    assert!(p.append(response.clone(), &kinds).is_err());
    assert_eq!(p.pages, 1);
    response["threadId"] = json!("1");
    response["done"] = json!(true);
    p.append(response, &kinds)?;
    assert_eq!(p.comments.len(), 1);
    assert!(p.done);
    Ok(())
}

#[test]
fn resumed_selection_matches_files_by_identity_not_display_name() -> Result<()> {
    let post = json!({"chatId":"-12","id":"album","main":[media("1","main","photo"),media("2","main","video")]});
    let mut scan = Scan {
        read: History::single(post.clone()),
        ..Default::default()
    };
    scan.form.kind = Source::Channel;
    scan.form.main = vec!["photo".into()];
    scan.form.comments = vec!["video".into()];
    scan.prepared.positions.insert(
        "album".into(),
        Progress {
            comments: vec![media("3", "comment", "video")],
            done: true,
            ..Default::default()
        },
    );
    assert_eq!(scan.media(&[]).len(), 2);
    scan.prepared
        .selected
        .extend(["1".to_owned(), "3".to_owned()]);
    let mut resumed: Scan = serde_json::from_value(serde_json::to_value(scan)?)?;
    let mut changed = media("3", "comment", "video");
    changed["uniqueId"] = json!("different");
    resumed.replace_verified(
        0,
        post,
        Progress {
            comments: vec![changed, media("4", "comment", "video")],
            done: true,
            ..Default::default()
        },
    );
    assert_eq!(resumed.media(&[]).len(), 3);
    assert_eq!(resumed.prepared.selected.len(), 1);
    assert!(resumed.prepared.selected.contains("1"));
    resumed.read.selected.clear();
    resumed.retain_selection();
    assert!(resumed.prepared.selected.is_empty());
    assert!(resumed.prepared.positions.is_empty());
    Ok(())
}

#[test]
fn changed_bot_message_requires_new_selection_and_stays_within_one_bot() -> Result<()> {
    let mut bot = Bot::default();
    let mut chosen = Default::default();
    let mut page = json!({"botId":"1","items":[media("A","bot","photo")]});
    bot.receive(page.clone(), "read", &mut chosen)?;
    chosen.insert("A".into());
    bot.auto = true;
    page["botId"] = json!("2");
    assert!(bot.receive(page.clone(), "next", &mut chosen).is_err());
    assert!(chosen.contains("A"));
    page["botId"] = json!("1");
    page["items"][0]["size"] = json!(101);
    bot.receive(page, "check", &mut chosen)?;
    assert!(!bot.auto);
    assert!(chosen.is_empty());
    assert_eq!(bot.files.len(), 1);
    Ok(())
}
