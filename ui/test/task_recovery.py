"""Exercise recovery and combined library filters in Chrome with local fixtures only."""
import os
from pathlib import Path
import sys

from playwright.sync_api import expect, sync_playwright

sys.dont_write_bytecode = True
import browser as fixture

MIB = 1024 * 1024
task = dict(
    id="recovery", title="在途下载", source="样例", state="running", dir=r"D:\原目录",
    dup="skip", count=2, totalFiles=2, saved=1, skipped=0, revision=15, partialBytes=MIB,
    bytes=3 * MIB, totalBytes=6 * MIB, speed=1024, files=[
        dict(id="ok", name="完成.mp4", state="completed", bytes=2*MIB, size=2*MIB, path=r"D:\原目录\完成.mp4",
             local="saved", hasSource=True),
        dict(id="part", name="继续.mp4", state="running", bytes=MIB, size=4*MIB, path=""),
    ],
)
posts = [
    dict(fixture.post(i), title=title, tags=tags)
    for i, (title, tags) in enumerate([
        ("山林晨光", ["#晨雾", "#山野"]),
        ("山林溪水", ["#晨雾"]),
        ("山林散步", ["#山野"]),
        ("海边", ["#晨雾"]),
    ], 1)
]
edits, filters, file_requests = [], [], []


def handle(req):
    action = req["action"]
    if action == "status":
        return fixture.status
    assert req["accountId"] == "sample" and req["generation"] == 3
    if action == "library":
        q, tags = req["q"], req["tags"]
        filters.append((q, tags))
        rows = [p for p in posts if q in p["title"] and set(tags).issubset(p["tags"])]
        return dict(items=rows, total=len(rows), channels=[fixture.channel])
    if action in ("rules", "scans"):
        return dict(items=[])
    if action == "tasks":
        active = int(task["state"] == "running")
        counts = dict(all=1, active=active, paused=1-active, attention=0, waiting=0, completed=0)
        return dict(items=[task], total=1, counts=counts)
    if action == "task":
        if req["id"] == "repair-one":
            return dict(task, id="repair-one", title="补下载 · 完成.mp4", files=[], totalFiles=1)
        assert req["id"] == task["id"]
        return task
    if action == "checkDir":
        assert req["dir"] in (r"E:\空间不足", r"E:\新目录", r"E:\重头下载")
        return dict(exists=True, nonEmpty=False, freeBytes=1 if req["dir"] == r"E:\空间不足" else 20*MIB)
    if action == "taskAction":
        assert req["id"] == task["id"]
        if req["op"] in ("source", "redownload"):
            assert req["fileId"] == "ok" and "media" not in req and "dir" not in req
            file_requests.append(req["op"])
            if req["op"] == "source":
                return fixture.post(2)
            assert task["files"][0]["local"] == "missing"
            task["files"][0]["replacementId"] = "repair-one"
            return dict(id="repair-one", existing=False)
        edits.append(req)
        if req["op"] == "pause":
            assert task["state"] == "running"
            task.update(state="paused", speed=0)
            task["files"][1]["state"] = "queued"
        else:
            assert req["op"] == "relocate" and task["state"] == "paused"
            assert req["revision"] == task["revision"]
            task["dir"] = req["dir"]
            if req["restartPartial"]:
                task.update(partialBytes=0, bytes=2*MIB)
                task["files"][1]["bytes"] = 0
        task["revision"] += 1
        return dict(ok=True)
    raise AssertionError(f"Unexpected operation {action}")


def intercept(route):
    req = route.request
    if req.url == fixture.ORIGIN + "/api" and req.post_data_json.get("action") == "checkDir":
        if req.post_data_json["dir"] == "invalid":
            return route.fulfill(status=400, json={"error": "请输入完整路径"})
    return fixture.intercept(route)


