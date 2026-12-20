use super::*;

pub(super) fn caption(m: &V) -> &str {
    let c = &m["content"];
    text(if ty(c) == "messageText" {
        &c["text"]["text"]
    } else {
        &c["caption"]["text"]
    })
    .trim()
}
fn photo_sizes(c: &V) -> Result<Vec<&V>> {
    let mut sizes: Vec<_> = c["photo"]["sizes"]
        .as_array()
        .context("图片没有可读取的尺寸")?
        .iter()
        .collect();
    ensure!(
        !sizes.is_empty()
            && sizes
                .iter()
                .all(|s| num(&s["width"]) > 0 && num(&s["height"]) > 0 && s["photo"].is_object()),
        "图片尺寸数据不完整"
    );
    sizes.sort_by_key(|s| num(&s["width"]).saturating_mul(num(&s["height"])));
    Ok(sizes)
}
fn thumb(c: &V, large: bool) -> Option<&V> {
    let valid = |f: &V| {
        (1..=i64::from(i32::MAX)).contains(&num(&f["id"]))
            && (1..=2_097_152).contains(&num(&f["size"]))
    };
    let (item, original, preview) = match ty(c) {
        "messagePhoto" => {
            let sizes = photo_sizes(c).ok()?;
            // map() treats the last size as the original. Never use it, even
            // when it fits the viewer or an earlier entry repeats its file ID.
            let (original, previews) = sizes.split_last()?;
            let max_edge = if large { 1280 } else { 640 };
            return previews
                .iter()
                .rev()
                .find(|s| {
                    let file = &s["photo"];
                    let id = num(&file["id"]);
                    num(&s["width"]).max(num(&s["height"])) <= max_edge
                        && valid(file)
                        && id != num(&original["photo"]["id"])
                        && id != num(&c["video"]["video"]["id"])
                })
                .map(|s| &s["photo"]);
        }
        "messageVideo" => (&c["video"], "video", "thumbnail"),
        "messageAnimation" => (&c["animation"], "animation", "thumbnail"),
        "messageVideoNote" => (&c["video_note"], "video", "thumbnail"),
        "messageDocument" => (&c["document"], "document", "thumbnail"),
        "messageAudio" => (&c["audio"], "audio", "album_cover_thumbnail"),
        "messageSticker" => (&c["sticker"], "sticker", "thumbnail"),
        _ => return None,
    };
    let file = &item[preview]["file"];
    (valid(file) && num(&file["id"]) != num(&item[original]["id"])).then_some(file)
}
fn document_kind(doc: &V) -> &'static str {
    let mime = text(&doc["mime_type"]).to_ascii_lowercase();
    let suffix = text(&doc["file_name"])
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    if mime.starts_with("video/")
        || matches!(
            suffix.as_str(),
            "mov" | "mp4" | "mkv" | "avi" | "webm" | "m4v" | "ts" | "wmv"
        )
    {
        "video"
    } else if mime.starts_with("audio/") {
        "audio"
    } else if mime.starts_with("image/") {
        "photo"
    } else {
        "document"
    }
}
fn identity(file: &V) -> Result<(i32, i64, &str)> {
    let fid = i32::try_from(positive(&file["id"])?).context("文件标识无效")?;
    let size = num(&file["size"]);
    let unique = text(&file["remote"]["unique_id"]);
    ensure!(
        size > 0 && !unique.is_empty(),
        "原文件大小或身份暂时不可用，请稍后复查"
    );
    Ok((fid, size, unique))
}
pub(super) fn map(m: &V, zone: &str) -> Result<Vec<V>> {
    let cid = id(&m["chat_id"])?;
    let mid = message_ok(m, cid)?;
    let c = &m["content"];
    ensure!(!ty(c).is_empty(), "消息缺少内容");
    if !m["self_destruct_type"].is_null()
        || m["self_destruct_in"].as_f64().unwrap_or_default() > 0.0
        || !m["ephemeral_content"].is_null()
        || c["is_secret"] == true
    {
        return Ok(vec![]);
    }
    let mut files = Vec::new();
    let mut add = |file: &V, kind: &str, name: &str, default_ext: &str| -> Result<()> {
        let (fid, size, unique) = identity(file)?;
        let part = files.len();
        let name = if name.trim().is_empty() {
            format!("{kind}_{mid}.{default_ext}")
        } else {
            name.to_owned()
        };
        files.push(json!({"id":format!("{cid}:{mid}:{part}"),"chatId":cid.to_string(),"messageId":mid.to_string(),
            "part":part,"fileId":fid,"remoteId":text(&file["remote"]["id"]),"uniqueId":unique,"size":size,
            "name":name,"kind":kind,"date":num(&m["date"]),"zone":zone,"thumbnail":thumb(c, false).is_some()}));
        Ok(())
    };
    match ty(c) {
        "messagePhoto" => {
            let sizes = photo_sizes(c)?;
            add(&sizes.last().unwrap()["photo"], "photo", "", "jpg")?;
            if !c["video"].is_null() {
                add(&c["video"]["video"], "video", "", "mp4")?
            }
        }
        "messageVideo" => add(
            &c["video"]["video"],
            "video",
            text(&c["video"]["file_name"]),
            "mp4",
        )?,
        "messageVideoNote" => add(&c["video_note"]["video"], "video", "", "mp4")?,
        "messageAudio" => add(
            &c["audio"]["audio"],
            "audio",
            text(&c["audio"]["file_name"]),
            "mp3",
        )?,
        "messageVoiceNote" => add(&c["voice_note"]["voice"], "audio", "", "ogg")?,
        "messageAnimation" => add(
            &c["animation"]["animation"],
            "other",
            text(&c["animation"]["file_name"]),
            "mp4",
        )?,
        "messageDocument" => add(
            &c["document"]["document"],
            document_kind(&c["document"]),
            text(&c["document"]["file_name"]),
            "bin",
        )?,
        "messageSticker" => add(
            &c["sticker"]["sticker"],
            "other",
            "",
            match ty(&c["sticker"]["format"]) {
                "stickerFormatTgs" => "tgs",
                "stickerFormatWebm" => "webm",
                _ => "webp",
            },
        )?,
        "messageText" => ensure!(c["text"]["text"].is_string(), "文字内容不完整"),
        "messageUnsupported" | "messagePaidMedia" | "messageRichMessage" => {
            bail!("当前无法展开此媒体类型")
        }
        _ => {}
    }
    Ok(files)
}

