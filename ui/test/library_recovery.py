"""Chrome checks for lost import replies, independent file filters and edited bot messages."""
import os
from pathlib import Path
import sys

from playwright.sync_api import expect, sync_playwright

sys.dont_write_bytecode = True
import browser as fixture

default_handle = fixture.handle
source = [fixture.post(i) for i in range(1, 6)]
library_files = [
    dict(fixture.media(1), name="主帖图片.jpg", kind="photo", local="none"),
    dict(fixture.media(2), name="主帖视频.mp4", local="none"),
    dict(fixture.media(3, "comment"), name="评论视频.mp4", local="none"),
    dict(fixture.media(4, "comment"), name="评论图片.jpg", kind="photo", local="none"),
]
original = dict(fixture.media(6, "bot"), name="原消息.mp4", chatId="42")
changed = dict(original, name="替换文件.mp4", uniqueId="replacement", remoteId="new")
untouched = dict(fixture.media(7, "bot"), name="保留文件.mp4", chatId="42")
imports, checks, steps, created = [], [], [], []


def handle(body):
    action = body["action"]
    if action == "history":
        return dict(channel=fixture.channel, items=source, cursor=None, done=True)
    if action == "library" and "checkImported" in body:
        ids = body["checkImported"]
        checks.append(ids)
        return dict(imported=[p["id"] for p in fixture.library if p["id"] in ids])
    if action == "import":
        imports.append([p["id"] for p in body["posts"]])
    if action == "libraryPost":
        return dict(fixture.post(1), done=True, cursor=None, media=library_files)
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
        if body["action"] == "import" and not imports:
            imports.append([p["id"] for p in body["posts"]])
            fixture.library.extend(body["posts"][:2])
            return route.abort()
        if body["action"] == "library" and "checkImported" in body and not checks:
            checks.append(body["checkImported"])
            return route.abort()
    return fixture.intercept(route)


def verify(page):
    page.set_default_timeout(5000)
    page.route("**/*", intercept)
    page.on("pageerror", lambda error: fixture.errors.append(str(error)))
    page.goto(fixture.ORIGIN + "/#token=" + fixture.TOKEN)
    button = lambda name: page.get_by_role("button", name=name, exact=True).first
    click = lambda name: button(name).click()
    dialog = page.get_by_role("dialog")

    click("导入我的频道")
    page.get_by_label("搜索频道或粘贴链接").fill("@example")
    click("读取第一页")
    page.get_by_label("选中当前已读取的 5 帖").check()
    click("收录所选 5 帖")
    expect(dialog).to_contain_text("已选待处理 2 帖 · 未确认 3 帖")
    expect(button("核对收录结果")).to_be_enabled()
    assert next(iter(fixture.scans.values()))["snapshot"]["unconfirmed"] == ["1", "2", "3"]
    page.reload()
    click("下载任务")
    click("回到选帖")
    expect(button("收录所选 5 帖")).not_to_be_visible()
    click("核对收录结果")
    expect(dialog).to_contain_text("本机服务未响应")
    expect(button("收录所选 5 帖")).not_to_be_visible()
    click("核对收录结果")
    expect(button("收录所选 3 帖")).to_be_enabled()
    assert checks == [["1", "2", "3"]] * 2 and imports == [["1", "2", "3"]]
    click("收录所选 3 帖")
    expect(dialog).not_to_be_visible()
    assert imports == [["1", "2", "3"], ["3", "4", "5"]] and not fixture.scans
    assert [p["id"] for p in fixture.library] == ["1", "2", "3", "4", "5"]

    click("查看文件")
    main = dialog.get_by_role("group", name="主帖附件类型")
    replies = dialog.get_by_role("group", name="评论区媒体类型")
    main.get_by_text("图片", exact=True).click()
    replies.get_by_text("视频", exact=True).click()
    expect(dialog.get_by_text("主帖视频.mp4")).not_to_be_visible()
    expect(dialog.get_by_text("评论图片.jpg")).not_to_be_visible()
    click("选择当前未下载")
    expect(button("下载所选 2 项")).to_be_enabled()
    main.get_by_text("视频", exact=True).click()
    expect(page.get_by_label("选择 主帖视频.mp4")).not_to_be_checked()
    main.get_by_text("图片", exact=True).click()
    expect(dialog).to_contain_text("有 1 项被筛选隐藏")
    click("取消隐藏项的勾选")
    expect(button("下载所选 1 项")).to_be_enabled()
    main.get_by_text("视频", exact=True).click()
    expect(page.get_by_label("选择 主帖图片.jpg")).not_to_be_checked()
    page.get_by_label("选择 主帖图片.jpg").check()
    fixture.screen(page, "separate-library-filters")
    click("下载所选 2 项")
    click("加入队列")
    expect(dialog).to_contain_text("下载来源")
    assert created == [["1", "3"]]
    page.keyboard.press("Escape")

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
    assert len(created) == 2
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
            print("Passed import reconciliation across reload, separate media filters and in-place bot edits.")
        finally:
            chrome.close()
