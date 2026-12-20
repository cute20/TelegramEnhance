use super::*;
use std::{
    collections::VecDeque,
    sync::atomic::{AtomicU64, Ordering},
};

// The simulated wire rejects any unexpected request, including a single extra
// callback, a silent retry of a resource command or a lookup in a different chat.
#[derive(Default)]
struct Replies {
    steps: Mutex<VecDeque<(&'static str, V)>>,
    sent: Mutex<Vec<V>>,
    changed: AtomicU64,
}
impl Replies {
    fn push(&self, action: &'static str, reply: V) {
        self.steps.lock().unwrap().push_back((action, reply))
    }
    fn count(&self, action: &str) -> usize {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .filter(|q| ty(q) == action)
            .count()
    }
    fn channel(&self, role: &str) {
        self.push("getChat",json!({"@type":"chat","id":-101,"title":"My channel","type":{"@type":"chatTypeSupergroup","supergroup_id":42,"is_channel":true}}));
        self.push(
            "getSupergroup",
            json!({"@type":"supergroup","id":42,"is_channel":true,"status":{"@type":role}}),
        )
    }
    fn bot(&self, bot: i64, public: bool) {
        self.push(if public{"searchPublicChat"}else{"getChat"},json!({"@type":"chat","id":bot,"title":"Bot","type":{"@type":"chatTypePrivate","user_id":bot}}));
        self.push(
            "getUser",
            json!({"@type":"user","id":bot,"type":{"@type":"userTypeBot"}}),
        )
    }
    fn thread(&self, origin: i64) {
        self.thread_with(origin, None, json!({"reply_count":0,"last_message_id":0}));
    }
    fn thread_with(&self, origin: i64, via: Option<i64>, reply: V) {
        self.push("getMessage", message(-101, 100));
        self.push(
            "getMessageProperties",
            json!({"@type":"messageProperties","can_get_message_thread":true}),
        );
        let mut root = message(-102, 200);
        root["forward_info"] =
            json!({"origin":{"@type":"messageOriginChannel","chat_id":-101,"message_id":origin}});
        if let Some(via) = via {
            root["forward_info"]["source"] =
                json!({"@type":"forwardSource","chat_id":-101,"message_id":via});
        }
        self.push("getMessageThread",json!({"@type":"messageThreadInfo","chat_id":-102,"message_thread_id":200,"messages":[root],"reply_info":reply}));
    }
}
impl Wire for Replies {
    fn session(&self) -> Result<(String, u64)> {
        Ok(("1".into(), self.changed.load(Ordering::SeqCst)))
    }
    fn request(&self, g: u64, req: V) -> Reply<'_> {
        assert_eq!(g, 0);
        let (op, reply) = self
            .steps
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected request");
        assert_eq!(op, ty(&req));
        self.sent.lock().unwrap().push(req);
        Box::pin(async move {
            if ty(&reply) == "error" {
                bail!(TdError {
                    code: num(&reply["code"]) as i32,
                    message: text(&reply["message"]).to_owned(),
                })
            }
            if reply == "timeout" {
                bail!("请求超时")
            }
            if reply == "changed" {
                self.changed.fetch_add(1, Ordering::SeqCst);
            }
            Ok(reply)
        })
    }
}
fn fixture() -> (Arc<Replies>, Reader) {
    let wire = Arc::new(Replies::default());
    (wire.clone(), Reader::with_wire(wire))
}
fn message(chat: i64, mid: i64) -> V {
    json!({"@type":"message","id":mid,"chat_id":chat,"date":1200+mid,"is_channel_post":chat==-101,
        "sender_id":{"@type":"messageSenderUser","user_id":chat},"is_outgoing":false,
        "content":{"@type":"messageVideo","video":{"file_name":"file.mp4",
            "video":{"@type":"file","id":123,"size":704,
                "remote":{"id":"ref","unique_id":format!("video{mid}")}}}}})
}
fn page(rows: Vec<V>) -> V {
    json!({"@type":"messages","messages":rows})
}
fn outgoing(id: i64, body: &str) -> V {
    let mut m = message(42, id);
    m["is_outgoing"] = json!(true);
    m["sender_id"]["user_id"] = json!(1);
    m["content"] = json!({"@type":"messageText","text":{"text":body}});
    m
}
fn control(id: i64, label: &str) -> V {
    let mut m = message(42, id);
    m["content"] = json!({"@type":"messageText","text":{"text":"页码 1/2"}});
    m["reply_markup"] = json!({"@type":"replyMarkupInlineKeyboard","rows":[[{"text":label,
        "type":{"@type":"inlineKeyboardButtonTypeCallback","data":"bmV4dA=="}}]]});
    m
}

