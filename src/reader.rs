//! Account-scoped, bounded metadata reads. Never join a chat to probe a link.
use crate::telegram::{TdError, Telegram};
use anyhow::{Context, Result, bail, ensure};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use serde_json::{Value as V, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use url::Url;

mod bot;
mod media;
mod posts;

type Reply<'a> = Pin<Box<dyn Future<Output = Result<V>> + Send + 'a>>;

/// The small test seam lets the exact production request and pagination paths run offline.
trait Wire: Send + Sync {
    fn session(&self) -> Result<(String, u64)>;
    fn request(&self, generation: u64, request: V) -> Reply<'_>;
}
impl Wire for Telegram {
    fn session(&self) -> Result<(String, u64)> {
        Telegram::session(self)
    }
    fn request(&self, generation: u64, request: V) -> Reply<'_> {
        Box::pin(self.query(generation, request))
    }
}

pub struct Reader {
    wire: Arc<dyn Wire>,
    bots: Mutex<bot::Sessions>,
}
struct Read<'a> {
    reader: &'a Reader,
    account: String,
    generation: u64,
}
impl Reader {
    pub fn new(tg: Arc<Telegram>) -> Self {
        Self::with_wire(tg)
    }
    fn with_wire(wire: Arc<dyn Wire>) -> Self {
        Self {
            wire,
            bots: Default::default(),
        }
    }
    pub async fn call(&self, generation: u64, input: V) -> Result<V> {
        let (account, actual) = self.wire.session()?;
        ensure!(
            generation == actual && !account.is_empty(),
            "Telegram 会话已更改，请重新读取"
        );
        let r = Read {
            reader: self,
            account,
            generation,
        };
        let result = match text(&input["action"]) {
            "channels" => r.channels().await,
            "resolve" => {
                r.resolve(source(&input)?, input["libraryPreview"] == true)
                    .await
            }
            "history" => r.history(&input).await,
            "post" => r.post(&input).await,
            "comments" => r.comments(&input).await,
            "thumbnail" => r.thumbnail(&input["media"], input["large"] == true).await,
            "refreshFile" => {
                r.refresh(&input["media"], input["forceRemote"] == true)
                    .await
            }
            "bot" => r.bot(&input).await,
            _ => bail!("未知的 Telegram 读取操作"),
        };
        r.current()?;
        result
    }
}
fn text(v: &V) -> &str {
    v.as_str().unwrap_or_default()
}
fn ty(v: &V) -> &str {
    text(&v["@type"])
}
fn num(v: &V) -> i64 {
    v.as_i64()
        .or_else(|| v.as_str()?.parse().ok())
        .unwrap_or_default()
}
fn id(v: &V) -> Result<i64> {
    let n = num(v);
    ensure!(
        n != 0 && v.as_str().is_none_or(|s| s == n.to_string()),
        "消息或聊天标识无效"
    );
    Ok(n)
}
fn positive(v: &V) -> Result<i64> {
    let n = id(v)?;
    ensure!(n > 0, "消息标识无效");
    Ok(n)
}
fn album(m: &V) -> i64 {
    num(&m["media_album_id"])
}
fn source(input: &V) -> Result<&str> {
    let s = text(&input["source"]).trim();
    ensure!(
        !s.is_empty() && s.len() <= 2048 && !s.chars().any(char::is_control),
        "请填写有效来源"
    );
    Ok(s)
}
fn telegram_url(raw: &str) -> Result<Url> {
    let u = Url::parse(raw).ok().context("请输入完整的 Telegram 链接")?;
    ensure!(
        u.scheme() == "https"
            && matches!(u.host_str(), Some("t.me" | "telegram.me"))
            && u.port().is_none()
            && u.username().is_empty()
            && u.password().is_none()
            && u.fragment().is_none(),
        "仅接受 https://t.me 或 https://telegram.me 链接"
    );
    Ok(u)
}
fn check_name(name: &str) -> Result<&str> {
    ensure!(
        (3..=64).contains(&name.len())
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && !matches!(
                name.to_ascii_lowercase().as_str(),
                "joinchat" | "addlist" | "share" | "proxy"
            ),
        "请填写用户名或聊天 ID，不会自动加入邀请链接"
    );
    Ok(name)
}
fn message_ok(m: &V, chat: i64) -> Result<i64> {
    ensure!(
        ty(m) == "message"
            && !ty(&m["content"]).is_empty()
            && num(&m["chat_id"]) == chat
            && chat != 0
            && m["sending_state"].is_null()
            && m["scheduling_state"].is_null(),
        "消息归属或发送状态无法确认"
    );
    positive(&m["id"])
}
fn chat_history(chat: i64, from: i64, offset: i32, limit: usize) -> V {
    json!({"@type":"getChatHistory","chat_id":chat,"from_message_id":from,"offset":offset,"limit":limit,"only_local":false})
}
fn decode_page(mut raw: V, chat: i64, from: i64, limit: usize) -> Result<Vec<V>> {
    ensure!(ty(&raw) == "messages", "Telegram 没有返回可验证的消息页");
    let V::Array(items) = raw["messages"].take() else {
        bail!("缺少消息列表，不会标记为已读完")
    };
    ensure!(items.len() <= limit, "消息页超出请求范围");
    let mut last = i64::MAX;
    let mut result = Vec::with_capacity(items.len());
    for m in items {
        let mid = message_ok(&m, chat)?;
        ensure!(
            mid < last && (from == 0 || mid <= from),
            "消息页顺序或读取范围发生变化，请重试"
        );
        last = mid;
        if mid != from {
            result.push(m)
        }
    }
    ensure!(
        last == i64::MAX || !result.is_empty(),
        "消息页没有推进，保留原位置"
    );
    Ok(result)
}

