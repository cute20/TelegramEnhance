use super::*;
use std::{collections::VecDeque, sync::Mutex};
use tempfile::TempDir;

type Reply = (&'static str, Result<Value>);
#[derive(Default)]
struct Wire(Mutex<VecDeque<Reply>>);

#[async_trait::async_trait]
impl Remote for Wire {
    fn session(&self) -> Result<Session> {
        Ok(("fixture".into(), 1))
    }
    fn status(&self) -> Value {
        unreachable!()
    }
    async fn auth(&self, _: Value) -> Result<Value> {
        unreachable!()
    }
    async fn read(&self, _: u64, v: Value) -> Result<Value> {
        let mut expected = self.0.lock().unwrap();
        let (kind, reply) = expected.pop_front().expect("unexpected extra request");
        assert_eq!(v["action"], kind);
        reply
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

struct Case {
    tmp: TempDir,
    wire: Arc<Wire>,
    app: Arc<App>,
    session: Session,
}
impl Case {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let wire = Arc::new(Wire::default());
        let app = App::new(tmp.path().join("state"), wire.clone()).unwrap();
        Self {
            tmp,
            session: wire.session().unwrap(),
            app,
            wire,
        }
    }
    fn reply(&self, kind: &'static str, v: Value) {
        self.wire.0.lock().unwrap().push_back((kind, Ok(v)))
    }
    fn denied(&self) {
        self.wire.0.lock().unwrap().push_back((
            "comments",
            Err(crate::telegram::TdError {
                code: 403,
                message: "READ_FORBIDDEN".into(),
            }
            .into()),
        ));
    }
    fn rule(&self, kind: &str) -> Value {
        json!({"name":"示例","source":"test","kind":kind,"range":"all","enabled":true,
            "main":["video"],"comments":["video"],"dir":self.tmp.path().join("output"),"dup":"skip"})
    }
    fn current(&self) -> Rule {
        self.app
            .db
            .read("fixture", |tx| tx.list::<Rule>("rule"))
            .unwrap()
            .pop()
            .unwrap()
    }
    fn queued(&self) -> Vec<i64> {
        let batches = self
            .app
            .db
            .read("fixture", |tx| tx.list::<Batch>("batch"))
            .unwrap();
        let mut ids: Vec<_> = batches
            .iter()
            .flat_map(|b| b.files.iter())
            .map(|f| message_id(&f.media["messageId"]))
            .collect();
        ids.sort();
        ids
    }
    async fn save(&self, v: &Value) -> Result<Value> {
        self.app
            .rule_api(
                &self.session,
                &json!({"action":"saveRule","operationId":uid(),"rule":v}),
            )
            .await
    }
    async fn action(&self, op: &str) -> Result<Value> {
        let r = self.current();
        self.app
            .rule_api(
                &self.session,
                &json!({"action":"ruleAction","op":op,"id":r.id,"revision":r.revision}),
            )
            .await
    }
    async fn scan(&self) {
        self.app
            .scan_step(&self.session, self.current())
            .await
            .unwrap();
        assert!(self.wire.0.lock().unwrap().is_empty());
    }
    fn due(&self, key: &str) {
        let r = self.current();
        self.app
            .db
            .write("fixture", |tx| {
                let mut row: Review = tx.need(&r.reviews(), key)?;
                row.next_at = 1;
                r.put_review(tx, key, &row)
            })
            .unwrap();
    }
}
fn media(id: i64, kind: &str, date: i64) -> Value {
    json!({"id":id.to_string(),"messageId":id.to_string(),"fileId":id,
        "uniqueId":format!("unique-{id}"),"size":15,"kind":kind,"date":date,"chatId":"42"})
}
fn post(id: i64) -> Value {
    json!({"id":format!("p{id}"),"chatId":"42","messageId":id.to_string(),"main":[media(id,"video",1)],
        "complete":true,"channelTitle":"测试","text":"测试","date":1})
}
fn page(items: Vec<Value>) -> Value {
    let head = items.first().map(|v| v["messageId"].clone());
    json!({"done":true,"headMessageId":head,"threadId":"15","threadChatId":"99","hasDiscussion":true,"items":items})
}

#[test]
fn filter_matches_whole_hashtags_and_plain_keyword_fragments_together() {
    let text = "假期推荐 #旅行社 #Video_2";
    assert!(!matches_filter(text, "#旅行"));
    assert!(!matches_filter(text, "#video"));
    assert!(matches_filter(text, "旅行 #VIDEO_2 推荐"));
    assert!(matches_filter("看 #旅行，#摄影", "#摄影 #旅行"));
    assert!(!matches_filter("看#旅行", "#旅行"));
    assert!(!matches_filter(text, "旅行 #video_2 另一个"));
}

#[tokio::test]
async fn removed_caption_tag_stops_replies_until_the_post_matches_again() {
    let c = Case::new();
    let mut rule = c.rule("channel");
    rule["filter"] = json!("#旅行");
    rule["main"] = json!([]);
    let mut original = post(1);
    original["text"] = json!("假期 #旅行");
    let mut edited = original.clone();
    edited["text"] = json!("假期 #旅行社");
    c.reply("resolve", json!({"id":"42"}));
    c.save(&rule).await.unwrap();
    c.reply("history", page(vec![original.clone()]));
    c.scan().await;
    c.reply("post", edited);
    c.scan().await;
    assert!(c.queued().is_empty());
    let r = c.current();
    let row: Review = c
        .app
        .db
        .read("fixture", |tx| tx.need(&r.reviews(), "p1"))
        .unwrap();
    assert!(row.next_at > now() + 60);
    assert_eq!(row.post["text"], "假期 #旅行社");
    c.due("p1");
    c.reply("post", original);
    c.reply("comments", page(vec![media(5, "video", 1)]));
    c.scan().await;
    assert_eq!(c.queued(), [5]);
}

#[tokio::test]
async fn manual_check_reports_only_its_page_and_persists_across_automatic_reads() {
    let c = Case::new();
    let mut rule = c.rule("channel");
    rule["comments"] = json!([]);
    c.reply("resolve", json!({"id":"42"}));
    c.save(&rule).await.unwrap();
    let pending = c.action("check").await.unwrap();
    assert_eq!(pending["checkPending"], true);
    assert!(c.action("check").await.is_err());
    c.reply(
        "history",
        json!({"headMessageId":"2","items":[post(2)],"done":false,"cursor":"next"}),
    );
    c.scan().await;
    let result = c.app.present(&c.session, &c.current().id).unwrap();
    assert_eq!(result["checkPending"], false);
    let report = &result["lastCheck"];
    assert_eq!(report["scope"], "head");
    assert_eq!(report["posts"], 1);
    assert_eq!(report["newFiles"], 1);
    assert_eq!(report["more"], true);
    c.reply("history", page(vec![post(1)]));
    c.scan().await;
    let later = c.app.present(&c.session, &c.current().id).unwrap();
    assert_eq!(later["lastCheck"], *report);
    assert_eq!(later["checked"], 2);
}

#[tokio::test]
async fn channel_check_prefers_new_posts_over_routine_comment_polling() {
    let c = Case::new();
    c.reply("resolve", json!({"id":"42"}));
    c.save(&c.rule("channel")).await.unwrap();
    c.reply("history", page(vec![post(1)]));
    c.scan().await;
    c.action("check").await.unwrap();
    c.reply("history", page(vec![post(2), post(1)]));
    c.scan().await;
    let report = c.current().last_check.unwrap();
    assert_eq!(report.scope, "head");
    assert_eq!(report.posts, 1);
    assert_eq!(report.new_files, 1);
    c.reply("comments", page(vec![media(8, "video", 1)]));
    c.scan().await;
    assert_eq!(c.queued(), [1, 2, 8]);
}

#[tokio::test]
async fn rename_and_manual_actions_cannot_bypass_a_telegram_cooldown() {
    let c = Case::new();
    c.reply("post", post(1));
    c.save(&c.rule("post")).await.unwrap();
    c.action("check").await.unwrap();
    c.reply("post", post(1));
    c.wire.0.lock().unwrap().push_back((
        "comments",
        Err(crate::telegram::TdError {
            code: 429,
            message: "FLOOD_WAIT_600".into(),
        }
        .into()),
    ));
    c.scan().await;
    let r = c.current();
    assert!(r.next_at > now() + 500);
    let mut edit = c.app.present(&c.session, &r.id).unwrap();
    assert_eq!(edit["rateLimited"], true);
    assert_eq!(edit["lastCheck"]["scope"], "post");
    assert!(!text(&edit["lastCheck"], "issue").is_empty());
    edit["name"] = json!("新名称");
    let updated = c.save(&edit).await.unwrap();
    assert_eq!(updated["nextAt"], r.next_at);
    assert!(c.action("check").await.is_err());
    c.action("pause").await.unwrap();
    assert_eq!(c.action("enable").await.unwrap()["nextAt"], r.next_at);
}

#[tokio::test]
async fn conflicts_distinguish_aliases_overlap_and_a_duplicate_restore() {
    let c = Case::new();
    let mut rule = c.rule("channel");
    rule["filter"] = json!("旅行 #Video");
    c.reply("resolve", json!({"id":"42"}));
    c.save(&rule).await.unwrap();
    c.action("pause").await.unwrap();
    let archived = c.action("archive").await.unwrap();
    rule["source"] = json!("other-alias");
    rule["filter"] = json!("#VIDEO   旅行");
    rule["dir"] = json!(format!("{}/", text(&rule, "dir").to_uppercase()));
    c.reply("resolve", json!({"id":"42"}));
    let active = c.save(&rule).await.unwrap();
    let exact = c
        .app
        .rule_api(&c.session, &json!({"action":"rules","candidate":archived}))
        .await
        .unwrap();
    assert_eq!(exact["exact"]["id"], active["id"]);
    let restore = json!({"action":"ruleAction","id":archived["id"],"revision":archived["revision"],"op":"restore"});
    assert!(c.app.rule_api(&c.session, &restore).await.is_err());
    let still_archived = c.app.present(&c.session, text(&archived, "id")).unwrap();
    assert_eq!(still_archived["state"], "archived");
    rule["main"] = json!([]);
    c.reply("resolve", json!({"id":"42"}));
    let overlap = c
        .app
        .rule_api(&c.session, &json!({"action":"rules","candidate":rule}))
        .await
        .unwrap();
    assert_eq!(overlap["overlaps"][0]["id"], active["id"]);
    assert!(overlap["exact"].is_null());
    rule["comments"] = json!(["photo"]);
    c.reply("resolve", json!({"id":"42"}));
    let disjoint = c
        .app
        .rule_api(&c.session, &json!({"action":"rules","candidate":rule}))
        .await
        .unwrap();
    assert_eq!(disjoint["overlaps"], json!([]));
}

#[tokio::test]
async fn paused_rebinding_never_retargets_a_source() {
    let c = Case::new();
    let mut rule = c.rule("channel");
    rule["enabled"] = json!(false);
    c.reply("resolve", json!({"id":"42","title":"测试"}));
    let mut edit = c.save(&rule).await.unwrap();
    edit["filter"] = json!("new");
    c.reply("resolve", json!({"id":"43","title":"同名"}));
    assert!(c.save(&edit).await.is_err());
    assert_eq!(c.current().chat_id, "42");

    let c = Case::new();
    rule["kind"] = json!("post");
    c.reply("post", post(1));
    c.save(&rule).await.unwrap();
    for (key, value) in [
        ("messageId", "2"),
        ("id", "different_album"),
        ("chatId", "43"),
    ] {
        let mut changed = post(1);
        changed[key] = json!(value);
        c.reply("post", changed);
        assert!(c.action("enable").await.is_err());
        assert!(!c.current().enabled);
        assert_eq!(c.current().post_id, "1");
    }
}

#[tokio::test]
async fn main_only_post_edits_do_not_require_a_discussion_or_replay_the_main_attachment() {
    let c = Case::new();
    let mut rule = c.rule("post");
    rule["comments"] = json!([]);
    c.reply("post", post(3));
    let mut edit = c.save(&rule).await.unwrap();
    edit["main"] = json!(["video", "photo"]);
    c.reply("post", post(3));
    c.save(&edit).await.unwrap();
    c.reply("post", post(3));
    c.scan().await;
    assert!(c.queued().is_empty());
}

#[tokio::test]
async fn forbidden_discussion_does_not_freeze_a_channel_and_manual_recheck_clears_it() {
    let c = Case::new();
    let mut rule = c.rule("channel");
    rule["main"] = json!([]);
    c.reply("resolve", json!({"id":"42"}));
    c.save(&rule).await.unwrap();
    c.reply("history", page(vec![post(2), post(1)]));
    c.scan().await;
    c.denied();
    c.scan().await;
    assert!(c.current().next_at <= now() + 1);
    c.reply("comments", page(vec![media(22, "video", 1)]));
    c.scan().await;
    assert_eq!(c.queued(), [22]);
    assert!(!c.current().issue.is_empty());
    assert_eq!(c.app.summary(&c.session).unwrap()["attention"], 1);
    let issues = json!({"action":"rules","issuesOnly":true});
    let active = c.app.rule_api(&c.session, &issues).await.unwrap();
    assert_eq!(active["items"][0]["id"], c.current().id);
    assert_eq!(active["items"][0]["sourceIssue"], true);
    c.action("check").await.unwrap();
    c.reply("comments", page(vec![media(11, "video", 1)]));
    c.scan().await;
    assert_eq!(c.queued(), [11, 22]);
    assert!(c.current().issue.is_empty());
    assert_eq!(
        c.app.rule_api(&c.session, &issues).await.unwrap()["items"],
        json!([])
    );
}

#[tokio::test]
async fn confirmed_main_is_saved_even_if_reading_replies_fails() {
    let c = Case::new();
    c.reply("post", post(1));
    c.save(&c.rule("post")).await.unwrap();
    c.reply("post", post(1));
    c.denied();
    c.scan().await;
    assert_eq!(c.queued(), [1]);
    c.action("check").await.unwrap();
    c.reply("post", post(1));
    c.reply("comments", page(vec![media(12, "video", 1)]));
    c.scan().await;
    assert_eq!(c.queued(), [1, 12]);
}

#[tokio::test]
async fn future_edit_keeps_thread_progress_and_excludes_old_media_in_new_types() {
    let c = Case::new();
    let mut rule = c.rule("channel");
    rule["main"] = json!([]);
    c.reply("resolve", json!({"id":"42"}));
    let mut edit = c.save(&rule).await.unwrap();
    c.reply("history", page(vec![post(5)]));
    c.scan().await;
    c.reply("comments", page(vec![media(20, "video", 1)]));
    c.scan().await;
    edit["comments"] = json!(["video", "photo"]);
    c.reply("resolve", json!({"id":"42"}));
    c.reply("history", page(vec![post(5)]));
    c.save(&edit).await.unwrap();
    let changed = c.current().added_after["photo"];
    c.due("p5");
    c.reply("history", page(vec![post(5)]));
    c.scan().await;
    c.reply(
        "comments",
        page(vec![
            media(23, "photo", changed + 1),
            media(22, "photo", changed - 1),
            media(21, "video", changed - 1),
            media(20, "video", 1),
        ]),
    );
    c.scan().await;
    assert_eq!(c.queued(), [20, 21, 23]);
}

#[test]
fn previous_subscription_and_review_schema_remains_loadable() {
    let r: Rule = serde_json::from_value(
        json!({"id":"r","epoch":2,"enabled":true,"kind":"post","postId":"3","chatId":"42"}),
    )
    .unwrap();
    let v:Review=serde_json::from_value(json!({"post":post(3),"next_at":300,"reason":"", "head":0,"boundary":20,"thread":"99:15","cursor":"","initial":false})).unwrap();
    assert!(r.added_after.is_empty() && r.post_key.is_empty() && !v.manual);
    assert_eq!(v.boundary, 20);
    assert_eq!(r.reviews(), "reviews-r-2");
}

#[test]
fn temporary_failures_stay_automatic_but_persistent_identity_errors_need_review() {
    let temporary = crate::telegram::TdError {
        code: 503,
        message: "SERVICE_UNAVAILABLE".into(),
    };
    assert_eq!(scan_error(&temporary.into(), 70), (300, false));
    assert_eq!(scan_error(&anyhow::anyhow!("网络超时"), 70), (300, false));
    assert!(scan_error(&anyhow::anyhow!("讨论串已改变，请核对来源"), 3).1);
}

#[tokio::test]
async fn changing_media_types_must_not_rebind_the_old_discussion() {
    let c = Case::new();
    let mut rule = c.rule("post");
    rule["main"] = json!([]);
    rule["range"] = json!("new");
    c.reply("post", post(1));
    c.reply("comments", page(vec![media(22, "video", 1)]));
    let mut edit = c.save(&rule).await.unwrap();
    edit["comments"] = json!(["video", "photo"]);
    c.reply("post", post(1));
    let mut changed = page(vec![media(24, "photo", 1)]);
    changed["threadId"] = json!("disturbance");
    c.reply("comments", changed);
    assert!(c.save(&edit).await.is_err());
    assert_eq!(c.current().initial_thread, "99:15");
    assert_eq!(c.current().boundary, 22);
}
