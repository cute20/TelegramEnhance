//! Only explicit next-page and confirmed recovery requests have side effects.
//! The web client gets an opaque receipt, never the callback payload or request text.
use super::*;
use regex::Regex;
use sha2::{Digest, Sha256};
use std::sync::LazyLock;
use uuid::Uuid;

const GROUP_INTERVAL: Duration = Duration::from_secs(60);
const SETTLE: Duration = Duration::from_secs(5);
const RECEIPT_WAIT: Duration = Duration::from_secs(120);

pub(super) struct Target {
    pub(super) id: i64,
    title: String,
}

pub(super) fn owned(m: &V, cid: i64) -> bool {
    cid > 0
        && message_ok(m, cid).is_ok()
        && m["is_outgoing"] == false
        && m["is_channel_post"] != true
        && ty(&m["sender_id"]) == "messageSenderUser"
        && num(&m["sender_id"]["user_id"]) == cid
        && m["self_destruct_type"].is_null()
        && m["ephemeral_content"].is_null()
        && m["self_destruct_in"].as_f64().unwrap_or_default() <= 0.
}

fn link(raw: &str) -> Result<(String, Option<String>)> {
    let raw = raw.trim();
    let full;
    let s = if raw.starts_with("t.me/") || raw.starts_with("telegram.me/") {
        full = format!("https://{raw}");
        full.as_str()
    } else {
        raw
    };
    if !s.contains('/') {
        return Ok((s.to_string(), None));
    }
    let u = telegram_url(s)?;
    let name = check_name(u.path().trim_matches('/'))?;
    let mut q = u.query_pairs();
    let entry = if let Some((k, p)) = q.next() {
        ensure!(
            k == "start"
                && q.next().is_none()
                && (1..=64).contains(&p.len())
                && p.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')),
            "只接受原机器人的有效 start 链接"
        );
        Some(format!("/start {p}"))
    } else {
        None
    };
    Ok((name.to_string(), entry))
}
fn recovery_text(raw: &str) -> Result<(Option<String>, String)> {
    let s = raw.trim();
    ensure!(
        !s.is_empty() && s.chars().count() <= 4096 && !s.chars().any(char::is_control),
        "请提供单行原始资源口令"
    );
    if s.contains("://") || s.starts_with("t.me/") || s.starts_with("telegram.me/") {
        let (name, entry) = link(s)?;
        return Ok((
            Some(name),
            entry.context("请使用包含 start 参数的原资源链接")?,
        ));
    }
    ensure!(
        !s.starts_with('/')
            || s.strip_prefix("/start ")
                .is_some_and(|v| !v.trim().is_empty()),
        "请填写完整的原始口令，不能使用首页或其他机器人指令"
    );
    Ok((None, s.to_string()))
}

#[derive(Clone, PartialEq, Eq)]
struct Button {
    mid: i64,
    label: String,
    payload: String,
    group: bool,
}
fn keyboard(m: &V) -> Result<Option<Button>> {
    static NEXT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)^\s*(?:[➡→➜➔▶»›>⏭⏩👉️]\s*)*(?:(?:查看|获取|獲取|加载|載入)?(?:下一?[页頁组組批套辑輯集]|继续获取|繼續獲取|继续加载|繼續載入)|next(?:\s+(?:page|group|batch))?)\s*(?:[（(【\[]?\s*(\d+)\s*/\s*(\d+)\s*[）)】\]]?)?\s*[➡→➜➔▶»›>⏭⏩👉️]*\s*$"
    ).unwrap()
    });
    static PAGE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)(?:当前页|當前頁|页码|頁碼|第|page)\s*[:：]?\s*(\d+)\s*(?:页|頁)?\s*/\s*(\d+)",
        )
        .unwrap()
    });
    let markup = &m["reply_markup"];
    if ty(markup) != "replyMarkupInlineKeyboard" {
        return Ok(None);
    }
    let rows = markup["rows"].as_array().context("机器人键盘不完整")?;
    let current = PAGE
        .captures(media::caption(m))
        .and_then(|cap| Some((cap[1].parse::<u64>().ok()?, cap[2].parse::<u64>().ok()?)));
    let mut next = None;
    for row in rows {
        for b in row.as_array().context("机器人按钮信息不完整")? {
            let t = &b["type"];
            if ty(t) != "inlineKeyboardButtonTypeCallback" {
                continue;
            }
            let label = text(&b["text"]).trim();
            let payload = text(&t["data"]);
            let captures = NEXT.captures(label);
            let arrow = matches!(
                label,
                "→" | "➡" | "➡️" | "➜" | "▶" | "»" | "›" | ">" | ">>" | "⏭" | "⏩" | "👉"
            );
            let numbered =
                current.is_some_and(|(n, total)| n < total && label.parse::<u64>() == Ok(n + 1));
            if captures.is_none() && !arrow && !numbered {
                continue;
            }
            if let Some(cap) = captures
                && let (Some(i), Some(t)) = (cap.get(1), cap.get(2))
            {
                let target = i.as_str().parse::<u64>().ok();
                let count = t.as_str().parse::<u64>().ok();
                ensure!(
                    matches!((target,count),(Some(a),Some(b)) if a>1&&a<=b&&current.is_none_or(|(n,total)|n==a-1&&total==b)),
                    "翻页按钮页码不一致，请确认机器人当前回复"
                );
            }
            ensure!(
                current.is_none_or(|(n, total)| n > 0 && n < total),
                "回复已经到达末页，不能再点击下一页"
            );
            ensure!(
                next.is_none(),
                "存在多个下一页按钮，请先在机器人中切换到目标页"
            );
            ensure!(
                !payload.is_empty() && payload.len() <= 256 && STANDARD.decode(payload).is_ok(),
                "机器人按钮数据不完整"
            );
            next = Some(Button {
                mid: positive(&m["id"])?,
                label: label.to_string(),
                payload: payload.to_string(),
                group: label.contains(['组', '組', '批']) || label.to_lowercase().contains("group"),
            })
        }
    }
    Ok(next)
}