/// The cursor also pins the original discussion mapping. A token for a different
/// chat/account/thread, or a later page on a changed discussion, must never advance it.
fn cursor(scope: &str, raw: &V) -> Result<(i64, i64)> {
    if raw.is_null() || raw.as_str() == Some("") {
        return Ok((0, 0));
    }
    let token = text(raw);
    ensure!(token.len() <= 1024, "分页标识过长");
    let pos = URL_SAFE_NO_PAD
        .decode(token)
        .ok()
        .and_then(|b| serde_json::from_slice::<(String, i64, i64)>(&b).ok())
        .context("分页位置无效，请重新读取")?;
    ensure!(
        scope == pos.0 && pos.1 > 0,
        "账号、来源或讨论串已经改变，请从首页重新读取"
    );
    Ok((pos.1, pos.2))
}
fn encode(scope: &str, from: i64, skip_album: i64) -> String {
    URL_SAFE_NO_PAD.encode(json!([scope, from, skip_album]).to_string())
}

impl Read<'_> {
    fn current(&self) -> Result<()> {
        let (account, g) = self.reader.wire.session()?;
        ensure!(
            self.account == account && self.generation == g,
            "Telegram 会话已更改，请重新读取"
        );
        Ok(())
    }
    async fn ask(&self, q: V) -> Result<V> {
        self.current()?;
        let v = self.reader.wire.request(self.generation, q).await?;
        self.current()?;
        Ok(v)
    }
    async fn message(&self, chat: i64, mid: i64) -> Result<V> {
        let m = self
            .ask(json!({"@type":"getMessage","chat_id":chat,"message_id":mid}))
            .await?;
        ensure!(message_ok(&m, chat)? == mid, "返回的消息与原消息不一致");
        Ok(m)
    }
    async fn chat(&self, id: i64) -> Result<V> {
        let c = self.ask(json!({"@type":"getChat","chat_id":id})).await?;
        ensure!(ty(&c) == "chat" && num(&c["id"]) == id, "无法核对原会话");
        Ok(c)
    }
    async fn lookup(&self, s: &str) -> Result<V> {
        if let Ok(n) = s.parse::<i64>() {
            ensure!(n != 0, "聊天 ID 无效");
            return self.chat(n).await;
        }
        let username = check_name(s.strip_prefix('@').unwrap_or(s))?;
        let c = self
            .ask(json!({"@type":"searchPublicChat","username":username}))
            .await?;
        ensure!(ty(&c) == "chat" && num(&c["id"]) != 0, "找不到可访问的聊天");
        Ok(c)
    }
    async fn page(&self, q: V) -> Result<Vec<V>> {
        let read = |v| {
            decode_page(
                v,
                num(&q["chat_id"]),
                num(&q["from_message_id"]),
                num(&q["limit"]) as usize,
            )
        };
        let mut rows = read(self.ask(q.clone()).await?)?;
        if rows.is_empty() {
            // A short page isn't EOF and one transient empty response isn't conclusive.
            rows = read(self.ask(q.clone()).await?)?;
        }
        Ok(rows)
    }
    async fn channel(&self, c: &V) -> Result<V> {
        self.channel_info(c, false).await
    }
    async fn channel_info(&self, c: &V, require_admin: bool) -> Result<V> {
        ensure!(
            ty(&c["type"]) == "chatTypeSupergroup" && c["type"]["is_channel"] == true,
            "请使用频道，不能选择群组或私聊"
        );
        let cid = id(&c["id"])?;
        let gid = positive(&c["type"]["supergroup_id"])?;
        let g = self
            .ask(json!({"@type":"getSupergroup","supergroup_id":gid}))
            .await?;
        ensure!(
            ty(&g) == "supergroup" && num(&g["id"]) == gid && g["is_channel"] == true,
            "无法确认频道身份"
        );
        let role = ty(&g["status"]);
        let managed = matches!(
            role,
            "chatMemberStatusCreator" | "chatMemberStatusAdministrator"
        );
        if require_admin {
            ensure!(
                managed
                    && !(role == "chatMemberStatusCreator" && g["status"]["is_member"] == false),
                "请使用已加入并管理此频道的账号，或选择其他频道。"
            );
        }
        let public = g["usernames"]["active_usernames"]
            .as_array()
            .and_then(|a| a.first())
            .and_then(V::as_str)
            .filter(|s| !s.is_empty());
        let joined = role == "chatMemberStatusMember"
            || (role == "chatMemberStatusRestricted" && g["status"]["is_member"] == true);
        ensure!(
            !role.is_empty()
                && role != "chatMemberStatusBanned"
                && (managed || joined || public.is_some()),
            "当前账号没有该频道的读取权限"
        );
        Ok(
            json!({"id":cid.to_string(),"title":c["title"],"managed":managed,"username":public,"linked":g["has_linked_chat"]}),
        )
    }
    async fn preview_invite(&self, source: &str) -> Result<V> {
        // Checking a link never joins, sends a join request or starts a subscription.
        let info = match self
            .ask(json!({"@type":"checkChatInviteLink","invite_link":source}))
            .await
        {
            Ok(info) => info,
            Err(error) => {
                if let Some(td) = error.downcast_ref::<TdError>() {
                    if matches!(td.code, 400 | 404) && td.retry_after().is_none() {
                        bail!("邀请链接无效或已过期，请更换链接，或直接选择你管理的频道。");
                    }
                    return Err(error);
                }
                bail!("无法核对邀请链接，请检查连接，或直接选择你管理的频道。");
            }
        };
        ensure!(ty(&info) == "chatInviteLinkInfo", "无法确认邀请链接信息。");
        ensure!(
            ty(&info["type"]) == "inviteLinkChatTypeChannel",
            "此邀请链接不属于频道，请选择你管理的频道。"
        );
        // A public or temporarily accessible chat can have a nonzero ID
        // without the user being a member. Always confirm the current role.
        ensure!(
            num(&info["chat_id"]) != 0 && num(&info["accessible_for"]) == 0,
            "当前账号尚未加入此频道。请切换到管理该频道的账号，应用不会自动加入。"
        );
        let chat = self.chat(id(&info["chat_id"])?).await?;
        self.channel_info(&chat, true).await
    }
    async fn resolve(&self, source: &str, library_preview: bool) -> Result<V> {
        let chat = if source.contains('/') {
            let u = telegram_url(source)?;
            let name = u.path().trim_matches('/');
            if library_preview
                && let Some(hash) = name
                    .strip_prefix('+')
                    .or_else(|| name.strip_prefix("joinchat/"))
            {
                ensure!(
                    u.query().is_none()
                        && !hash.is_empty()
                        && hash
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                        && !(name.starts_with('+') && hash.bytes().all(|b| b.is_ascii_digit())),
                    "请填写完整的频道邀请链接。"
                );
                return self.preview_invite(source).await;
            }
            ensure!(
                u.query().is_none() && !name.contains('/'),
                "这是主帖或特殊链接，请改用指定主帖"
            );
            self.lookup(check_name(name)?).await?
        } else {
            self.lookup(source).await?
        };
        self.channel(&chat).await
    }
    async fn channels(&self) -> Result<V> {
        let mut items = Vec::new();
        let mut seen = HashSet::new();
        let mut partial = false;
        let mut readable = false;
        let deadline = Instant::now() + Duration::from_secs(25);
        for name in ["chatListMain", "chatListArchive"] {
            let list = json!({"@type":name});
            let mut end = false;
            for _ in 0..2 {
                if let Err(e) = self
                    .ask(json!({"@type":"loadChats","chat_list":list,"limit":100}))
                    .await
                {
                    if let Some(t) = e.downcast_ref::<TdError>() {
                        if t.code == 429 {
                            return Err(e);
                        }
                        end = t.code == 404;
                    }
                    break;
                }
            }
            partial |= !end;
            let chats = self
                .ask(json!({"@type":"getChats","chat_list":list,"limit":200}))
                .await;
            let chats = match chats {
                Ok(c) => c,
                Err(e) => {
                    if e.downcast_ref::<TdError>().is_some_and(|e| e.code == 429) {
                        return Err(e);
                    }
                    partial = true;
                    continue;
                }
            };
            let ids = chats["chat_ids"]
                .as_array()
                .context("频道列表不完整，请刷新")?;
            readable = true;
            partial |= ids.len() >= 200;
            for raw in ids {
                if Instant::now() >= deadline {
                    partial = true;
                    break;
                }
                let cid = id(raw)?;
                if !seen.insert(cid) {
                    continue;
                }
                let read = async {
                    let c = self.chat(cid).await?;
                    if c["type"]["is_channel"] != true {
                        return Ok(None);
                    }
                    self.channel(&c).await.map(Some)
                }
                .await;
                match read {
                    Ok(Some(item)) => items.push(item),
                    Ok(None) => {}
                    Err(e) => {
                        if e.downcast_ref::<TdError>()
                            .is_some_and(|err| err.code == 429)
                        {
                            return Err(e);
                        }
                        partial = true
                    }
                }
            }
        }
        ensure!(readable, "无法获取聊天列表，请检查连接或手动输入来源");
        Ok(json!({"items":items,"partial":partial}))
    }
}

#[cfg(test)]
mod tests;