#[tokio::test]
async fn history_joins_members_orders_by_date_and_confirms_end() {
    let (wire, r) = fixture();
    wire.channel("chatMemberStatusMember");
    let mut a = message(-101, 99);
    let mut b = message(-101, 98);
    a["media_album_id"] = json!("9223372036854775806");
    b["media_album_id"] = a["media_album_id"].clone();
    a["content"]["caption"] = json!({"text":"#photo"});
    b["content"]["caption"] = json!({"text":"Album"});
    wire.push(
        "getChatHistory",
        page(vec![message(-101, 100), a, b, message(-101, 96)]),
    );
    let first = r
        .call(0, json!({"action":"history","chatId":"-101"}))
        .await
        .unwrap();
    assert_eq!(first["items"].as_array().unwrap().len(), 3);
    assert_eq!(first["items"][1]["messageId"], "98");
    assert_eq!(first["items"][1]["headMessageId"], "99");
    assert_eq!(first["items"][1]["messageIds"], json!(["98", "99"]));
    assert_eq!(first["items"][1]["text"], "Album\n#photo");
    assert_eq!(first["items"][1]["managed"], false);
    assert_eq!(first["items"][1]["main"][0]["kind"], "video");
    assert_eq!(first["headMessageId"], "100");
    assert_eq!(first["done"], false);
    assert!(
        r.call(
            0,
            json!({"action":"history","chatId":"-201","cursor":first["cursor"]})
        )
        .await
        .is_err()
    );
    wire.channel("chatMemberStatusMember");
    for _ in 0..2 {
        wire.push("getChatHistory", page(vec![]))
    }
    let last = r
        .call(
            0,
            json!({"action":"history","chatId":"-101","cursor":first["cursor"]}),
        )
        .await
        .unwrap();
    assert_eq!(last["done"], true);
    assert_eq!(wire.count("getChatHistory"), 3);
    assert_eq!(
        wire.sent.lock().unwrap().last().unwrap()["from_message_id"],
        96
    )
}

#[tokio::test]
async fn history_tail_album_continues_until_neighbor() {
    let (wire, r) = fixture();
    wire.channel("chatMemberStatusAdministrator");
    let mut anchor = message(-101, 55);
    anchor["media_album_id"] = json!("321");
    let mut prior = anchor.clone();
    prior["id"] = json!(53);
    wire.push("getChatHistory", page(vec![anchor]));
    wire.push("getChatHistory", page(vec![prior, message(-101, 50)]));
    let out = r
        .call(0, json!({"action":"history","chatId":"-101"}))
        .await
        .unwrap();
    assert_eq!(out["items"][0]["complete"], true);
    assert_eq!(out["items"][0]["managed"], true);
    assert_eq!(out["items"][0]["messageId"], "53");
    assert_eq!(cursor("1:channel:-101", &out["cursor"]).unwrap(), (53, 321))
}

#[tokio::test]
async fn album_cannot_be_marked_complete_across_an_unanchored_gap() {
    let (wire, r) = fixture();
    let mut m = message(-101, 70);
    m["media_album_id"] = json!("98");
    wire.push("getMessage", m);
    wire.channel("chatMemberStatusMember");
    wire.push("getChatHistory", page(vec![message(-101, 84)]));
    wire.push("getChatHistory", page(vec![message(-101, 76)]));
    wire.push("getChatHistory", page(vec![message(-101, 69)]));
    let post = r
        .call(0, json!({"action":"post","chatId":"-101","messageId":"70"}))
        .await
        .unwrap();
    assert_eq!(post["complete"], false);
    assert_eq!(post["messageIds"], json!(["70"]));
    assert_eq!(wire.count("getChatHistory"), 3)
}

#[tokio::test]
async fn channel_lists_include_archive_without_private_chats_or_duplicates() {
    let (wire, r) = fixture();
    for n in 0..2 {
        for _ in 0..2 {
            wire.push("loadChats", json!({"@type":"ok"}));
        }
        wire.push("getChats", json!({"@type":"chats","chat_ids":[42,-101]}));
        if n == 0 {
            wire.push(
                "getChat",
                json!({"@type":"chat","id":42,"type":{"@type":"chatTypePrivate","user_id":42}}),
            );
            wire.channel("chatMemberStatusCreator");
        }
    }
    let out = r.call(0, json!({"action":"channels"})).await.unwrap();
    assert_eq!(out["items"].as_array().unwrap().len(), 1);
    assert_eq!(out["items"][0]["id"], "-101");
    assert_eq!(out["items"][0]["managed"], true);
    assert_eq!(out["partial"], true);
    assert_eq!(wire.count("getChat"), 2)
}