fn verified(m: &V, expected: &V) -> Result<V> {
    let cid = id(&expected["chatId"])?;
    let mid = positive(&expected["messageId"])?;
    ensure!(message_ok(m, cid)? == mid, "文件来源已更改");
    let zone = text(&expected["zone"]);
    match zone {
        "main" => ensure!(is_channel(m), "主帖来源失效"),
        "comment" => {
            ensure!(cid < 0 && !is_channel(m), "评论来源失效");
            if ty(&m["topic_id"]) == "messageTopicThread" {
                ensure!(
                    positive(&expected["threadId"])? == num(&m["topic_id"]["message_thread_id"]),
                    "评论所属主帖已改变"
                );
            }
        }
        "bot" => ensure!(bot::owned(m, cid), "机器人来源身份不一致"),
        _ => bail!("文件来源无效"),
    }
    let mut file = map(m, zone)?
        .into_iter()
        .find(|f| {
            f["id"] == expected["id"]
                && f["kind"] == expected["kind"]
                && f["uniqueId"] == expected["uniqueId"]
                && f["size"] == expected["size"]
        })
        .context("文件内容或身份发生变化，请核对原消息")?;
    for key in ["threadId", "postId"] {
        if !expected[key].is_null() {
            file[key] = expected[key].clone()
        }
    }
    Ok(file)
}
fn is_channel(m: &V) -> bool {
    m["is_channel_post"] == true
}
fn mime(bytes: &[u8]) -> Result<&'static str> {
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Ok("image/jpeg");
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Ok("image/png");
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return Ok("image/webp");
    }
    bail!("暂时无法预览此缩略图")
}
impl Read<'_> {
    pub(super) async fn refresh(&self, expected: &V, force_remote: bool) -> Result<V> {
        let cid = id(&expected["chatId"])?;
        let mid = positive(&expected["messageId"])?;
        let bot = expected["zone"] == "bot";
        if bot {
            let target = self.bot_target(&cid.to_string()).await?;
            ensure!(target.id == cid, "原机器人身份不一致")
        }
        if !force_remote || !bot {
            match self.message(cid, mid).await {
                Ok(m) => return verified(&m, expected),
                Err(e)
                    if bot
                        && e.downcast_ref::<TdError>()
                            .is_some_and(|e| matches!(e.code, 400 | 404)) => {}
                Err(e) => return Err(e),
            }
        }
        let remote = text(&expected["remoteId"]);
        ensure!(
            !remote.is_empty()
                && remote.len() <= 4096
                && !remote.contains("://")
                && !remote.chars().any(char::is_control),
            "需要原机器人重新提供文件引用"
        );
        let file = self
            .ask(json!({"@type":"getRemoteFile","remote_file_id":remote}))
            .await?;
        let (fid, size, unique) = identity(&file)?;
        ensure!(
            unique == text(&expected["uniqueId"]) && size == num(&expected["size"]),
            "原文件引用身份或大小发生变化"
        );
        let mut item = expected.clone();
        item["fileId"] = json!(fid);
        if !text(&file["remote"]["id"]).is_empty() {
            item["remoteId"] = file["remote"]["id"].clone()
        }
        Ok(item)
    }
    pub(super) async fn thumbnail(&self, expected: &V, large: bool) -> Result<V> {
        let cid = id(&expected["chatId"])?;
        let m = self.message(cid, positive(&expected["messageId"])?).await?;
        verified(&m, expected)?;
        let t =
            thumb(&m["content"], large && expected["kind"] == "photo").context("没有可用缩略图")?;
        let fid = positive(&t["id"])?;
        let size = positive(&t["size"])?;
        let f=self.ask(json!({"@type":"downloadFile","file_id":fid,"priority":1,"offset":0,"limit":0,"synchronous":true})).await?;
        ensure!(
            f["local"]["is_downloading_completed"] == true
                && num(&f["id"]) == fid
                && num(&f["size"]) == size,
            "缩略图尚未完整下载"
        );
        let r = self
            .ask(json!({"@type":"readFilePart","file_id":fid,"offset":0,"count":size}))
            .await?;
        let data = text(&r["data"]);
        ensure!(data.len() <= 2_796_204, "缩略图超出预览范围");
        let bytes = STANDARD.decode(data).context("缩略图读取失败")?;
        ensure!(bytes.len() == size as usize, "缩略图长度不一致");
        Ok(json!({"dataUrl":format!("data:{};base64,{data}",mime(&bytes)?)}))
    }
}
