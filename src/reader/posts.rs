use super::*;

fn is_post(m: &V) -> bool {
    m["is_channel_post"] == true
        && matches!(
            ty(&m["content"]),
            "messageText"
                | "messageRichMessage"
                | "messagePhoto"
                | "messageVideo"
                | "messageAnimation"
                | "messageAudio"
                | "messageDocument"
                | "messageVoiceNote"
                | "messageVideoNote"
                | "messageSticker"
                | "messagePoll"
                | "messageLocation"
                | "messageVenue"
                | "messageContact"
                | "messageDice"
                | "messageGame"
                | "messageInvoice"
                | "messageStory"
                | "messageGiveaway"
                | "messageGiveawayWinners"
                | "messageChecklist"
                | "messagePaidMedia"
                | "messageUnsupported"
        )
}
fn title(s: &str, canonical: i64) -> String {
    let s = s.trim().lines().next().unwrap_or_default().trim();
    if s.is_empty() {
        format!("主帖 {canonical}")
    } else {
        s.chars().take(100).collect()
    }
}
fn post_id(chat: i64, mid: i64, aid: i64) -> String {
    if aid == 0 {
        format!("{chat}:post:{mid}")
    } else {
        format!("{chat}:album:{aid}")
    }
}
fn validate_link(raw: &str) -> Result<()> {
    let url = telegram_url(raw)?;
    let parts: Vec<_> = url.path().trim_matches('/').split('/').collect();
    let number = |s: &str| s.parse::<i64>().is_ok_and(|n| n > 0);
    let valid = match parts.as_slice() {
        ["c", chat, post] => number(chat) && number(post),
        [name, post] => check_name(name).is_ok() && number(post),
        _ => false,
    };
    ensure!(
        valid
            && url
                .query_pairs()
                .all(|(k, _)| matches!(k.as_ref(), "single" | "t" | "embed" | "mode")),
        "请填写频道主帖链接，不含评论、话题、邀请或机器人参数"
    );
    Ok(())
}