#[test]
fn live_photo_uses_the_largest_still_and_a_distinct_video_identity() {
    let mut m = message(-101, 30);
    let video = m["content"]["video"].clone();
    let mut f = video["video"].clone();
    f["remote"]["unique_id"] = json!("still");
    f["id"] = json!(124);
    let mut small = f.clone();
    small["id"] = json!(125);
    m["content"] = json!({"@type":"messagePhoto","video":video,
        "photo":{"sizes":[{"width":1080,"height":1080,"photo":f},{"width":100,"height":100,"photo":small}]}});
    let out = media::map(&m, "main").unwrap();
    assert_eq!(out.len(), 2);
    assert_eq!(out[0]["kind"], "photo");
    assert_eq!(out[0]["fileId"], 124);
    assert_eq!(out[0]["thumbnail"], true);
    assert_eq!(out[1]["kind"], "video");
    assert_eq!(out[1]["fileId"], 123);
    assert_ne!(out[0]["id"], out[1]["id"]);
}

#[tokio::test]
async fn expired_bot_reference_needs_exact_remote_identity() {
    let (wire, r) = fixture();
    let m = message(42, 21);
    let media = &media::map(&m, "bot").unwrap()[0];
    let q = json!({"action":"refreshFile","media":media,"forceRemote":true});
    wire.bot(42, false);
    wire.push(
        "getRemoteFile",
        message(42, 22)["content"]["video"]["video"].clone(),
    );
    assert!(r.call(0, q.clone()).await.is_err());
    let mut file = m["content"]["video"]["video"].clone();
    file["id"] = json!(777);
    wire.bot(42, false);
    wire.push("getRemoteFile", file);
    let out = r.call(0, q).await.unwrap();
    assert_eq!(out["fileId"], 777);
    assert_eq!(out["uniqueId"], media["uniqueId"]);
    assert_eq!(wire.count("sendMessage"), 0)
}

#[tokio::test]
async fn unsupported_media_is_not_silent_success() {
    let (wire, r) = fixture();
    let mut m = message(-101, 50);
    m["content"]["video"]["video"]["remote"]["unique_id"] = V::Null;
    wire.push("getMessage", m);
    wire.channel("chatMemberStatusCreator");
    let out = r
        .call(0, json!({"action":"post","chatId":"-101","messageId":"50"}))
        .await
        .unwrap();
    assert_eq!(out["complete"], false);
    assert_eq!(out["main"], json!([]));
    assert_eq!(wire.count("getMessageThread"), 0)
}
#[tokio::test]
async fn links_are_never_broadened_to_a_channel() {
    let (_, r) = fixture();
    for source in [
        "https://t.me/channel/123",
        "https://t.me/+invite",
        "https://user@t.me/channel",
        "https://t.me/addlist",
    ] {
        assert!(
            r.call(0, json!({"action":"resolve","source":source}))
                .await
                .is_err()
        )
    }
    for source in [
        "https://t.me/channel/123?comment=99",
        "https://t.me/channel/123?thread=99",
        "https://t.me/channel/123/22",
        "http://t.me/c/123/22",
    ] {
        assert!(
            r.call(0, json!({"action":"post","source":source}))
                .await
                .is_err()
        )
    }
}

#[tokio::test]
async fn library_invites_only_resolve_a_managed_channel() {
    for (source, role) in [
        (
            "https://t.me/+Example_Ab-12",
            "chatMemberStatusAdministrator",
        ),
        (
            "https://telegram.me/joinchat/Example_Xy",
            "chatMemberStatusCreator",
        ),
    ] {
        let (wire, r) = fixture();
        wire.push(
            "checkChatInviteLink",
            json!({
                "@type":"chatInviteLinkInfo","chat_id":-101,"accessible_for":0,
                "type":{"@type":"inviteLinkChatTypeChannel"}
            }),
        );
        wire.channel(role);
        let channel = r
            .call(
                0,
                json!({"action":"resolve","source":source,"libraryPreview":true}),
            )
            .await
            .unwrap();
        assert_eq!(channel["id"], "-101");
        assert_eq!(channel["managed"], true);
        assert!(!channel.to_string().contains("Example_"));
        let sent = wire.sent.lock().unwrap();
        assert_eq!(sent.len(), 3);
        assert_eq!(sent[0]["invite_link"], source);
        assert_eq!(sent[1]["chat_id"], -101);
    }
}

#[tokio::test]
async fn invite_preview_rejects_temporary_access_non_channels_and_non_admins() {
    let input =
        json!({"action":"resolve","source":"https://t.me/+Example_Ab-12","libraryPreview":true});
    for (kind, chat, seconds, hint) in [
        ("inviteLinkChatTypeChannel", 0, 0, "尚未加入"),
        ("inviteLinkChatTypeChannel", -101, 30, "尚未加入"),
        ("inviteLinkChatTypeSupergroup", -101, 0, "不属于频道"),
        ("inviteLinkChatTypeChannel", -101, 0, "管理此频道"),
    ] {
        let (wire, r) = fixture();
        wire.push(
            "checkChatInviteLink",
            json!({
                "@type":"chatInviteLinkInfo","chat_id":chat,"accessible_for":seconds,
                "type":{"@type":kind}
            }),
        );
        if hint == "管理此频道" {
            wire.channel("chatMemberStatusMember");
        }
        let err = r.call(0, input.clone()).await.unwrap_err().to_string();
        assert!(err.contains(hint));
        assert!(!err.contains("Example_"));
    }
}