fn footer(m: &V) -> bool {
    static END: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)(?:文件夹内容发送完成|文件全部获取成功|全部文件发送完毕|已经是最后一页|没有更多(?:文件|资源|媒体)|没有下一页|last page|no more files)"
    ).unwrap()
    });
    END.is_match(media::caption(m))
}

#[derive(Default, Clone)]
struct Page {
    head: i64,
    lower: i64,
    outgoing: Option<[u8; 32]>,
    next: Option<Button>,
    items: Vec<V>,
    warning: Option<String>,
    replaced_message: Option<i64>,
}
impl Page {
    fn has_media(&self, mid: i64) -> bool {
        let id = mid.to_string();
        self.items.iter().any(|item| item["messageId"] == id)
    }
    fn media_changed(&self, mid: i64, current: &[V]) -> bool {
        let id = mid.to_string();
        let mut old = self.items.iter().filter(|item| item["messageId"] == id);
        for item in current {
            let Some(prior) = old.next() else {
                return true;
            };
            if ["id", "uniqueId", "kind", "size"]
                .iter()
                .any(|key| item[*key] != prior[*key])
            {
                return true;
            }
        }
        old.next().is_some()
    }
    fn digest(&self) -> [u8; 32] {
        let mut sha = Sha256::new();
        sha.update(self.head.to_le_bytes());
        sha.update(self.replaced_message.unwrap_or_default().to_le_bytes());
        if let Some(button) = &self.next {
            sha.update(button.mid.to_le_bytes());
            sha.update(&button.payload);
            sha.update(&button.label);
        }
        for file in &self.items {
            sha.update(text(&file["id"]));
            sha.update(text(&file["uniqueId"]));
            sha.update(text(&file["kind"]));
            sha.update(num(&file["size"]).to_le_bytes());
        }
        sha.finalize().into()
    }
}
#[derive(Clone)]
enum Phase {
    Ready,
    // A sent request or callback is never automatically replayed, even on timeout.
    Pending {
        request: Option<[u8; 32]>,
        observed: Option<([u8; 32], Instant)>,
    },
}
#[derive(Clone)]
struct Session {
    generation: u64,
    token: String,
    previous: Option<String>,
    page: Page,
    phase: Phase,
    updated: Instant,
    sent: Instant,
    earliest: Instant,
}
#[derive(Default)]
pub(super) struct Sessions(HashMap<i64, Session>);
impl Session {
    fn pending(&self) -> bool {
        matches!(self.phase, Phase::Pending { .. })
    }
    fn response(&self, target: &Target) -> V {
        let waiting = self.pending();
        let next = self.page.next.as_ref().filter(|_| !waiting);
        let left = self
            .earliest
            .saturating_duration_since(Instant::now())
            .as_secs_f64()
            .ceil() as u64;
        let mut out = json!({"botId":target.id.to_string(),"title":target.title,"token":self.token,"items":if waiting {&[][..]}else{self.page.items.as_slice()},
            "hasNext":next.is_some(),"waiting":waiting,"waitSeconds":if waiting{SETTLE.as_secs()}else{left}});
        if let Some(button) = next {
            out["nextLabel"] = json!(button.label);
            if self.page.has_media(button.mid) {
                out["controlMessageId"] = json!(button.mid.to_string());
            }
        }
        if !waiting && let Some(mid) = self.page.replaced_message {
            out["replacedMessageId"] = json!(mid.to_string());
        }
        if waiting && self.sent.elapsed() >= RECEIPT_WAIT {
            out["timedOut"] = json!(true);
            out["warning"] = json!("等待机器人回复超时，已停止翻页。稍后可再次核对，不会重发。");
        } else if waiting {
            out["warning"] = json!("等待原机器人回复。只能核对本次结果，不会重复发送。")
        } else if let Some(w) = &self.page.warning {
            out["warning"] = json!(w)
        }
        out
    }
}

