use super::{Api, V, text};
use egui::Ui;
use url::Url;

pub(super) struct Source {
    pub(super) channel: String,
    pub(super) post: Option<String>,
}

// A post allows either scope, but neither a comment nor a private invite
// should become a single-post scan or be written into a draft.
pub(super) fn parse(input: &str) -> Source {
    let input = input.trim();
    let bare = input.strip_prefix("www.").unwrap_or(input);
    let canonical = if ["t.me/", "telegram.me/"]
        .iter()
        .any(|prefix| bare.starts_with(prefix))
    {
        format!("https://{bare}")
    } else {
        input.to_owned()
    };
    let fallback = || Source {
        channel: canonical.clone(),
        post: None,
    };
    let Ok(url) = Url::parse(&canonical) else {
        return fallback();
    };
    if url.scheme() != "https"
        || !matches!(url.host_str(), Some("t.me" | "telegram.me"))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url
            .query_pairs()
            .any(|(key, _)| !matches!(key.as_ref(), "single" | "t" | "embed" | "mode"))
    {
        return fallback();
    }
    let parts: Vec<_> = url.path().trim_matches('/').split('/').collect();
    let valid_id = |s: &str| s.parse::<u64>().is_ok_and(|v| v > 0 && v.to_string() == s);
    let (channel, path, number) = match parts.as_slice() {
        ["c", id] | ["c", id, _] if id.len() <= 12 && valid_id(id) => (
            format!("-{}", 1_000_000_000_000u64 + id.parse::<u64>().unwrap()),
            format!("c/{id}"),
            parts.get(2),
        ),
        [name] | [name, _] | ["s", name, _]
            if (3..=64).contains(&name.len())
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && !matches!(
                    name.to_ascii_lowercase().as_str(),
                    "joinchat" | "addlist" | "proxy" | "share" | "addemoji" | "addstickers"
                ) =>
        {
            (
                format!("@{name}"),
                name.to_string(),
                parts.get(parts.len().max(2) - 1),
            )
        }
        ["s", name] => return parse(&format!("https://t.me/{name}")),
        _ => return fallback(),
    };
    let post = match number {
        Some(id) if valid_id(id) => Some(format!("https://t.me/{path}/{id}")),
        Some(_) => return fallback(),
        None => None,
    };
    Source { channel, post }
}

fn server_id(raw: &V) -> Option<u64> {
    let id = raw.as_str()?.parse::<u64>().ok()?;
    (id > 0 && id.is_multiple_of(1 << 20)).then_some(id >> 20)
}

fn link(post: &V, media: Option<&V>, desktop: bool) -> Option<String> {
    if post["sourceStatus"] == "deleted" {
        return None;
    }
    let chat = text(post, "chatId");
    let id = chat.strip_prefix('-')?;
    let channel = match id.len() {
        13 if id.starts_with('1') => id.parse::<u64>().ok()?.checked_sub(1_000_000_000_000)?,
        4..=12 => id.strip_prefix("100")?.parse::<u64>().ok()?,
        _ => return None,
    };
    if channel == 0 {
        return None;
    }
    let mut message = server_id(&post["messageId"])?;
    let mut suffix = String::new();
    if let Some(m) = media {
        if m["sourceDeleted"] == true {
            return None;
        }
        let n = server_id(&m["messageId"])?;
        match text(m, "zone") {
            "comment" => suffix = format!("comment={n}"),
            "main" if m["chatId"] == post["chatId"] => {
                message = n;
                suffix = "single".into();
            }
            _ => return None,
        }
    }
    let mut url = if desktop {
        format!("tg://privatepost?channel={channel}&post={message}")
    } else {
        format!("https://t.me/c/{channel}/{message}")
    };
    if !suffix.is_empty() {
        url.push(if desktop { '&' } else { '?' });
        url.push_str(&suffix);
    }
    Some(url)
}

pub(in crate::gui) fn telegram(
    ui: &mut Ui,
    api: &mut Api,
    post: &V,
    file: Option<&V>,
    label: &str,
) {
    let desktop = api.status["hasTelegramHandler"] == true && !ui.input(|i| i.modifiers.ctrl);
    if let Some(url) = link(post, file, desktop)
        && ui
            .link(label)
            .on_hover_text("在 Telegram 查看 · Ctrl 点击打开网页链接")
            .clicked()
    {
        api.open(&url);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn channel_and_post_choices_are_distinct() {
        let src = parse("t.me/c/123456/48?single#value");
        assert_eq!(src.channel, "-1000000123456");
        assert_eq!(src.post.as_deref(), Some("https://t.me/c/123456/48"));
        assert_eq!(parse("https://t.me/s/example/42").channel, "@example");
        assert_eq!(parse("https://t.me/example").post, None);
        assert_eq!(parse("https://t.me/+privateInvite").post, None);
        assert_eq!(parse("https://t.me/joinchat/123").post, None);
        assert_eq!(parse("https://t.me.evil.test/c/123/1").post, None);
    }
    #[test]
    fn special_links_do_not_silently_expand_to_the_parent_post_or_channel() {
        for raw in [
            "https://t.me/c/123456/48?comment=9",
            "https://t.me/example/42?single&thread=7",
            "https://t.me/s/example/42?%63omment=7",
            "https://t.me/examplebot?start=123",
        ] {
            let src = parse(raw);
            assert!(src.post.is_none());
            assert_eq!(src.channel, raw);
        }
    }
    #[test]
    fn comments_use_the_post_instead_of_discussion_chat() {
        let post = json!({"chatId":"-1000000123456","messageId":"1048576"});
        let mut file = json!({"zone":"comment","messageId":"3145728","chatId":"-1008654"});
        assert_eq!(
            link(&post, Some(&file), false).as_deref(),
            Some("https://t.me/c/123456/1?comment=3")
        );
        file["messageId"] = json!("3145729");
        assert_eq!(link(&post, Some(&file), true), None);
        file["messageId"] = json!("3145728");
        file["sourceDeleted"] = json!(true);
        assert_eq!(link(&post, Some(&file), false), None);
    }
}
