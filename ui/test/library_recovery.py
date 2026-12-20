"""Offline Chrome checks for channel previews, import recovery, browsing and edited bot messages."""
import os
from pathlib import Path
import sys

from playwright.sync_api import expect, sync_playwright

sys.dont_write_bytecode = True
import browser as fixture

default_handle = fixture.handle
# TDLib encodes channel 123456 using a fixed offset, including leading zeroes.
fixture.channel["id"] = "-1000000123456"
source = [fixture.post(i) for i in range(1, 6)]
private = dict(fixture.channel, id="-1003141592653", title="测试频道")
post_link = "https://t.me/c/3141592653/199"
invite = "https://t.me/+OfflineSampleToken"
expired = "https://t.me/+ExpiredOfflineToken"
requests = []


def private_post(n):
    files = [dict(fixture.media(n), chatId=private["id"])]
    if n == 190:
        files.append(dict(fixture.media(191), chatId=private["id"]))
    return dict(fixture.post(n), chatId=private["id"], channelTitle=private["title"],
                main=files)


def comment_media(n):
    # The discussion chat and its thread root must not replace the source post.
    return dict(fixture.media(n, "comment"), chatId="-1000000765432", threadId=str(2 << 20),
                postChatId=fixture.channel["id"], postMessageId=str(1 << 20), postId="1")


library_files = [
    dict(fixture.media(1), name="主帖图片.jpg", kind="photo", local="none"),
    dict(fixture.media(2), name="主帖视频.mp4", local="saved", path=r"D:\Private\主帖视频.mp4"),
    dict(comment_media(3), name="评论视频.mp4", local="queued", taskId="running"),
    dict(comment_media(4), name="评论图片.jpg", kind="photo", local="missing"),
] + [dict(comment_media(i), kind="audio", name=f"评论音频{i}.ogg") for i in range(5, 26)]
original = dict(fixture.media(6, "bot"), name="原消息.mp4", chatId="42")
changed = dict(original, name="替换文件.mp4", uniqueId="replacement", remoteId="new")
untouched = dict(fixture.media(7, "bot"), name="保留文件.mp4", chatId="42")
imports, checks, steps, created = [], [], [], []


def handle(body):
    action = body["action"]
    if action == "post" and body["source"] == "https://t.me/unmanaged/21":
        return dict(fixture.post(21), managed=False)
    if action == "post" and body["source"] == post_link:
        return private_post(199)
    if action == "resolve" and body["source"] in (invite, private["id"]):
        assert body["libraryPreview"] is True
        return private if body["source"] == private["id"] else fixture.channel
    if action == "history":
        if body["chatId"] == private["id"]:
            # Consecutive TDLib pages overlap. Only the final empty response confirms EOF.
            ids, cursor = {
                None: (range(210, 198, -1), "older"),
                "older": (range(199, 189, -1), "oldest"),
                "oldest": ([], None),
            }[body.get("cursor")]
            return dict(channel=private, items=[private_post(n) for n in ids], cursor=cursor, done=cursor is None)
        assert body["chatId"] == fixture.channel["id"]
        return dict(channel=fixture.channel, items=source, cursor=None, done=True)
    if action == "library" and "checkImported" in body:
        ids = body["checkImported"]
        checks.append(ids)
        return dict(imported=[p["id"] for p in fixture.library if p["id"] in ids])
    if action == "library":
        result = default_handle(body)
        posts = result["items"]
        deleted = sum(p.get("sourceStatus") == "deleted" for p in posts)
        if any(p["chatId"] == private["id"] for p in posts):
            result["channels"].append(private)
        visible = [p for p in posts if not body.get("chatId") or p["chatId"] == body["chatId"]]
        return dict(result, items=visible, total=len(visible), deletedCount=deleted,
                    deletedToken="both-channels" if deleted else "")
    if action == "forgetDeleted":
        assert body == dict(action="forgetDeleted", accountId="sample", generation=3,
                            deletedToken="both-channels")
        before = len(fixture.library)
        fixture.library[:] = [p for p in fixture.library if p["sourceStatus"] != "deleted"]
        return dict(removed=before - len(fixture.library))
    if action == "import":
        imports.append([p["id"] for p in body["posts"]])
    if action in ("libraryPost", "syncPost"):
        assert body["browseOnly"] is True
        if body["id"] != "1":
            post = next(p for p in fixture.library if p["id"] == body["id"])
            if action == "syncPost":
                assert body["id"] == "2" and body["reset"] is True
                post.update(sourceStatus="available", done=True)
            return dict(post, cursor=None, media=post["main"])
        return dict(fixture.post(1), done=True, cursor=None, files=len(library_files), media=library_files,
                    main=library_files[:2], messageIds=[m["messageId"] for m in library_files[:2]], albumId="8")
    if action == "create":
        created.append([m["uniqueId"] for m in body["media"]])
    if action == "bot":
        step = body["step"]
        steps.append(step)
        base = dict(title="样例机器人", botId="42", token=step, waitSeconds=0)
        if step == "read":
            return dict(base, items=[untouched, original], controlMessageId=original["messageId"],
                        waiting=False, hasNext=True, nextLabel="下一页")
        if step == "next":
            assert body["token"] == "read"
            return dict(base, items=[], waiting=True, hasNext=False)
        assert step == "check" and body["token"] == "next"
        return dict(base, items=[changed], replacedMessageId=original["messageId"],
                    waiting=False, hasNext=True, nextLabel="下一页")
    return default_handle(body)