impl Read<'_> {
    async fn anchor(&self, input: &V) -> Result<V> {
        let m = if !text(&input["source"]).trim().is_empty() {
            let s = source(input)?;
            validate_link(s)?;
            let mut info = self
                .ask(json!({"@type":"getMessageLinkInfo","url":s}))
                .await?;
            ensure!(
                ty(&info) == "messageLinkInfo" && info["topic_id"].is_null(),
                "请指定一条频道主帖"
            );
            message_ok(&info["message"], id(&info["chat_id"])?)?;
            info["message"].take()
        } else {
            self.message(id(&input["chatId"])?, positive(&input["messageId"])?)
                .await?
        };
        ensure!(is_post(&m), "原频道的这条主帖无法读取");
        Ok(m)
    }

    /// Read adjacent messages until we have crossed the album on both sides.
    /// A page inside an album can be short. Bounded reads return partial coverage rather
    /// than marking a truncated album as complete.
    async fn extend_album(&self, group: &mut BTreeMap<i64, V>, newer: bool) -> Result<bool> {
        let (_, m) = group.first_key_value().context("缺少相册成员")?;
        let cid = id(&m["chat_id"])?;
        let aid = album(m);
        for _ in 0..8 {
            let edge = if newer {
                group.last_key_value()
            } else {
                group.first_key_value()
            }
            .unwrap()
            .0
            .to_owned();
            let q = chat_history(cid, edge, if newer { -29 } else { 0 }, 30);
            let mut rows = decode_page(self.ask(q).await?, cid, 0, 30)?;
            if newer {
                // A short negative-offset response can omit the anchor and
                // its nearest neighbours. Never infer adjacency across a gap.
                if !rows.iter().any(|m| num(&m["id"]) == edge) {
                    let immediate = chat_history(cid, edge, -2, 3);
                    rows = decode_page(self.ask(immediate).await?, cid, 0, 3)?;
                    if rows.iter().filter(|m| num(&m["id"]) > edge).count() > 1 {
                        return Ok(false);
                    }
                }
                if !rows
                    .iter()
                    .any(|m| num(&m["id"]) == edge && album(m) == aid)
                {
                    return Ok(false);
                }
                rows.retain(|m| num(&m["id"]) > edge);
                rows.reverse()
            } else {
                ensure!(
                    rows.iter().all(|m| num(&m["id"]) < edge || (num(&m["id"]) == edge && album(m)==aid)),
                    "相册旧侧消息顺序发生变化"
                );
                rows.retain(|m| num(&m["id"]) < edge);
            }
            if rows.is_empty() {
                if !newer {
                    return Ok(false);
                }
                // Confirm the head by starting a new history read, not from a cached anchor.
                let head = self.page(chat_history(cid, 0, 0, 30)).await?;
                let first = head.first();
                return Ok(first.is_some_and(|m| num(&m["id"]) == edge && album(m) == aid));
            }
            for (i, m) in rows.iter().enumerate() {
                if album(m) != aid {
                    ensure!(
                        rows[i + 1..].iter().all(|m| album(m) != aid),
                        "相册成员顺序不连续，请稍后复查"
                    );
                    return Ok(true);
                }
                ensure!(is_post(m), "相册成员不属于该主帖");
                group.insert(positive(&m["id"])?, m.clone());
            }
        }
        Ok(false)
    }
    fn assemble(&self, channel: &V, group: &BTreeMap<i64, V>, complete: bool) -> Result<V> {
        let (&mid, first) = group.first_key_value().context("空的主帖")?;
        let cid = id(&channel["id"])?;
        let aid = album(first);
        let mut main = Vec::new();
        let mut captions = Vec::new();
        let mut ids = Vec::new();
        let mut verified = complete;
        for (&id, m) in group {
            ensure!(
                message_ok(m, cid)? == id && is_post(m) && album(m) == aid,
                "主帖或相册身份不一致"
            );
            let caption = media::caption(m);
            if !caption.is_empty() && !captions.contains(&caption) {
                captions.push(caption)
            }
            ids.push(id.to_string());
            match media::map(m, "main") {
                Ok(files) => main.extend(files.into_iter().map(|mut file| {
                    file["postId"] = json!(post_id(cid, mid, aid));
                    file["postChatId"] = json!(cid.to_string());
                    file["postMessageId"] = json!(mid.to_string());
                    file
                })),
                Err(_) => verified = false,
            }
        }
        let body = captions.join("\n");
        let mut post = json!({
            "id":post_id(cid,mid,aid),"chatId":cid.to_string(),"messageId":mid.to_string(),
            "messageIds":ids,"albumId":(aid!=0).then(||aid.to_string()),"main":main,
            "channelTitle":channel["title"],"managed":channel["managed"],"date":num(&first["date"]),
            "title":title(&body,mid),"text":body,"complete":verified,
            "headMessageId":group.last_key_value().unwrap().0.to_string()
        });
        if !verified {
            post["warning"] = json!("主帖附件或相册范围尚未读全，请稍后复查")
        }
        Ok(post)
    }
    pub(super) async fn post(&self, input: &V) -> Result<V> {
        let anchor = self.anchor(input).await?;
        let channel = self
            .channel(&self.chat(id(&anchor["chat_id"])?).await?)
            .await?;
        let aid = album(&anchor);
        let mut group = BTreeMap::from([(positive(&anchor["id"])?, anchor)]);
        let mut complete = true;
        if aid != 0 {
            complete &= self.extend_album(&mut group, true).await?;
            complete &= self.extend_album(&mut group, false).await?
        }
        self.assemble(&channel, &group, complete)
    }

    pub(super) async fn history(&self, input: &V) -> Result<V> {
        let cid = id(&input["chatId"])?;
        let scope = format!("{}:channel:{cid}", self.account);
        let (from, skip) = cursor(&scope, &input["cursor"])?;
        let channel = self.channel(&self.chat(cid).await?).await?;
        let rows = self.page(chat_history(cid, from, 0, 30)).await?;
        let mut items = Vec::new();
        let mut index = 0;
        let mut consumed = 0;
        let mut tail = 0;
        while index < rows.len() {
            let start = index;
            let first = &rows[index];
            let aid = album(first);
            index += 1;
            if aid != 0 {
                while index < rows.len() && album(&rows[index]) == aid {
                    index += 1
                }
                ensure!(
                    rows[index..].iter().all(|m| album(m) != aid),
                    "相册成员不连续，已保留原位置"
                );
            }
            consumed = positive(&rows[index - 1]["id"])?;
            tail = aid;
            if aid != 0 && skip == aid {
                ensure!(start == 0, "相册不连续，请重新读取");
                continue;
            }
            if !is_post(first) {
                continue;
            }
            let mut group = rows[start..index]
                .iter()
                .map(|m| (num(&m["id"]), m.clone()))
                .collect::<BTreeMap<_, _>>();
            let mut complete = true;
            if aid != 0 && start == 0 && from > 0 {
                complete &= self.extend_album(&mut group, true).await?;
            }
            if aid != 0 && index == rows.len() {
                complete &= self.extend_album(&mut group, false).await?;
                consumed = *group.first_key_value().unwrap().0;
            }
            items.push(self.assemble(&channel, &group, complete)?);
        }
        let next = (consumed != 0).then(|| encode(&scope, consumed, tail));
        Ok(
            json!({"channel":channel,"items":items,"cursor":next,"done":rows.is_empty(),
            "headMessageId":rows.first().map(|m|num(&m["id"]).to_string())}),
        )
    }

    pub(super) async fn comments(&self, input: &V) -> Result<V> {
        let post = &input["post"];
        let cid = id(&post["chatId"])?;
        let mid = positive(&post["messageId"])?;
        let m = self.message(cid, mid).await?;
        let aid = album(&m);
        let identity = post_id(cid, mid, aid);
        ensure!(
            is_post(&m) && text(&post["id"]) == identity,
            "原主帖或相册身份发生变化，已停止读取"
        );
        let properties = self
            .ask(json!({"@type":"getMessageProperties","chat_id":cid,"message_id":mid}))
            .await?;
        ensure!(
            ty(&properties) == "messageProperties"
                && properties["can_get_message_thread"].is_boolean(),
            "无法确认讨论区权限"
        );
        if properties["can_get_message_thread"] == false {
            ensure!(
                (input["cursor"].is_null() || input["cursor"] == "")
                    && m["interaction_info"]["reply_info"].is_null(),
                "原评论区不再可读，已保留上一轮内容"
            );
            return Ok(
                json!({"items":[],"cursor":null,"done":true,"hasDiscussion":false,"headMessageId":null}),
            );
        }
        let thread = self
            .ask(json!({"@type":"getMessageThread","chat_id":cid,"message_id":mid}))
            .await?;
        let (discussion, root, roots) = thread_roots(&thread, post)?;
        let scope = format!("{}:{identity}:thread:{discussion}:{root}", self.account);
        let (from, pending) = cursor(&scope, &input["cursor"])?;
        let rows = self
            .page(
                json!({"@type":"getMessageThreadHistory","chat_id":discussion,
            "message_id":root,"from_message_id":from,"offset":0,"limit":50}),
            )
            .await?;
        let mut items = Vec::new();
        let mut head = None;
        let mut tail = None;
        let mut count = 0i64;
        for m in &rows {
            let id = positive(&m["id"])?;
            if roots.contains(&id) {
                continue;
            }
            let topic = &m["topic_id"];
            if ty(topic) == "messageTopicThread" {
                ensure!(
                    num(&topic["message_thread_id"]) == root,
                    "评论不属于当前主帖，请重新读取"
                );
            }
            head.get_or_insert(id);
            tail = Some(id);
            count += 1;
            for mut file in media::map(m, "comment")? {
                file["threadId"] = json!(root.to_string());
                file["postId"] = json!(identity);
                // A discussion message and its parent post are in different
                // chats. An album ID alone cannot be used to retrieve a post.
                file["postChatId"] = json!(cid.to_string());
                file["postMessageId"] = json!(mid.to_string());
                items.push(file)
            }
        }
        let reply = &thread["reply_info"];
        if from == 0 {
            ensure!(
                num(&reply["last_message_id"]) <= head.unwrap_or_default(),
                "最新评论尚未读取，稍后复查"
            );
        }
        // Pin a lower bound at the first page. New replies arriving mid-scan
        // don't alter this boundary. A truncated scan never authorizes removal.
        let pending = if from == 0 {
            num(&reply["reply_count"])
        } else {
            pending
        };
        ensure!(
            (0..=i32::MAX as i64).contains(&pending),
            "评论数量无效，请重新读取"
        );
        let remaining = (pending - count).max(0);
        if head.is_none() {
            ensure!(remaining == 0, "评论数量与读取结果不符，稍后复查");
        }
        let next = tail.map(|id| encode(&scope, id, remaining));
        Ok(
            json!({"items":items,"cursor":next,"done":next.is_none(),"hasDiscussion":true,
            "threadChatId":discussion.to_string(),"threadId":root.to_string(),
            "headMessageId":head.map(|id|id.to_string()),"tailMessageId":tail.map(|id|id.to_string()),"observed":count}),
        )
    }
}