def check(page):
    page.set_default_timeout(5000)
    page.route("**/*", intercept)
    page.on("pageerror", lambda error: fixture.errors.append(str(error)))
    page.goto(fixture.ORIGIN + "/#token=" + fixture.TOKEN)
    click = lambda name: page.get_by_role("button", name=name, exact=True).first.click()

    cards = page.locator(".library article")
    query = page.get_by_label("搜索收录内容")
    expect(cards).to_have_count(4)
    query.fill("山林")
    expect(cards).to_have_count(3)
    click("#晨雾")
    expect(cards).to_have_count(2)
    click("#山野")
    expect(cards).to_have_count(1)
    expect(cards).to_contain_text("山林晨光")
    assert filters[-1] == ("山林", ["#晨雾", "#山野"])
    click("移除标签 #晨雾")
    expect(cards).to_have_count(2)
    expect(cards.nth(1)).to_contain_text("山林散步")
    assert filters[-1] == ("山林", ["#山野"])
    click("移除标签 #山野")
    expect(cards).to_have_count(3)
    expect(query).to_have_value("山林")
    assert filters[-1] == ("山林", [])
    click("清除筛选")
    expect(cards).to_have_count(4)
    expect(query).to_have_value("")

    click("下载任务")
    click("暂停")
    expect(page.locator(".item .status")).to_have_text("已暂停")
    click("详情")
    dialog = page.get_by_role("dialog", name="在途下载")
    expect(dialog).to_contain_text("未完成文件已保留 1 MB")
    expect(dialog).to_contain_text("已写入 1 MB / 4 MB")
    confirm = page.get_by_role("dialog", name="更换本批的保存目录？")
    new_dir = page.get_by_label("新的保存目录")
    start_over = page.get_by_role("checkbox", name="无法读取原断点，从头下载未完成的文件")
    click("更换保存目录")
    expect(new_dir).to_have_value(r"D:\原目录")
    expect(start_over).not_to_be_checked()
    expect(dialog).to_contain_text("默认校验并复制 1 MB 的断点")

    for target, msg in [(r"D:\原目录", "与原目录不同"), ("invalid", "请输入完整路径"), (r"E:\空间不足", "新目录空间不足")]:
        new_dir.fill(target)
        click("检查并更换")
        expect(dialog).to_contain_text(msg)
        expect(new_dir).to_be_focused()
        expect(confirm).not_to_be_visible()
        assert [e["op"] for e in edits] == ["pause"]

    new_dir.fill(r"E:\新目录")
    click("检查并更换")
    expect(confirm).to_contain_text("将校验并复制 1 MB 的断点")
    expect(confirm).to_contain_text("修改后仍保持暂停")
    expect(confirm).not_to_contain_text("从头下载")
    confirm.get_by_role("button", name="取消").click()
    expect(new_dir).to_have_value(r"E:\新目录")
    assert len(edits) == 1
    click("检查并更换")
    click("更换目录")
    expect(dialog.get_by_text(r"E:\新目录", exact=True)).to_be_visible()
    expect(dialog).to_contain_text("已暂停")
    expect(dialog).to_contain_text(r"D:\原目录\完成.mp4")
    assert edits[-1]["revision"] == 16 and edits[-1]["restartPartial"] is False

    click("更换保存目录")
    new_dir.fill(r"E:\重头下载")
    start_over.check()
    click("检查并更换")
    expect(confirm).to_contain_text("从头下载未完成的文件")
    expect(confirm).not_to_contain_text("校验并复制")
    expect(confirm).to_contain_text("已保存的文件留在原处")
    expect(confirm).to_contain_text("修改后仍保持暂停")
    click("更换目录")
    expect(dialog.get_by_text(r"E:\重头下载", exact=True)).to_be_visible()
    expect(dialog).to_contain_text("已暂停")
    expect(dialog.get_by_role("button", name="继续", exact=True)).to_be_visible()
    assert edits[-1]["revision"] == 17 and edits[-1]["restartPartial"] is True
    assert [e["op"] for e in edits] == ["pause", "relocate", "relocate"]
    click("查看原帖")
    origin = page.get_by_role("dialog", name="来源主帖")
    expect(origin).to_contain_text("山间日出 #风光")
    expect(origin.get_by_role("link")).to_have_attribute("href", "https://t.me/c/123456/2")
    origin.get_by_role("button", name="关闭").first.click()
    expect(dialog).to_be_visible()
    assert file_requests == ["source"]
    for local, label in [("offline", "位置不可访问"), ("invalid", "文件已变化"), ("missing", "原位置缺少文件")]:
        task["files"][0]["local"] = local
        dialog.get_by_role("button", name="关闭", exact=True).click()
        click("详情")
        expect(dialog).to_contain_text(label)
        if local != "missing":
            expect(dialog.get_by_role("button", name="补下载此文件")).to_have_count(0)
    click("补下载此文件")
    confirm_one = page.get_by_role("dialog", name="仅补下载这一个文件？")
    expect(confirm_one).to_contain_text(r"D:\原目录\完成.mp4")
    confirm_one.get_by_role("button", name="取消").click()
    assert file_requests == ["source"]
    click("补下载此文件")
    click("确认补下载")
    click("查看补下载")
    expect(page.get_by_role("dialog", name="补下载 · 完成.mp4")).to_be_visible()
    click("返回原任务")
    expect(dialog).to_be_visible()
    expect(dialog.get_by_role("button", name="补下载此文件")).to_have_count(0)
    assert file_requests == ["source", "redownload"]
    fixture.screen(page, "task-recovery")
    assert not fixture.errors, fixture.errors


if __name__ == "__main__":
    fixture.DIST = Path(os.getenv("TE_UI_DIST", fixture.DIST)).resolve()
    fixture.status.update(stage="READY", authorized=True, online=True, accountId="sample",
                          generation=3, displayName="测试")
    fixture.handle = handle
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=str(fixture.CHROME) if fixture.CHROME.exists() else None)
        try:
            check(browser.new_page(locale="zh-CN", service_workers="block"))
            print("Passed tags, paused task relocation, source preview, offline handling and single-file recovery.")
        finally:
            browser.close()