def intercept(route):
    if route.request.url == fixture.ORIGIN + "/api":
        body = route.request.post_data_json
        requests.append(body)
        if body["action"] == "syncPost" and body["id"] == "2":
            post = next(p for p in fixture.library if p["id"] == "2")
            if post["sourceStatus"] == "available":
                post["sourceStatus"] = "unavailable"
                return route.fulfill(status=400, json={"error": "暂时无法读取主帖。"})
        if body["action"] == "resolve" and body["source"] == expired:
            return route.fulfill(status=400, json={"error": "邀请链接已失效，请选择其他频道。"})
        if body["action"] == "import" and not imports:
            imports.append([p["id"] for p in body["posts"]])
            fixture.library.extend(body["posts"][:2])
            return route.abort()
        if body["action"] == "library" and "checkImported" in body and not checks:
            checks.append(body["checkImported"])
            return route.abort()
    return fixture.intercept(route)


def expect_telegram(view, href):
    # Inspect the link without sending private links to a real Telegram client.
    link = view.locator(f'a[href="{href}"]')
    expect(link).to_be_visible()
    expect(link).to_contain_text("在 Telegram 查看")
    expect(link).to_have_attribute("target", "_blank")
    assert {"noopener", "noreferrer"} <= set(link.get_attribute("rel").split())