#[tokio::test]
async fn invite_preview_rejects_special_urls_and_never_echoes_invalid_links() {
    let (wire, r) = fixture();
    let preview = |source: &str| json!({"action":"resolve","source":source,"libraryPreview":true});
    for source in [
        "https://t.me/+",
        "https://t.me/+123456789",
        "https://t.me/joinchat/Example/other",
        "https://t.me/+Example?start=hidden",
        "https://example.com/+Example",
        "https://t.me/+Example#hidden",
    ] {
        assert!(r.call(0, preview(source)).await.is_err());
    }
    assert!(wire.sent.lock().unwrap().is_empty());
    let source = "https://t.me/+Example_Ab-12";
    for (code, message, hint) in [
        (400, "INVITE_HASH_EXPIRED", "过期"),
        (429, "FLOOD_WAIT_9", "FLOOD_WAIT_9"),
    ] {
        wire.push(
            "checkChatInviteLink",
            json!({"@type":"error","code":code,"message":format!("{message} {source}")}),
        );
        let err = r.call(0, preview(source)).await.unwrap_err().to_string();
        assert!(err.contains(hint));
        assert!(!err.contains("Example_"));
    }
}

/// Private channel identifiers can exceed the signed 32-bit range. Pass the
/// original link to TDLib and preserve its full chat and message IDs.
#[tokio::test]
async fn private_post_link_is_resolved_exactly_without_scanning_channel() {
    let (wire, r) = fixture();
    let link = std::env::var("TE_TEST_PRIVATE_POST")
        .unwrap_or_else(|_| "https://t.me/c/3000000001/200".into());
    let (channel, seq) = link
        .strip_prefix("https://t.me/c/")
        .unwrap()
        .split_once('/')
        .unwrap();
    let group = channel.parse::<i64>().unwrap();
    let cid = -1_000_000_000_000i64 - group;
    let mid = seq.parse::<i64>().unwrap() << 20;
    let mut post = message(cid, mid);
    post["is_channel_post"] = json!(true);
    wire.push(
        "getMessageLinkInfo",
        json!({"@type":"messageLinkInfo","chat_id":cid,"is_public":false,"message":post}),
    );
    wire.push("getChat",json!({"@type":"chat","id":cid,"title":"Private channel","type":{"@type":"chatTypeSupergroup","supergroup_id":group,"is_channel":true}}));
    wire.push("getSupergroup",json!({"@type":"supergroup","id":group,"is_channel":true,"status":{"@type":"chatMemberStatusMember"}}));
    let out = r
        .call(0, json!({"action":"post","source":link}))
        .await
        .unwrap();
    assert_eq!(out["chatId"], cid.to_string());
    assert_eq!(out["messageId"], mid.to_string());
    assert_eq!(out["main"][0]["chatId"], cid.to_string());
    assert_eq!(out["complete"], true);
    assert_eq!(wire.count("getChatHistory"), 0);
    assert_eq!(wire.sent.lock().unwrap()[0]["url"], link);
}

