"""Offline browser checks for the subscription rollup and individual downloads."""
import os
from pathlib import Path
import re
import sys

from playwright.sync_api import expect, sync_playwright

sys.dont_write_bytecode = True
import browser as fixture

original = fixture.handle
opened = []
operations = []


def task(key, title, count, saved, state="completed", **extra):
    return dict(id=key, title=title, source=title, count=count, saved=saved, skipped=0,
                state=state, bytes=saved * 1048576, totalBytes=count * 1048576,
                speed=0, created=fixture.now, updated=fixture.now, dir=fixture.prefs["dir"],
                dup="skip", **extra)


batches = [
    task(f"batch-{i}", "自动下载", count, saved, state, ruleId="r1", batchNumber=i)
    for i, count, saved, state in [(3, 30, 9, "running"), (5, 9, 0, "queued"),
                                   (4, 18, 0, "queued"), (2, 28, 0, "queued"),
                                   (1, 30, 30, "completed")]
]
singles = [task("photos", "评论图片", 4, 4), task("video", "主帖视频", 1, 1)]


def handle(req):
    if req["action"] == "tasks":
        assert req["groupByRule"] and not req.get("ruleId")
        paused = int(batches[0]["state"] == "paused")
        summary = dict(total=5, active=1-paused, waiting=3, completed=1, paused=paused, attention=0)
        if req.get("expandRuleId"):
            assert req["expandRuleId"] == "r1" and not req.get("batchOffset")
            summary.update(items=batches, offset=0)
        group = task("rule:r1", "自动下载", 115, 39, "queued" if paused else "running", ruleId="r1", batches=summary)
        counts = dict(all=3, active=1-paused, waiting=paused, completed=2, paused=0, attention=0)
        return dict(items=[group, *singles], total=3, counts=counts, canRestore=False)
    if req["action"] == "taskAction":
        assert req["id"] == "batch-3"
        operations.append(req["op"])
        batches[0]["state"] = {"pause": "paused", "resume": "running"}[req["op"]]
        return dict(ok=True)
    if req["action"] == "task":
        opened.append(req["id"])
        row = next(t for t in batches + singles if t["id"] == req["id"])
        file = dict(id="item", name=req["id"] + ".mp4", state="completed", size=1048576)
        return dict(row, files=[file], totalFiles=row["count"], partialBytes=0, revision=1)
    return original(req)


def check(page):
    page.set_default_timeout(5000)
    page.route("**/*", fixture.intercept)
    page.on("pageerror", lambda error: fixture.errors.append(str(error)))
    page.goto(fixture.ORIGIN + "/#token=" + fixture.TOKEN)
    page.get_by_role("button", name="下载任务", exact=True).click()
    rows = page.locator(".task-list > .item")
    children = page.locator(".batch-list .item")
    group = rows.filter(has_text="自动下载")
    expect(rows).to_have_count(3)
    expect(group).to_have_count(1)
    expect(group).to_contain_text(re.compile(r"39\s*/\s*115"))
    expect(children).to_have_count(0)
    fixture.screen(page, "grouped")

    group.get_by_role("button", name="展开批次").click()
    expect(children).to_have_count(5)
    expect(rows).to_have_count(3)
    fixture.screen(page, "batches")
    running = children.filter(has_text=re.compile(r"第\s*3\s*批"))
    running.get_by_role("button", name="暂停", exact=True).click()
    expect(group).to_contain_text("1 批暂停")
    running.get_by_role("button", name="继续", exact=True).click()
    expect(group).to_contain_text("1 批进行中")
    expect(children.filter(has_text="排队中")).to_have_count(3)
    assert operations == ["pause", "resume"]
    first = children.filter(has_text=re.compile(r"第\s*1\s*批"))
    first.get_by_role("button", name="详情").click()
    dialog = page.get_by_role("dialog")
    expect(dialog).to_contain_text("batch-1.mp4")
    assert opened[-1] == "batch-1"
    page.keyboard.press("Escape")
    group.get_by_role("button", name="收起批次").click()
    expect(children).to_have_count(0)
    expect(rows).to_have_count(3)
    rows.filter(has_text="主帖视频").get_by_role("button", name="详情").click()
    expect(dialog).to_contain_text("video.mp4")
    assert opened[-1] == "video" and not fixture.errors, fixture.errors


if __name__ == "__main__":
    fixture.DIST = Path(os.getenv("TE_UI_DIST", fixture.DIST)).resolve()
    fixture.status.update(stage="READY", authorized=True, online=True, accountId="sample",
                          generation=3, displayName="测试")
    fixture.handle = handle
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=str(fixture.CHROME) if fixture.CHROME.exists() else None)
        try:
            check(browser.new_page(locale="zh-CN", service_workers="block"))
            print("Passed subscription summary, batch expansion, pause, resume and detail routing.")
        finally:
            browser.close()