fn thread_roots(thread: &V, post: &V) -> Result<(i64, i64, HashSet<i64>)> {
    let cid = id(&post["chatId"])?;
    let discussion = id(&thread["chat_id"])?;
    let root = positive(&thread["message_thread_id"])?;
    ensure!(
        discussion != cid && ty(thread) == "messageThreadInfo",
        "尚未取得原主帖的讨论串"
    );
    let messages = thread["messages"].as_array().context("讨论根消息不可用")?;
    let mut roots = HashSet::new();
    for m in messages {
        roots.insert(message_ok(m, discussion)?);
        // A forwarded channel post can itself be a repost from elsewhere.
        // source identifies its last hop into this discussion. origin does not.
        let source = &m["forward_info"]["source"];
        let origin = &m["forward_info"]["origin"];
        let via = if num(&source["chat_id"]) != 0 && num(&source["message_id"]) > 0 {
            Some(source)
        } else if ty(origin) == "messageOriginChannel" {
            Some(origin)
        } else {
            None
        };
        if let Some(via) = via {
            let mid = positive(&via["message_id"])?.to_string();
            ensure!(
                num(&via["chat_id"]) == cid
                    && post["messageIds"]
                        .as_array()
                        .is_some_and(|ids| ids.contains(&json!(mid))),
                "讨论根消息与原频道主帖不匹配"
            );
        }
    }
    ensure!(roots.contains(&root), "原始讨论根消息未完整读取");
    Ok((discussion, root, roots))
}