#[tokio::test]
async fn discussion_identity_excludes_roots_and_text_advances_baseline() {
    let (wire, r) = fixture();
    let post = json!({"id":"-101:post:100","chatId":"-101","messageId":"100","messageIds":["100"]});
    wire.thread(100);
    let mut msg = message(-102, 209);
    msg["content"] = json!({"@type":"messageText","text":{"text":"hello"}});
    wire.push(
        "getMessageThreadHistory",
        page(vec![msg, message(-102, 208), message(-102, 200)]),
    );
    let page1 = r
        .call(0, json!({"action":"comments","post":post}))
        .await
        .unwrap();
    assert_eq!(page1["headMessageId"], "209");
    assert_eq!(page1["tailMessageId"], "208");
    assert_eq!(page1["done"], false);
    assert_eq!(page1["items"].as_array().unwrap().len(), 1);
    assert_eq!(page1["items"][0]["messageId"], "208");
    assert_eq!(page1["items"][0]["threadId"], "200");
    wire.thread(999);
    assert!(
        r.call(
            0,
            json!({"action":"comments","post":post,"cursor":page1["cursor"]})
        )
        .await
        .is_err()
    );
    wire.thread(100);
    wire.push("getMessageThreadHistory", page(vec![message(-103, 199)]));
    assert!(
        r.call(
            0,
            json!({"action":"comments","post":post,"cursor":page1["cursor"]})
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn repost_discussion_uses_last_hop_and_truncated_pages_cannot_close_it() {
    let (wire, r) = fixture();
    let mut q = json!({"action":"comments","post":{"id":"-101:post:100","chatId":"-101","messageId":"100","messageIds":["100"]}});
    let reply = json!({"reply_count":2,"last_message_id":207});
    wire.thread_with(100, Some(998), reply.clone());
    assert!(r.call(0, q.clone()).await.is_err());
    wire.thread_with(999, Some(100), reply.clone());
    wire.push("getMessageThreadHistory", page(vec![message(-102, 207)]));
    let first = r.call(0, q.clone()).await.unwrap();
    assert_eq!(first["headMessageId"], "207");
    q["cursor"] = first["cursor"].clone();
    wire.thread_with(999, Some(100), reply.clone());
    for _ in 0..2 {
        wire.push("getMessageThreadHistory", page(vec![]));
    }
    assert!(r.call(0, q.clone()).await.is_err());
    wire.thread_with(999, Some(100), reply.clone());
    wire.push("getMessageThreadHistory", page(vec![message(-102, 204)]));
    let second = r.call(0, q.clone()).await.unwrap();
    q["cursor"] = second["cursor"].clone();
    wire.thread_with(999, Some(100), reply);
    for _ in 0..2 {
        wire.push("getMessageThreadHistory", page(vec![]));
    }
    assert_eq!(r.call(0, q).await.unwrap()["done"], true);
}

#[tokio::test]
async fn ephemeral_file_cannot_be_previewed_or_downloaded() {
    let (wire, r) = fixture();
    let mut m = message(-101, 50);
    m["content"]["video"]["thumbnail"] = json!({"file":{"id":22,"size":4}});
    let expected = &media::map(&m, "main").unwrap()[0];
    m["self_destruct_type"] = json!({"@type":"messageSelfDestructTypeImmediately"});
    for action in ["thumbnail", "refreshFile"] {
        wire.push("getMessage", m.clone());
        assert!(
            r.call(0, json!({"action":action,"media":expected}))
                .await
                .is_err()
        );
    }
    assert_eq!(wire.count("downloadFile"), 0);
}

#[test]
fn corrupt_boundaries_fail_closed() {
    assert!(decode_page(json!({"@type":"messages"}), -101, 0, 50).is_err());
    assert!(
        decode_page(
            page(vec![message(-101, 55), message(-101, 56)]),
            -101,
            0,
            50
        )
        .is_err()
    );
    assert!(decode_page(page(vec![message(-101, 42)]), -101, 42, 50).is_err());
    assert!(cursor("123", &json!(encode("1234", 2, 3))).is_err());
}
#[tokio::test]
async fn stale_session_and_changed_files_cannot_be_downloaded() {
    let (wire, r) = fixture();
    let m = message(-101, 55);
    let file = &media::map(&m, "main").unwrap()[0];
    let mut replaced = m.clone();
    replaced["content"]["video"]["video"]["size"] = json!(705);
    wire.push("getMessage", replaced);
    let q = json!({"action":"refreshFile","media":file});
    assert!(r.call(0, q.clone()).await.is_err());
    wire.push("getMessage", json!("changed"));
    assert!(r.call(0, q.clone()).await.is_err());
    assert!(r.call(0, q).await.is_err());
    assert_eq!(wire.count("getMessage"), 2);
}

#[tokio::test]
async fn thumbnails_use_verified_preview_never_original_file_id() {
    let (wire, r) = fixture();
    let mut m = message(-101, 55);
    m["content"]["video"]["thumbnail"] = json!({"file":{"id":22,"size":4}});
    let file = &media::map(&m, "main").unwrap()[0];
    wire.push("getMessage", m);
    wire.push(
        "downloadFile",
        json!({"id":22,"size":4,"local":{"is_downloading_completed":true}}),
    );
    wire.push("readFilePart", json!({"data":"/9j/AA=="}));
    let result = r
        .call(0, json!({"action":"thumbnail","media":file}))
        .await
        .unwrap();
    assert_eq!(result["dataUrl"], "data:image/jpeg;base64,/9j/AA==");
    assert_eq!(wire.sent.lock().unwrap()[1]["file_id"], 22)
}

fn photo_size(id: i32, edge: u32, bytes: u32) -> V {
    json!({"width":edge, "height":edge, "photo":{"id":id, "size":bytes,
        "remote":{"unique_id":format!("image-{id}")}}})
}

#[tokio::test]
async fn photo_viewer_selects_a_larger_bounded_preview_only_on_request() {
    let (wire, r) = fixture();
    let mut m = message(-101, 55);
    m["content"] = json!({"@type":"messagePhoto","photo":{"sizes":[
        photo_size(9, 2048, 300_000),
        photo_size(8, 1281, 4),
        photo_size(7, 1280, 4),
        photo_size(6, 640, 4),
        photo_size(5, 160, 4)
    ]}});
    let mut file = media::map(&m, "main").unwrap().remove(0);
    assert_eq!(file["fileId"], 9);
    assert_eq!(file["thumbnail"], true);
    // Only the current, verified message decides which preview is available.
    file["thumbnail"] = json!(false);
    file["fileId"] = json!(999);
    for (large, id) in [(false, 6), (true, 7)] {
        wire.push("getMessage", m.clone());
        wire.push(
            "downloadFile",
            json!({"id":id,"size":4,"local":{"is_downloading_completed":true}}),
        );
        wire.push("readFilePart", json!({"data":"/9j/AA=="}));
        let result = r
            .call(0, json!({"action":"thumbnail","media":file,"large":large}))
            .await
            .unwrap();
        assert_eq!(result["dataUrl"], "data:image/jpeg;base64,/9j/AA==");
        let sent = wire.sent.lock().unwrap();
        assert_eq!(sent[sent.len() - 2]["file_id"], id);
        assert_eq!(sent[sent.len() - 1]["file_id"], id);
    }
}

#[tokio::test]
async fn previews_skip_oversize_files_and_original_ids_including_live_photos() {
    let (wire, r) = fixture();
    let mut m = message(-101, 55);
    let video = m["content"]["video"].clone();
    m["content"] = json!({"@type":"messagePhoto","video":video,"photo":{"sizes":[
        photo_size(10, 1200, 4),
        photo_size(10, 1000, 4),
        photo_size(123, 800, 4),
        photo_size(8, 640, 2_097_153),
        photo_size(7, 320, 0)
    ]}});
    let file = media::map(&m, "main").unwrap().remove(0);
    assert_eq!(file["thumbnail"], false);
    let request = json!({"action":"thumbnail","media":file,"large":true});
    wire.push("getMessage", m.clone());
    assert!(r.call(0, request.clone()).await.is_err());
    assert_eq!(wire.count("downloadFile"), 0);

    m["content"]["photo"]["sizes"]
        .as_array_mut()
        .unwrap()
        .push(photo_size(6, 160, 4));
    assert_eq!(media::map(&m, "main").unwrap()[0]["thumbnail"], true);
    wire.push("getMessage", m);
    wire.push(
        "downloadFile",
        json!({"id":6,"size":4,"local":{"is_downloading_completed":true}}),
    );
    wire.push("readFilePart", json!({"data":"/9j/AA=="}));
    assert!(r.call(0, request).await.is_ok());
    assert_eq!(wire.sent.lock().unwrap()[2]["file_id"], 6);

    let mut m = message(-101, 56);
    m["content"]["video"]["thumbnail"] = json!({"file":{"id":123,"size":4}});
    let file = media::map(&m, "main").unwrap().remove(0);
    assert_eq!(file["thumbnail"], false);
    wire.push("getMessage", m);
    assert!(
        r.call(0, json!({"action":"thumbnail","media":file,"large":true}))
            .await
            .is_err()
    );
    assert_eq!(wire.count("downloadFile"), 1);
}

#[tokio::test]
async fn bot_only_clicks_verified_explicit_button_once_across_timeout() {
    let (wire, r) = fixture();
    wire.bot(42, false);
    let footer = control(36, "下一页（2/2）");
    wire.push(
        "getChatHistory",
        page(vec![
            footer.clone(),
            message(42, 34),
            outgoing(30, "secret"),
            message(42, 29),
        ]),
    );
    let first = r
        .call(0, json!({"action":"bot","source":"42"}))
        .await
        .unwrap();
    assert_eq!(first["hasNext"], true);
    assert_eq!(first["items"].as_array().unwrap().len(), 1);
    assert!(!first.to_string().contains("secret"));
    assert!(!first.to_string().contains("bmV4dA=="));
    assert_eq!(wire.count("getCallbackQueryAnswer"), 0);
    wire.bot(42, false);
    wire.push("getChatHistory", page(vec![footer.clone()]));
    wire.push("getMessage", footer.clone());
    wire.push("getCallbackQueryAnswer", json!("timeout"));
    let q = json!({"action":"bot","step":"next","source":"42","token":first["token"]});
    let pending = r.call(0, q.clone()).await.unwrap();
    assert_eq!(pending["waiting"], true);
    wire.bot(42, false);
    assert!(r.call(0, q).await.is_err());
    wire.bot(42, false);
    wire.push("getChatHistory", page(vec![footer.clone()]));
    wire.push("getMessage", footer);
    let checked = r
        .call(
            0,
            json!({"action":"bot","step":"check","source":"42","token":first["token"]}),
        )
        .await
        .unwrap();
    assert_eq!(checked["waiting"], true);
    assert_eq!(checked["token"], pending["token"]);
    assert_eq!(wire.count("getCallbackQueryAnswer"), 1);
}

#[tokio::test]
async fn bot_edited_control_rechecks_media_even_if_keyboard_stays_the_same() {
    let (wire, r) = fixture();
    let mut original = message(42, 36);
    original["reply_markup"] = control(36, "下一页")["reply_markup"].clone();
    let mut changed = original.clone();
    changed["content"]["video"]["video"]["remote"]["unique_id"] = json!("replacement");
    wire.bot(42, false);
    wire.push(
        "getChatHistory",
        page(vec![original.clone(), outgoing(30, "request")]),
    );
    let first = r
        .call(0, json!({"action":"bot","source":"42"}))
        .await
        .unwrap();
    assert_eq!(first["controlMessageId"], "36");
    let next = json!({"action":"bot","source":"42","step":"next","token":first["token"]});
    // A stale page cannot authorize a click on an already-edited message.
    wire.bot(42, false);
    wire.push("getChatHistory", page(vec![changed.clone()]));
    wire.push("getMessage", changed.clone());
    assert!(r.call(0, next.clone()).await.is_err());
    assert_eq!(wire.count("getCallbackQueryAnswer"), 0);

    wire.bot(42, false);
    wire.push("getChatHistory", page(vec![original.clone()]));
    wire.push("getMessage", original);
    wire.push(
        "getCallbackQueryAnswer",
        json!({"@type":"callbackQueryAnswer"}),
    );
    let mut res = r.call(0, next).await.unwrap();
    for _ in 0..2 {
        wire.bot(42, false);
        wire.push("getChatHistory", page(vec![changed.clone()]));
        wire.push("getMessage", changed.clone());
        let check = json!({"action":"bot","step":"check","source":"42","token":res["token"]});
        res = r.call(0, check).await.unwrap();
        if res["waiting"] == true {
            tokio::time::sleep(Duration::from_secs(res["waitSeconds"].as_u64().unwrap())).await;
        }
    }
    assert_eq!(res["replacedMessageId"], "36");
    assert_eq!(res["items"][0]["id"], first["items"][0]["id"]);
    assert_eq!(res["items"][0]["uniqueId"], "replacement");
    for expected in [&first["items"][0], &res["items"][0]] {
        wire.bot(42, false);
        wire.push("getMessage", changed.clone());
        let read = json!({"action":"refreshFile","media":expected});
        let result = r.call(0, read).await;
        assert_eq!(result.is_ok(), expected["uniqueId"] == "replacement");
    }
    assert_eq!(wire.count("getCallbackQueryAnswer"), 1);
    assert_eq!(wire.count("sendMessage"), 0);
}

#[tokio::test]
async fn group_wait_is_enforced_before_the_first_click_and_after_reloading() {
    let (wire, r) = fixture();
    let mut batch = message(42, 35);
    batch["content"] = json!({"@type":"messageText","text":{"text":"当前批次发送完成"}});
    for _ in 0..2 {
        wire.bot(42, false);
        wire.push(
            "getChatHistory",
            page(vec![
                control(36, "查看下一组（2/2）"),
                batch.clone(),
                message(42, 34),
                outgoing(30, "request"),
            ]),
        );
        let first = r
            .call(0, json!({"action":"bot","source":"42"}))
            .await
            .unwrap();
        assert_eq!(first["hasNext"], true);
        assert_eq!(first["items"].as_array().unwrap().len(), 1);
        assert!(first["waitSeconds"].as_u64().unwrap() > 55);
        wire.bot(42, false);
        assert!(
            r.call(
                0,
                json!({"action":"bot","step":"next","source":"42","token":first["token"]})
            )
            .await
            .is_err()
        );
    }
    assert_eq!(wire.count("getCallbackQueryAnswer"), 0)
}

#[tokio::test]
async fn older_bot_controls_are_not_reused_as_current_page_actions() {
    let (wire, r) = fixture();
    wire.bot(42, false);
    wire.push(
        "getChatHistory",
        page(vec![
            message(42, 39),
            control(36, "下一页"),
            message(42, 34),
            outgoing(29, "old"),
        ]),
    );
    let out = r
        .call(0, json!({"action":"bot","source":"42"}))
        .await
        .unwrap();
    assert_eq!(out["hasNext"], false);
    assert_eq!(out["items"].as_array().unwrap().len(), 1);
    assert_eq!(out["items"][0]["messageId"], "39");
}
#[tokio::test]
async fn mixed_or_paid_callbacks_are_never_followed() {
    let (wire, r) = fixture();
    for label in [
        "下一页并支付",
        "删除后查看下一页",
        "Next premium",
        "上一页",
        "充值 👉",
    ] {
        wire.bot(42, false);
        wire.push(
            "getChatHistory",
            page(vec![
                control(16, label),
                message(42, 15),
                outgoing(14, "request"),
            ]),
        );
        let out = r
            .call(0, json!({"action":"bot","source":"42"}))
            .await
            .unwrap();
        assert_eq!(out["hasNext"], false)
    }
    assert_eq!(wire.count("getCallbackQueryAnswer"), 0)
}
#[tokio::test]
async fn bot_recovery_checks_original_identity_and_never_resends() {
    let (wire, r) = fixture();
    let q = json!({"action":"bot","source":"42","step":"recover","entry":"https://t.me/samplebot?start=demo"});
    wire.bot(42, false);
    wire.bot(43, true);
    assert!(r.call(0, q.clone()).await.is_err());
    assert_eq!(wire.count("sendMessage"), 0);
    wire.bot(42, false);
    wire.bot(42, true);
    wire.push("getChatHistory", page(vec![message(42, 10)]));
    wire.push("sendMessage", json!("timeout"));
    let out = r.call(0, q.clone()).await.unwrap();
    assert_eq!(out["waiting"], true);
    assert!(!out.to_string().contains("demo"));
    wire.bot(42, false);
    assert!(
        r.call(
            0,
            json!({"action":"bot","source":"42","step":"recover","entry":"different request"})
        )
        .await
        .is_err()
    );
    wire.bot(42, false);
    wire.bot(42, true);
    wire.push("getChatHistory", page(vec![message(42, 10)]));
    let check = r.call(0, q).await.unwrap();
    assert_eq!(check["waiting"], true);
    assert_eq!(wire.count("sendMessage"), 1)
}

#[tokio::test]
async fn bot_entry_validation_and_read_do_not_send_commands() {
    let (wire, r) = fixture();
    let q = json!({"action":"bot","source":"42","step":"resolve","entry":"https://t.me/samplebot?start=demo"});
    wire.bot(42, false);
    wire.bot(43, true);
    assert!(r.call(0, q.clone()).await.is_err());
    wire.bot(42, false);
    wire.bot(42, true);
    let out = r.call(0, q).await.unwrap();
    assert_eq!(out["botId"], "42");
    assert!(!out.to_string().contains("demo"));
    wire.bot(42, false);
    assert!(
        r.call(
            0,
            json!({"action":"bot","source":"42","step":"resolve","entry":"/start"})
        )
        .await
        .is_err()
    );
    wire.bot(42, true);
    wire.push(
        "getChatHistory",
        page(vec![message(42, 50), outgoing(48, "/start wrong")]),
    );
    let read = json!({"action":"bot","step":"read","source":"https://t.me/samplebot?start=other","entry":"ignored"});
    assert!(r.call(0, read.clone()).await.is_err());
    wire.bot(42, true);
    wire.push(
        "getChatHistory",
        page(vec![message(42, 50), outgoing(48, "/start other")]),
    );
    let out = r.call(0, read).await.unwrap();
    assert_eq!(out["items"].as_array().unwrap().len(), 1);
    assert_eq!(wire.count("sendMessage"), 0);
    assert_eq!(wire.count("getCallbackQueryAnswer"), 0);
}

#[tokio::test]
async fn opening_a_different_request_cannot_leak_into_an_old_receipt() {
    let (wire, r) = fixture();
    wire.bot(42, false);
    wire.push("getChatHistory", page(vec![message(42, 20)]));
    wire.push("sendMessage", json!("timeout"));
    let pending = r
        .call(
            0,
            json!({"action":"bot","step":"recover","source":"42","entry":"original"}),
        )
        .await
        .unwrap();
    wire.bot(42, false);
    wire.push(
        "getChatHistory",
        page(vec![message(42, 40), outgoing(39, "other")]),
    );
    let fresh = r
        .call(0, json!({"action":"bot","source":"42","step":"read"}))
        .await
        .unwrap();
    assert_eq!(fresh["items"][0]["messageId"], "40");
    wire.bot(42, false);
    assert!(
        r.call(
            0,
            json!({"action":"bot","source":"42","step":"check","token":pending["token"]})
        )
        .await
        .is_err()
    );
    assert_eq!(wire.count("sendMessage"), 1);
}

#[tokio::test]
async fn missing_discussion_cannot_end_a_started_scan() {
    let (wire, r) = fixture();
    let mut q = json!({"action":"comments","post":{"id":"-101:post:100","chatId":"-101","messageId":"100","messageIds":["100"]},"cursor":""});
    for _ in 0..2 {
        wire.push("getMessage", message(-101, 100));
        wire.push(
            "getMessageProperties",
            json!({"@type":"messageProperties","can_get_message_thread":false}),
        );
    }
    let out = r.call(0, q.clone()).await.unwrap();
    assert_eq!(out["done"], true);
    assert_eq!(out["hasDiscussion"], false);
    q["cursor"] = json!("nonempty");
    assert!(r.call(0, q).await.is_err());
}