def verify_deleted_posts(page):
    fixture.library[:] = [
        dict(fixture.post(1), sourceStatus="available"),
        dict(fixture.post(2), sourceStatus="available"),
        dict(fixture.post(3), sourceStatus="deleted"),
        dict(private_post(4), sourceStatus="deleted"),
    ]
    page.reload()
    dialog = page.get_by_role("dialog")
    card = lambda n: page.get_by_role("article").filter(has_text=fixture.post(n)["title"])
    open_post = lambda n: card(n).get_by_role("button", name="查看详情").click()
    remove = page.get_by_role("button", name="一键移除已删除主帖")
    removals = lambda: [r for r in requests if r["action"] in ("forget", "forgetDeleted")]
    expect(page.get_by_text("原帖已删除", exact=True)).to_have_count(2)
    expect(card(3).get_by_role("link")).to_have_count(0)
    expect(card(4).get_by_role("link")).to_have_count(0)
    open_post(3)
    expect(dialog.get_by_text("原帖已删除", exact=True)).to_be_visible()
    expect(dialog).to_contain_text(fixture.media(3)["name"])
    expect(dialog.get_by_role("link")).to_have_count(0)
    for label in ("读取评论", "检查更新", "重新检查"):
        expect(dialog.get_by_role("button", name=label)).to_have_count(0)
    fixture.assert_browse_only(dialog)
    page.keyboard.press("Escape")

    # A failed read must refresh the saved status without widening the removal set.
    open_post(2)
    dialog.get_by_role("button", name="读取评论").click()
    expect(dialog.get_by_text("暂时不可访问", exact=True)).to_be_visible()
    expect(dialog.get_by_role("button", name="重新检查")).to_be_enabled()
    page.keyboard.press("Escape")
    expect(card(2)).to_contain_text("暂时不可访问")
    fixture.screen(page, "library-deleted")
    page.get_by_role("button", name="筛选", exact=True).click()
    page.get_by_label("按频道筛选").select_option(fixture.channel["id"])
    expect(card(4)).to_have_count(0)
    expect(remove).to_contain_text("（2）")
    remove.click()
    expect(dialog).to_contain_text("全部频道")
    expect(dialog).to_contain_text("本地文件")
    dialog.get_by_role("button", name="取消").click()
    expect(dialog).not_to_be_visible()
    assert not removals()
    remove.click()
    dialog.get_by_role("button", name="确认移除").click()
    expect(page.locator("#notice")).to_contain_text("已移除 2 条主帖记录")
    expect(remove).to_have_count(0)
    expect(page.get_by_role("article")).to_have_count(2)
    expect(card(1)).to_be_visible()
    expect(card(2)).to_contain_text("暂时不可访问")
    assert len(removals()) == 1
    assert [p["id"] for p in fixture.library] == ["1", "2"]
    open_post(2)
    dialog.get_by_role("button", name="重新检查").click()
    expect(dialog.get_by_role("button", name="检查更新")).to_be_enabled()
    page.keyboard.press("Escape")
    expect(card(2)).not_to_contain_text("暂时不可访问")