impl Read<'_> {
    async fn checked_command(&self, cid: i64, raw: &str) -> Result<String> {
        let (name, command) = recovery_text(raw)?;
        if let Some(username) = name {
            ensure!(
                self.bot_target(&username).await?.id == cid,
                "资源入口不属于原机器人"
            );
        }
        Ok(command)
    }

    pub(super) async fn bot_target(&self, raw: &str) -> Result<Target> {
        let (s, _) = link(raw)?;
        let chat = self.lookup(&s).await?;
        let cid = positive(&chat["id"])?;
        ensure!(
            ty(&chat["type"]) == "chatTypePrivate" && num(&chat["type"]["user_id"]) == cid,
            "仅支持与原机器人的私聊"
        );
        let user = self.ask(json!({"@type":"getUser","user_id":cid})).await?;
        ensure!(
            ty(&user) == "user" && num(&user["id"]) == cid && ty(&user["type"]) == "userTypeBot",
            "该会话不属于可核对的机器人"
        );
        Ok(Target {
            id: cid,
            title: text(&chat["title"]).chars().take(120).collect(),
        })
    }

    /// Scope to the last actual user request or the previous page footer.
    /// Never continue walking a bot's older history without a verified boundary.
    async fn bot_page(&self, cid: i64, minimum: i64, request: Option<[u8; 32]>) -> Result<Page> {
        let mut p = Page::default();
        let mut cursor = 0;
        let mut has_footer = false;
        let mut request_seen = false;
        let mut bounded = false;
        let mut first = true;
        let end = Instant::now() + Duration::from_secs(18);
        'pages: loop {
            ensure!(
                Instant::now() < end,
                "机器人本页读取超时，请核对当前回复后重试"
            );
            let rows = self.page(chat_history(cid, cursor, 0, 50)).await?;
            if rows.is_empty() {
                break;
            }
            for m in rows {
                let mid = positive(&m["id"])?;
                if first {
                    p.head = mid;
                    first = false
                }
                cursor = mid;
                if mid <= minimum {
                    p.lower = minimum;
                    bounded = true;
                    break 'pages;
                }
                if m["is_outgoing"] == true {
                    ensure!(
                        ty(&m["sender_id"]) == "messageSenderUser"
                            && num(&m["sender_id"]["user_id"]).to_string() == self.account,
                        "机器人请求账号无法核对"
                    );
                    let actual: [u8; 32] = Sha256::digest(media::caption(&m)).into();
                    p.outgoing = Some(actual);
                    if let Some(expected) = request {
                        ensure!(actual == expected, "出现其他机器人请求，不能混入先前回复");
                        request_seen = true;
                    } else if minimum > 0 {
                        bail!("机器人中出现了新的请求，请重新读取当前页")
                    }
                    p.lower = mid;
                    bounded = true;
                    break 'pages;
                }
                if !owned(&m, cid) {
                    continue;
                }
                let finished = footer(&m);
                let next = if finished { None } else { keyboard(&m)? };
                if next.is_some() || finished {
                    // A footer older than files just received belongs to a
                    // previous page. It must never authorize a second click.
                    if has_footer || !p.items.is_empty() {
                        if request.is_some() {
                            bail!("原机器人有多个回复范围，请核对当前页")
                        }
                        bounded = true;
                        p.lower = mid;
                        break 'pages;
                    }
                    has_footer = true;
                    p.next = next;
                }
                p.items.extend(media::map(&m, "bot")?);
            }
        }
        if request.is_some() && !request_seen {
            return Ok(Page::default());
        }
        if !bounded {
            ensure!(
                minimum > 0 || p.items.is_empty(),
                "未找到本次机器人请求或前一页边界，请在机器人中重新打开资源"
            );
        }
        if !has_footer && !p.items.is_empty() {
            p.warning = Some("仅展示本次请求已收到的文件，暂无可以安全操作的下一页按钮。".into())
        }
        p.items.reverse();
        Ok(p)
    }

    fn active(&self, cid: i64) -> Option<Session> {
        let mut sessions = self.reader.bots.lock().unwrap();
        sessions.0.retain(|_, s| {
            s.generation == self.generation
                && (s.pending() || s.updated.elapsed() < Duration::from_secs(1800))
        });
        sessions.0.get(&cid).cloned()
    }

    /// An atomic token change must happen before contacting Telegram. Losing
    /// a browser request or racing tabs cannot dispatch the same button twice.
    fn save_bot(&self, target: &Target, old: Option<&Session>, mut new: Session) -> Result<V> {
        self.current()?;
        let mut sessions = self.reader.bots.lock().unwrap();
        let current = sessions.0.get(&target.id);
        ensure!(
            current.map(|s| &s.token) == old.map(|s| &s.token),
            "机器人页面已在其他操作中变化，请重新读取"
        );
        new.updated = Instant::now();
        // A lost HTTP reply can be reconciled using the previous token.
        // It cannot authorize another callback.
        new.previous = old
            .filter(|s| match new.phase {
                Phase::Pending { request: None, .. } => true,
                Phase::Pending {
                    request: Some(_), ..
                } => false,
                Phase::Ready => s.pending() && new.page.outgoing.is_none(),
            })
            .map(|s| s.token.clone());
        new.token = Uuid::new_v4().to_string();
        let response = new.response(target);
        sessions.0.insert(target.id, new);
        Ok(response)
    }
    fn initial(&self, page: Page) -> Session {
        let now = Instant::now();
        let grouped = page.next.as_ref().is_some_and(|b| b.group);
        Session {
            generation: self.generation,
            token: String::new(),
            previous: None,
            page,
            phase: Phase::Ready,
            updated: now,
            sent: now,
            earliest: if grouped { now + GROUP_INTERVAL } else { now },
        }
    }
    async fn check_bot(&self, target: &Target, old: &Session) -> Result<V> {
        let Phase::Pending { request, observed } = old.phase else {
            return Ok(old.response(target));
        };
        let mut page = self.bot_page(target.id, old.page.head, request).await?;
        if request.is_none()
            && let Some(button) = old.page.next.as_ref()
            && (page.items.is_empty() || old.page.has_media(button.mid))
        {
            // The button can stay identical while the containing media changes.
            // Compare the actual content and never interpret a keyboard-only
            // update as confirmation of another file.
            let m = self
                .message(target.id, button.mid)
                .await
                .context("无法核对原机器人消息，请在 Telegram 中确认最新回复。")?;
            ensure!(owned(&m, target.id), "翻页按钮原消息已更改");
            let files = media::map(&m, "bot")?;
            if old.page.media_changed(button.mid, &files) {
                if old.page.has_media(button.mid) {
                    page.replaced_message = Some(button.mid);
                }
                if page.items.is_empty() {
                    page.head = old.page.head;
                    page.next = keyboard(&m)?;
                }
                page.items.extend(files);
            }
        }
        if page.items.is_empty() && page.replaced_message.is_none() {
            return Ok(old.response(target));
        }
        let hash = page.digest();
        if observed.is_some_and(|(h, time)| h == hash && time.elapsed() >= SETTLE) {
            let mut new = self.initial(page);
            if old.page.next.as_ref().is_some_and(|b| b.group) {
                new.earliest = old.earliest;
            } else {
                new.earliest = new.earliest.max(old.earliest);
            }
            return self.save_bot(target, Some(old), new);
        }
        if observed.is_some_and(|(h, _)| h == hash) {
            return Ok(old.response(target));
        }
        let mut new = old.clone();
        new.phase = Phase::Pending {
            request,
            observed: Some((hash, Instant::now())),
        };
        self.save_bot(target, Some(old), new)
    }

    pub(super) async fn bot(&self, input: &V) -> Result<V> {
        let step = text(&input["step"]);
        let target = self.bot_target(source(input)?).await?;
        let cid = target.id;
        let old = self.active(cid);
        if step == "resolve" {
            if !input["entry"].is_null() {
                self.checked_command(cid, text(&input["entry"])).await?;
            }
            return Ok(json!({"botId":cid.to_string(),"title":target.title}));
        }
        let (state, request) = match step {
            "" | "read" => {
                let page = self.bot_page(cid, 0, None).await?;
                if let Some(s) = &old
                    && let Phase::Pending { request, .. } = s.phase
                {
                    // Only a newer, distinct outgoing request observed in Telegram
                    // can supersede a pending receipt when opening the current page.
                    // An ordinary refresh must reconcile the original operation.
                    if page.lower <= s.page.head
                        || page.outgoing.is_none()
                        || page.outgoing == request
                    {
                        return self.check_bot(&target, s).await;
                    }
                }
                if let (Some(command), Some(actual)) = (link(source(input)?)?.1, page.outgoing) {
                    let expected: [u8; 32] = Sha256::digest(command).into();
                    ensure!(
                        expected == actual,
                        "当前回复与资源链接不符，请先在原机器人中打开对应资源"
                    );
                }
                ensure!(
                    page.head > 0 && !page.items.is_empty(),
                    "未读到本次回复的文件，请先在原机器人中打开资源"
                );
                let mut state = self.initial(page);
                if let Some(o) = &old {
                    state.earliest = if state.page.next == o.page.next {
                        o.earliest
                    } else {
                        state.earliest.max(o.earliest)
                    }
                }
                return self.save_bot(&target, old.as_ref(), state);
            }
            "check" | "next" => {
                let s = old
                    .as_ref()
                    .filter(|s| {
                        s.token == text(&input["token"])
                            || (step == "check"
                                && s.previous.as_deref() == Some(text(&input["token"])))
                    })
                    .context("该机器人页面已过期，请重新读取")?;
                if step == "check" {
                    return self.check_bot(&target, s).await;
                }
                ensure!(!s.pending(), "上一次操作仍在等待回执，请先核对");
                ensure!(Instant::now() >= s.earliest, "还未到下一次操作时间");
                let button = s.page.next.as_ref().context("没有可核对的下一页")?;
                let head = self.page(chat_history(cid, 0, 0, 1)).await?;
                ensure!(
                    head.first().is_some_and(|m| num(&m["id"]) == s.page.head),
                    "机器人已有新消息，请重新读取当前页"
                );
                let latest = self.message(cid, button.mid).await?;
                ensure!(
                    owned(&latest, cid) && keyboard(&latest)?.as_ref() == Some(button),
                    "原机器人翻页按钮已改变，请重新读取"
                );
                ensure!(
                    !s.page
                        .media_changed(button.mid, &media::map(&latest, "bot")?),
                    "原消息中的文件已改变，未执行翻页。请重新读取当前页。"
                );
                let q = json!({"@type":"getCallbackQueryAnswer","chat_id":cid,"message_id":button.mid,"payload":{"@type":"callbackQueryPayloadData","data":button.payload}});
                let mut state = s.clone();
                state.sent = Instant::now();
                state.earliest = state.sent
                    + if button.group {
                        GROUP_INTERVAL
                    } else {
                        Duration::from_secs(3)
                    };
                state.phase = Phase::Pending {
                    request: None,
                    observed: None,
                };
                (state, q)
            }
            "recover" => {
                ensure!(
                    text(&input["source"]) == cid.to_string(),
                    "请从原任务确认机器人身份"
                );
                let command = self.checked_command(cid, text(&input["entry"])).await?;
                let request: [u8; 32] = Sha256::digest(&command).into();
                if let Some(s) = old.as_ref()
                    && let Phase::Pending {
                        request: before, ..
                    } = s.phase
                {
                    ensure!(
                        before == Some(request),
                        "该机器人还有其他请求尚未核对，请先确认原回复"
                    );
                    return self.check_bot(&target, s).await;
                }
                let latest = self.page(chat_history(cid, 0, 0, 1)).await?;
                let mut state = self.initial(Page {
                    head: latest.first().map_or(0, |m| num(&m["id"])),
                    ..Default::default()
                });
                state.phase = Phase::Pending {
                    request: Some(request),
                    observed: None,
                };
                let q = json!({"@type":"sendMessage","chat_id":cid,
                    "options":{"@type":"messageSendOptions","disable_notification":true,"paid_message_star_count":0},
                    "input_message_content":{"@type":"inputMessageText","text":{"@type":"formattedText","text":command,"entities":[]},
                    "link_preview_options":{"@type":"linkPreviewOptions","is_disabled":true},"clear_draft":false}});
                (state, q)
            }
            _ => bail!("未知的机器人读取操作"),
        };
        let mut response = self.save_bot(&target, old.as_ref(), state)?;
        // A transport timeout cannot prove that Telegram ignored the request.
        if self.ask(request).await.is_err() {
            response["warning"] =
                json!("本次机器人操作未收到确定回执，请先核对结果，不会自动重发。");
        }
        Ok(response)
    }
}