def verify(page):
    page.set_default_timeout(5000)
    page.route("**/*", intercept)
    page.on("pageerror", lambda error: fixture.errors.append(str(error)))
    page.goto(fixture.ORIGIN + "/#token=" + fixture.TOKEN)
    button = lambda name: page.get_by_role("button", name=name, exact=True).first
    click = lambda name: button(name).click()
    dialog = page.get_by_role("dialog")
    drafts = button("收录草稿（1）")

    click("预览频道或主帖")
    field = dialog.get_by_label("搜索频道或粘贴链接")
    click("选择频道")
    choice = dialog.get_by_role("button", name=fixture.channel["title"])
    expect(choice).to_be_visible()
    field.fill(post_link)
    expect(choice).not_to_be_visible()
    expect(dialog).not_to_contain_text("未找到匹配频道")
    click("预览整个频道")
    select_all = dialog.get_by_label("选中当前已读取的 21 帖")
    expect(dialog).to_contain_text("频道已读完 · 21 帖")
    expect(select_all).to_be_enabled()
    expect(select_all).not_to_be_checked()
    expect(dialog.locator('input[type="checkbox"]:checked')).to_have_count(0)
    assert [r["source"] for r in requests if r["action"] == "resolve"] == [private["id"]]
    assert [r.get("cursor") for r in requests if r["action"] == "history"] == [None, "older", "oldest"]
    assert not any(r["action"] == "post" for r in requests)
    expect(dialog.get_by_text(private_post(210)["title"], exact=True)).to_be_visible()
    dialog.get_by_role("button", name="下一页", exact=True).click()
    expect(dialog.get_by_text(private_post(190)["title"], exact=True)).to_be_visible()
    dialog.get_by_role("button", name="预览", exact=True).click()
    expect(dialog.get_by_text(private_post(190)["text"], exact=True)).to_be_visible()
    expect(dialog).to_contain_text(fixture.media(190)["name"])
    expect_telegram(dialog, "https://t.me/c/3141592653/190")
    expect_telegram(dialog.locator(".row").filter(has_text=fixture.media(190)["name"]),
                    "https://t.me/c/3141592653/190?single")
    expect_telegram(dialog.locator(".row").filter(has_text=fixture.media(191)["name"]),
                    "https://t.me/c/3141592653/191?single")
    expect(dialog.locator('input[type="checkbox"]:checked')).to_have_count(0)
    fixture.screen(page, "channel-preview")
    page.keyboard.press("Escape")
    expect(dialog).not_to_be_visible()
    assert not any(r["action"] in {"import", "saveScan", "create", "saveRule"} for r in requests)

    click("预览频道或主帖")
    field.fill(post_link)
    click("只看这条主帖")
    single = dialog.get_by_label("选中当前已读取的 1 帖")
    expect(single).not_to_be_checked()
    expect(dialog.get_by_text(private_post(199)["title"], exact=True)).to_be_visible()
    dialog.get_by_role("button", name="预览", exact=True).click()
    expect_telegram(dialog, post_link)
    expect(dialog.get_by_role("link")).to_have_count(1)
    page.keyboard.press("Escape")
    expect(dialog).not_to_be_visible()
    expect(drafts).to_have_count(0)
    assert not any(r["action"] in {"import", "saveScan"} for r in requests)

    # Explicitly selecting a post saves a draft even in an empty library.
    click("预览频道或主帖")
    field.fill(post_link)
    click("只看这条主帖")
    single.check()
    page.keyboard.press("Escape")
    drafts.click()
    expect(dialog).to_contain_text(private["title"])
    expect(dialog).to_contain_text(private_post(199)["title"])
    expect(dialog).to_contain_text("已选 1 帖")
    fixture.screen(page, "library-drafts")
    click("丢弃草稿")
    dialog.last.get_by_role("button", name="取消", exact=True).click()
    expect(button("继续选帖")).to_be_visible()
    assert len(fixture.scans) == 1
    click("丢弃草稿")
    dialog.last.get_by_role("button", name="丢弃草稿", exact=True).click()
    expect(button("继续选帖")).not_to_be_visible()
    assert not fixture.scans and not imports and not fixture.library
    if dialog.count():
        page.keyboard.press("Escape")
    expect(drafts).to_have_count(0)

    click("预览频道或主帖")
    field.fill(post_link)
    click("只看这条主帖")
    expect(single).not_to_be_checked()
    # Hold the first history response until the user asks to pause.
    pending = []
    def pause_first(route):
        if route.request.post_data_json["action"] == "history" and not pending:
            pending.append(route)
            return
        route.fallback()
    page.route(fixture.ORIGIN + "/api", pause_first)
    with page.expect_request(lambda r: r.url == fixture.ORIGIN + "/api" and r.post_data_json["action"] == "history"):
        click("预览整个频道")
    click("暂停读取")
    intercept(pending[0])
    expect(dialog).to_contain_text("频道尚未读完 · 12 帖")
    page.unroute(fixture.ORIGIN + "/api", pause_first)
    click("继续读取全部")
    expect(dialog).to_contain_text("频道已读完 · 21 帖")
    expect(select_all).to_be_enabled()
    expect(dialog.locator('input[type="checkbox"]:checked')).to_have_count(0)
    assert not imports and not fixture.library

    field.fill("https://t.me/unmanaged/21")
    click("只看这条主帖")
    expect(dialog).to_contain_text("管理权限")
    expect(dialog).to_be_visible()
    for action in ("下载一次", "自动订阅"):
        expect(dialog.get_by_role("button", name=action)).to_have_count(0)
    field.fill(expired)
    expect(button("只看这条主帖")).not_to_be_visible()
    before = len(requests)
    click("预览整个频道")
    expect(dialog).to_contain_text("邀请链接已失效")
    assert not any(r["action"] in {"history", "import", "saveScan"} for r in requests[before:])

    field.fill(invite)
    click("预览整个频道")
    dialog.get_by_label("选中当前已读取的 5 帖").check()
    page.keyboard.press("Escape")
    expect(dialog).not_to_be_visible()
    assert len(fixture.scans) == 1
    saved = next(iter(fixture.scans.values()))["snapshot"]["read"]
    assert saved["source"] == fixture.channel["id"] and len(saved["selected"]) == 5
    for link in (invite, expired):
        uses = [r for r in requests if link in str(r)]
        assert len(uses) == 1 and uses[0]["action"] == "resolve" and uses[0]["libraryPreview"] is True
    page.reload()
    expect(drafts).to_be_visible()
    click("下载任务")
    expect(page.get_by_text("还没有下载批次", exact=True)).to_be_visible()
    expect(page.locator("#main > section:visible")).not_to_contain_text(fixture.channel["title"])
    expect(button("回到选帖")).to_have_count(0)
    expect(drafts).to_have_count(0)
    click("资源库")
    drafts.click()
    expect(dialog).to_contain_text(fixture.channel["title"])
    expect(dialog).to_contain_text("已选 5 帖")
    click("继续选帖")
    expect(dialog.get_by_label("选中当前已读取的 5 帖")).to_be_checked()
    click("收录所选 5 帖")
    expect(dialog).to_contain_text("已选待处理 2 帖 · 未确认 3 帖")
    expect(button("核对收录结果")).to_be_enabled()
    assert next(iter(fixture.scans.values()))["snapshot"]["unconfirmed"] == ["1", "2", "3"]
    page.reload()
    drafts.click()
    expect(dialog).to_contain_text("有 3 帖待核对收录结果")
    click("继续选帖")
    expect(button("收录所选 5 帖")).not_to_be_visible()
    click("核对收录结果")
    expect(dialog).to_contain_text("本机服务未响应")
    expect(button("收录所选 5 帖")).not_to_be_visible()
    click("核对收录结果")
    expect(button("收录所选 3 帖")).to_be_enabled()
    assert checks == [["1", "2", "3"]] * 2 and imports == [["1", "2", "3"]]
    click("收录所选 3 帖")
    expect(dialog).not_to_be_visible()
    expect(drafts).to_have_count(0)
    assert imports == [["1", "2", "3"], ["3", "4", "5"]] and not fixture.scans
    assert [p["id"] for p in fixture.library] == ["1", "2", "3", "4", "5"]

    first = page.get_by_role("article").filter(has_text=source[0]["title"])
    second = page.get_by_role("article").filter(has_text=source[1]["title"])
    origin = "https://t.me/c/123456/1"
    expect_telegram(first, origin)
    click("列表")
    expect_telegram(second, "https://t.me/c/123456/2")
    fixture.screen(page, "library-list")
    click("卡片")
    first.get_by_role("button", name="查看详情").click()
    expect(dialog.get_by_text(source[0]["text"], exact=True)).to_be_visible()
    expect_telegram(dialog, origin)
    row = lambda name: dialog.locator(".line").filter(has_text=name)
    expect_telegram(row("主帖图片.jpg"), origin + "?single")
    expect_telegram(row("主帖视频.mp4"), "https://t.me/c/123456/2?single")
    expect_telegram(row("评论视频.mp4"), origin + "?comment=3")
    # Even when a previous server includes local file metadata, browsing has no download controls.
    fixture.assert_browse_only(dialog)
    expect(dialog).not_to_contain_text(r"D:\Private")
    expect(dialog.get_by_text("评论音频25.ogg")).not_to_be_visible()
    dialog.get_by_role("button", name="下一页").click()
    expect(dialog.get_by_text("评论音频25.ogg")).to_be_visible()
    expect_telegram(row("评论音频25.ogg"), origin + "?comment=25")
    kinds = dialog.get_by_label("按媒体类型筛选")
    kinds.select_option("photo")
    expect(dialog.get_by_text("主帖图片.jpg")).to_be_visible()
    expect(dialog.get_by_text("评论图片.jpg")).to_be_visible()
    expect_telegram(row("评论图片.jpg"), origin + "?comment=4")
    expect(dialog.get_by_text("主帖视频.mp4")).not_to_be_visible()
    expect(dialog.get_by_text("评论视频.mp4")).not_to_be_visible()
    expect(dialog.get_by_role("button", name="下一页")).not_to_be_visible()
    main = dialog.get_by_role("button", name="主帖附件", exact=True)
    main.click()
    expect(main).to_have_attribute("aria-pressed", "true")
    expect(dialog.get_by_text("主帖图片.jpg")).to_be_visible()
    expect(dialog.get_by_text("评论图片.jpg")).not_to_be_visible()
    dialog.get_by_role("button", name="评论区媒体", exact=True).click()
    kinds.select_option("video")
    expect(dialog.get_by_text("评论视频.mp4")).to_be_visible()
    expect(dialog.get_by_text("主帖视频.mp4")).not_to_be_visible()
    fixture.screen(page, "library-filters")
    dialog.get_by_role("button", name="全部", exact=True).click()
    kinds.select_option("")
    expect(dialog.get_by_text("主帖视频.mp4")).to_be_visible()
    expect(dialog.get_by_text("评论图片.jpg")).to_be_visible()
    assert not created and not fixture.tasks and not fixture.rules
    page.keyboard.press("Escape")

    # Unselected posts in the same channel must not keep a completed draft alive.
    click("预览频道或主帖")
    field.fill(post_link)
    click("预览整个频道")
    expect(dialog).to_contain_text("频道已读完 · 21 帖")
    dialog.get_by_role("checkbox", name=private_post(210)["title"]).check()
    click("收录所选 1 帖")
    expect(dialog).not_to_be_visible()
    expect(drafts).to_have_count(0)
    assert imports[-1] == ["210"] and not fixture.scans
    verify_deleted_posts(page)

    click("新建下载")
    click("机器人")
    page.get_by_placeholder("@机器人或原资源链接").fill("@sample_bot")
    click("读取当前页")
    page.get_by_label("选择当前已读取的 2 项").check()
    click("下一页")
    expect(page.get_by_text("原消息.mp4", exact=False)).not_to_be_visible()
    click("核对本次结果")
    expect(page.get_by_text("机器人已修改原消息", exact=False)).to_be_visible()
    expect(page.get_by_label("保留文件.mp4")).to_be_checked()
    expect(page.get_by_label("替换文件.mp4")).not_to_be_checked()
    page.get_by_label("替换文件.mp4").check()
    fixture.screen(page, "edited-bot")
    click("下载已选项")
    click("确认加入队列")
    expect(dialog).to_contain_text("下载来源")
    assert steps == ["read", "next", "check"]
    assert created[-1] == ["7", "replacement"]
    page.keyboard.press("Escape")
    click("新建下载")
    click("机器人")
    page.get_by_placeholder("@机器人或原资源链接").fill("@sample_bot")
    page.get_by_label("从当前页自动翻页，直到末页").check()
    click("读取当前页")
    click("允许自动翻页")
    expect(page.get_by_text("机器人已修改原消息", exact=False)).to_be_visible()
    expect(button("下一页")).to_be_enabled()
    expect(page.get_by_label("替换文件.mp4")).not_to_be_checked()
    page.wait_for_timeout(500)
    assert steps == ["read", "next", "check"] * 2
    assert created == [["7", "replacement"]]
    assert not fixture.errors, fixture.errors


if __name__ == "__main__":
    fixture.DIST = Path(os.getenv("TE_UI_DIST", fixture.DIST)).resolve()
    fixture.handle = handle
    fixture.failed = fixture.lose_response = False
    fixture.status.update(authorized=True, stage="READY", online=True, accountId="sample", generation=3)
    with sync_playwright() as pw:
        chrome = pw.chromium.launch(executable_path=str(fixture.CHROME) if fixture.CHROME.exists() else None)
        try:
            verify(chrome.new_page(locale="zh-CN", service_workers="block"))
            print("Passed channel and invite previews, import recovery, media browsing, deleted posts and bot edits.")
        finally:
            chrome.close()
