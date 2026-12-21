"""Offline production-build smoke test. No server or Telegram account is used."""
import os
import tempfile
from pathlib import Path
from time import time
from urllib.parse import urlparse

from playwright.sync_api import sync_playwright

DIST = Path(os.getenv("TE_UI_DIST", Path(__file__).resolve().parents[1] / "dist")).resolve()
DESKTOP_MOCK = Path(__file__).with_name("desktop.js")
CHROME = Path("C:/Program Files/Google/Chrome/Application/chrome.exe")
ORIGIN = "https://desk.invalid"
now = int(time())
prefs = dict(dir=r"D:\Downloads", dup="skip", parallel=3, reserveMb=1024, cacheMb=512)
status = dict(
    platform="linux", stage="DISCONNECTED", nativeLoaded=True, nativeVersion="1", apiId=None, hasApiHash=False,
    accountId=None, generation=0, authorized=False, online=False, displayName=None,
    proxy=dict(type="SYSTEM", host="", port=0, username="", hasPassword=False),
    prefs=prefs, version="2.5.0", summary=dict(active=0, attention=0), trayAvailable=True
)
channel = dict(id="-100123456", title="自然摄影 · 合集", managed=True)


def media(n, zone="main"):
    return dict(id=f"{zone}-{n}", chatId=channel["id"], messageId=str(n << 20), fileId=n,
                uniqueId=str(n), remoteId=str(n), size=n * 1048576, kind="video", date=now,
                name=f"山间日出-{n}.mp4", thumbnail=False, zone=zone)


def post(n):
    return dict(id=str(n), chatId=channel["id"], channelTitle=channel["title"], messageId=str(n << 20),
                title=f"日出与云海 · 第 {n} 辑", text="山间日出 #风光", main=[media(n)], date=now,
                managed=True, complete=True, unseen=0, saved=0, files=1, done=False)


calls, rules, tasks, scans, library, errors = [], [], [], {}, [], []
bulk, failed, lose_response = False, True, True
scan_case = ""


class CommandError(Exception):
    """A confirmed command failure returned by Rust."""


class LostReply(Exception):
    """An interrupted command with unknown outcome."""


def handle(v):
    global bulk, failed, lose_response
    action = v["action"]
    calls.append(v)
    if action == "quit":
        return dict(ok=True)
    if action == "status":
        return status
    if action == "config":
        status.update(apiId=v["apiId"], hasApiHash=True, proxy=v["proxy"])
        return status
    if action == "connect":
        status.update(stage="WAIT_PHONE")
        return status
    if action == "auth":
        if v["kind"] == "phone":
            status.update(stage="WAIT_CODE")
        elif v["kind"] == "code":
            status.update(stage="READY", authorized=True, online=True, accountId="234567",
                          generation=1, displayName="桌面测试")
        return status
    if action == "testProxy":
        return dict(level="INFO", message="使用直连", milliseconds=None)
    if action == "diagnostics":
        return dict(version="2.0", nativeLoaded=True, root="D:/Test", cacheBytes=0, freeBytes=1000000)
    assert v["accountId"] == status["accountId"] and v["generation"] == status["generation"]
    if action in ("library", "libraryPost", "syncPost") and "checkImported" not in v:
        assert v["browseOnly"] is True
    if action == "library":
        return dict(items=library, total=len(library), channels=[channel] if library else [])
    if action == "libraryPost":
        return dict(post(1), media=[dict(media(1), local="none")], cursor=None)
    if action == "syncPost":
        assert v["id"] == "1"
        return dict(post(1), done=True, cursor=None, files=2, unseen=1,
                    media=[dict(media(1), local="none"), dict(media(3, "comment"), unseen=True, local="queued")])
    if action == "import":
        invalid = []
        for p in v["posts"]:
            if failed and p["id"] == "2":
                invalid.append(dict(id="2", reason="该帖暂时不可读"))
                failed = False
            else:
                library.append(p)
        return dict(added=len(v["posts"]) - len(invalid), failed=invalid)
    if action == "rules":
        return dict(items=rules)
    if action == "checkDir":
        return dict(freeBytes=1024**3, exists=True, nonEmpty=False)
    if action == "saveRule":
        f = v["rule"]
        rule = dict(f, id="r", revision=f["revision"]+1, name=f["name"] or channel["title"],
                    chatId=channel["id"], channelTitle=channel["title"], state="watching",
                    saved=2, skipped=1, bytes=5242880, review=0, checked=4, nextAt=now+300,
                    lastAt=now, issue="", latest=None)
        rules[:] = [rule]
        return rule
    if action == "scans":
        items = [dict(row) for row in scans.values() if not v.get("id") or row["id"] == v["id"]]
        if v.get("summary"):
            for item in items:
                snapshot = item.pop("snapshot")
                read, prepared = snapshot["read"], snapshot.get("prepared")
                item["progress"] = dict(posts=len(read["posts"]), selected=len(read["selected"]),
                                        files=len(prepared["selected"]) if prepared else None)
                if item["kind"] == "import":
                    item["progress"]["unconfirmed"] = len(snapshot.get("unconfirmed", []))
                    if len(read["posts"]) == 1:
                        item["progress"]["postTitle"] = read["posts"][0]["title"]
        return dict(items=items)
    if action == "saveScan":
        scans[v["id"]] = dict(v, updated=now)
        return dict(ok=True, paused=v["state"] == "paused")
    if action == "forgetScan":
        scans.pop(v["id"], None)
        return dict(ok=True)
    if action == "channels":
        return dict(items=[channel], partial=False)
    if action == "resolve":
        if scan_case == "different-channel":
            return dict(channel, id="-100000001")
        return channel
    if action == "history":
        return dict(channel=channel, items=[post(1), post(2)], cursor=None, done=True)
    if action == "post":
        return post(1)
    if action == "comments":
        if scan_case:
            base = dict(hasDiscussion=True, threadId="12", threadChatId="-100000012")
            if v.get("cursor"):
                assert v["cursor"] == "older"
                return dict(base, items=[media(4, "comment")], cursor=None, done=True, tailMessageId="4")
            items = [media(6, "comment"), media(5, "comment")]
            if scan_case == "changed":
                items[1]["uniqueId"] = "edited-5"
                items.insert(0, media(7, "comment"))
            return dict(base, items=items, cursor="older", done=False, tailMessageId="5")
        return dict(items=[media(3, "comment")], cursor=None, done=True, hasDiscussion=True)
    if action == "bot":
        return dict(items=[media(4, "bot")], title="样例机器人", botId="12345",
                    token="bot-session", hasNext=False, waiting=False, waitSeconds=0)
    if action == "create":
        files = [dict(f, state="running", bytes=0, issue="") for f in v["media"]]
        bot = files[0]["zone"] == "bot"
        task = dict(id=str(len(tasks)+1), title=v["title"], source=v["source"], ruleId=None,
                    dir=v["dir"], dup=v["dup"], state="attention" if bot else "running",
                    count=len(files), saved=0, skipped=0, bytes=512, totalBytes=sum(f["size"] for f in files),
                    speed=1024, nextAt=0, created=now, updated=now, bot=bot, needsEntry=bot,
                    ruleHeld=False, hasEntry=False, issue="原文件已失效" if bot else "",
                    files=files, totalFiles=len(files), operationId=v["operationId"])
        tasks.append(task)
        if lose_response:
            lose_response = False
            raise LostReply
        return task
    if action == "lookup":
        return dict(task=next(t for t in tasks if t["operationId"] == v["operationId"]))
    if action == "tasks":
        counts = dict(all=len(tasks), active=1, waiting=0, attention=0, paused=0, completed=0)
        return dict(items=tasks, total=len(tasks), counts=counts, canRestore=bulk)
    if action == "task":
        return next(t for t in tasks if t["id"] == v["id"])
    if action == "taskAction" and v["op"] == "repair":
        tasks[-1]["hasEntry"] = True
        return dict(ok=True)
    if action == "pauseScope":
        return dict(token="scope", tasks=1, rules=1, scans=0)
    if action in ["pauseAll", "restoreAll"]:
        if action == "pauseAll":
            assert v["token"] == "scope"
        bulk = action == "pauseAll"
        return dict(applied=2, unchanged=0)
    raise AssertionError(action)


def static_asset(route):
    req = route.request
    try:
        assert req.method == "GET" and req.url.startswith(ORIGIN + "/"), req.url
        path = urlparse(req.url).path
        asset = DIST / (path[1:] or "index.html")
        assert asset.resolve().is_relative_to(DIST) and asset.is_file(), path
        return route.fulfill(path=asset)
    except Exception as e:
        errors.append(repr(e))
        return route.abort()


def mount(page, handler):
    def invoke(body):
        try:
            return {"ok": handler(body)}
        except CommandError as err:
            return {"error": str(err)}
        except LostReply:
            return {"lost": True}
        except Exception as err:
            errors.append(repr(err))
            raise

    page.route("**/*", static_asset)
    page.on("pageerror", lambda err: errors.append(str(err)))
    page.expose_function("__deskInvoke", invoke)
    page.add_init_script(path=DESKTOP_MOCK)
    page.goto(ORIGIN + "/index.html")


def screen(page, name):
    for width in [1366, 390, 320]:
        page.set_viewport_size(dict(width=width, height=800))
        page.wait_for_timeout(60)
        overflow = page.evaluate("document.documentElement.scrollWidth - window.innerWidth")
        assert overflow <= 1, (name, width, overflow)
        if os.getenv("DESK_SCREENSHOTS") and width != 320:
            page.screenshot(path=Path(tempfile.gettempdir()) / f"te-v2-{name}-{width}.png")
    page.set_viewport_size(dict(width=1366, height=800))


def assert_browse_only(view):
    # Include collapsed actions, but exclude the shared sidebar and other workspace pages.
    text = view.text_content()
    for label in ("下载", "跟踪此帖", "订阅", "查看任务", "查看位置", "校验", "检查路径",
                  "本地已保存", "文件缺失", "更改目录", "默认保存到", prefs["dir"]):
        assert label not in text, (label, text)
    assert not view.locator('input[type="checkbox"]:not(.library-tools .unseen input)').count()


def cancel_exit(page, location):
    assert page.get_by_role("button", name="退出应用", exact=True).count() == 1
    page.locator(location).get_by_role("button", name="退出应用", exact=True).click()
    dialog = page.get_by_role("dialog", name="退出资源台？")
    dialog.get_by_role("button", name="确认退出").wait_for()
    dialog.get_by_role("button", name="取消").click()
    dialog.wait_for(state="hidden")
    assert not any(c["action"] == "quit" for c in calls)


def hidden_startup(page):
    # Hold the first status reply until a window close request has reached Vue.
    page.set_default_timeout(4000)
    page.add_init_script("""
        Object.defineProperty(document, 'hidden', { value: true })
        document.addEventListener('readystatechange', () => {
          if (document.readyState === 'interactive')
            mockDesktop.holdNext = input => input.action === 'status'
        })
    """)
    mount(page, lambda body: dict(status, trayAvailable=False))
    page.wait_for_function("!!mockDesktop.release")
    page.evaluate("mockDesktop.requestQuit()")
    dialog = page.get_by_role("dialog", name="退出资源台？")
    dialog.wait_for()
    page.evaluate("mockDesktop.release()")
    page.get_by_text("关闭窗口时会询问是否退出应用。").wait_for()
    assert "托盘" not in dialog.inner_text()
    dialog.get_by_role("button", name="取消").click()
    assert page.evaluate("mockDesktop.completed.map(cmd => cmd.action)") == ["status"]
    assert not errors, errors
    page.close()


def check_media_selection(page):
    main = page.get_by_role("group", name="主帖附件")
    comments = page.get_by_role("group", name="评论区媒体")
    main.get_by_text("全部", exact=True).click()
    page.get_by_text("主帖全部媒体 + 评论视频", exact=True).wait_for()
    comments.get_by_text("全部", exact=True).click()
    page.get_by_text("主帖全部媒体 + 评论全部媒体", exact=True).wait_for()
    main.get_by_text("图片", exact=True).click()
    assert not main.get_by_label("全部", exact=True).is_checked()
    assert comments.get_by_label("全部", exact=True).is_checked()
    main.get_by_text("图片", exact=True).click()
    assert main.get_by_label("全部", exact=True).is_checked()
    main.get_by_text("全部", exact=True).click()
    page.get_by_text("评论全部媒体", exact=True).wait_for()
    comments.get_by_text("全部", exact=True).click()
    page.get_by_text("请至少选一种媒体。", exact=True).wait_for()
    page.get_by_role("button", name="保存并启用").click()
    page.get_by_role("alert").filter(has_text="至少选择一种要下载的媒体。").wait_for()
    assert not rules
    comments.get_by_text("视频", exact=True).click()


def flows(page):
    page.set_default_timeout(4000)
    button = lambda text: page.get_by_role("button", name=text, exact=True)
    click = lambda text: button(text).first.click()
    mount(page, handle)
    page.get_by_label("API ID").wait_for()
    page.get_by_role("link", name="Telegram 开发者页面").click()
    assert page.evaluate("mockDesktop.opened") == ["https://my.telegram.org"]
    page.evaluate("mockDesktop.requestQuit()")
    page.get_by_role("dialog").get_by_text("资源台会在托盘中运行", exact=False).wait_for()
    click("取消")
    assert not any(c["action"] == "quit" for c in calls)
    screen(page, "login")
    page.get_by_label("API ID").fill("1234")
    page.get_by_label("API Hash").fill("0" * 32)
    click("下一步")
    page.get_by_text("https_proxy", exact=False).wait_for()
    screen(page, "linux-proxy")
    page.get_by_label("联网方式").select_option("DIRECT")
    click("测试连接")
    page.get_by_text("使用直连", exact=False).wait_for()
    click("保存并连接")
    page.get_by_label("手机号码").fill("+10000000")
    click("获取验证码")
    page.get_by_label("Telegram 验证码").fill("00000")
    click("验证并继续")
    page.get_by_text("暂无收录的主帖", exact=True).wait_for()
    library_view = page.locator("#main > section:visible")
    assert_browse_only(library_view)
    assert library_view.get_by_role("button").count() == 1
    button("预览频道或主帖").wait_for()
    screen(page, "empty")
    cancel_exit(page, "#sidebar")
    click("收起侧栏")
    cancel_exit(page, "#sidebar")
    click("展开侧栏")
    page.set_viewport_size(dict(width=375, height=812))
    cancel_exit(page, ".mobile-head")
    page.set_viewport_size(dict(width=1366, height=800))
    click("自动订阅")
    click("新建订阅")
    click("选择文件夹")
    assert page.evaluate("mockDesktop.paths") == [prefs["dir"]]
    assert page.get_by_label("本地目录").input_value() == prefs["dir"]
    page.get_by_label("搜索频道或粘贴链接").fill("@example")
    click("新建下载")
    page.get_by_label("搜索频道或粘贴链接").fill("@other_channel")
    click("继续填写")
    assert page.get_by_label("搜索频道或粘贴链接").input_value() == "@example"
    check_media_selection(page)
    click("试匹配")
    page.get_by_text("试匹配 2 帖", exact=False).wait_for()
    screen(page, "editor")
    click("保存并启用")
    button("编辑").wait_for()
    assert rules[0]["main"] == [] and rules[0]["comments"] == ["video"]
    screen(page, "sub")
    click("编辑")
    page.get_by_label("订阅名称（可选）").fill("风光 · 新视频")
    click("保存更改")
    button("编辑").wait_for()
    assert rules[0]["revision"] == 2
    click("查看下载记录")
    click("返回订阅")
    click("新建下载")
    assert page.get_by_label("搜索频道或粘贴链接").input_value() == "@other_channel"
    page.get_by_label("搜索频道或粘贴链接").fill("@example")
    # A main-post-only selection must not request any comments.
    count = sum(c["action"] == "comments" for c in calls)
    page.get_by_role("group", name="主帖附件").get_by_text("全部", exact=True).click()
    page.get_by_role("group", name="评论区媒体").get_by_text("视频").click()
    page.get_by_text("主帖全部媒体", exact=True).wait_for()
    click("预览并选文件")
    page.get_by_label("选中当前已读取的 2 帖").check()
    click("准备所选文件")
    button("下载已选项").click()
    click("确认加入队列")
    click("查询创建结果")
    page.locator("dialog").wait_for()
    assert len(tasks) == 1 and tasks[0]["count"] == 2
    assert count == sum(c["action"] == "comments" for c in calls)
    page.keyboard.press("Escape")
    click("暂停全部")
    click("确认暂停")
    click("恢复上次暂停")
    click("确认恢复")
    button("恢复上次暂停").wait_for(state="hidden")
    screen(page, "tasks")
    click("新建下载")
    click("机器人")
    page.get_by_placeholder("@机器人或原资源链接").fill("@example_bot")
    click("读取当前页")
    page.get_by_label("选择当前已读取的 1 项").check()
    click("下载已选项")
    click("确认加入队列")
    page.locator("dialog").get_by_text("补充入口").click()
    page.get_by_label("带资源编号的原机器人链接").fill("https://t.me/example_bot?start=test")
    click("核对并保存")
    page.locator("dialog").get_by_text("重新请求").wait_for()
    assert all(c.get("op") != "recover" and c.get("step") != "next" for c in calls)
    page.locator("dialog").get_by_label("关闭").click()
    library_start = len(calls)
    click("资源库")
    click("预览频道或主帖")
    page.get_by_label("搜索频道或粘贴链接").fill("@example")
    click("预览整个频道")
    all_posts = page.get_by_label("选中当前已读取的 2 帖")
    all_posts.wait_for()
    assert not all_posts.is_checked()
    assert not any(c["action"] in {"saveScan", "import", "post"} for c in calls[library_start:])
    all_posts.check()
    click("收录所选 2 帖")
    page.get_by_text("该帖暂时不可读", exact=False).wait_for()
    click("收录所选 1 帖")
    page.locator("dialog").wait_for(state="hidden")
    button("查看详情").first.wait_for()
    assert len(library) == 2 and not scans
    assert_browse_only(library_view)
    screen(page, "library")
    click("查看详情")
    dialog = page.get_by_role("dialog")
    dialog.get_by_text(post(1)["text"], exact=True).wait_for()
    dialog.get_by_text(media(1)["name"], exact=True).wait_for()
    click("读取评论")
    dialog.get_by_text(media(3, "comment")["name"], exact=True).wait_for()
    assert_browse_only(dialog)
    screen(page, "details")
    page.keyboard.press("Escape")
    assert not any(c["action"] in {"checkDir", "create", "saveRule", "taskAction", "verify", "locate"}
                   for c in calls[library_start:])
    click("设置")
    button("注销本机登录").wait_for()
    page.get_by_role("heading", name="应用信息 · 2.5.0").wait_for()
    page.evaluate("path => mockDesktop.selected = path", r"D:\新位置")
    click("选择文件夹")
    assert page.get_by_label("默认保存目录").input_value() == r"D:\新位置"
    page.get_by_label("默认保存目录").fill(prefs["dir"])
    screen(page, "settings")
    cancel_exit(page, "#sidebar")
    secrets = page.evaluate("JSON.stringify([window.localStorage, window.sessionStorage])")
    assert all(s not in secrets for s in ["?start=", "0"*32, "+10000000", "bot-session"])
    click("新建下载")
    page.get_by_label("搜索频道或粘贴链接").fill("https://t.me/example/42")
    assert page.get_by_label("主帖链接").input_value() == "https://t.me/example/42"
    click("预览并选文件")
    page.get_by_label("选择当前已读取的 1 项").wait_for()
    status.update(accountId="98765", generation=2, displayName="已切换账号")
    library.clear()
    page.evaluate("document.dispatchEvent(new Event('visibilitychange'))")
    button("预览频道或主帖").wait_for()
    assert not button("继续填写").count()
    assert "桌面测试" not in page.locator("body").inner_text()
    assert not errors, errors


def scan_recovery(page):
    global scan_case
    scan_case = "initial"
    button = lambda text: page.get_by_role("button", name=text, exact=True).first
    file = lambda n: page.get_by_role("checkbox", name=f"山间日出-{n}.mp4")
    button("新建下载").click()
    page.get_by_label("搜索频道或粘贴链接").fill("@example")
    button("预览并选文件").click()
    page.get_by_role("checkbox", name="日出与云海 · 第 1 辑").check()
    button("准备所选文件").click()
    page.get_by_label("选择当前已读取的 2 项").wait_for()
    assert file(6).is_checked() and file(5).is_checked()

    file(6).uncheck()
    page.wait_for_function("""mockDesktop.completed.some(input =>
        input.action === 'saveScan' && input.snapshot.prepared?.selected.join() === 'comment-5')""")
    previous = len(tasks)
    page.reload()
    button("下载任务").click()
    button("回到选帖").click()
    page.get_by_text("保留 1 个已选文件", exact=False).wait_for()
    assert not file(6).is_checked() and file(5).is_checked()
    button("继续读取评论").click()
    page.get_by_label("选择当前已读取的 3 项").wait_for()
    assert not file(4).is_checked() and not file(6).is_checked() and file(5).is_checked()
    scan_case = "changed"
    button("核对已选主帖").click()
    page.get_by_text("新增或变更 2 项", exact=False).wait_for()
    assert not any(file(i).is_checked() for i in [4, 5, 6, 7])
    scan_case = "different-channel"
    button("核对已选主帖").click()
    page.get_by_text("来源现在指向其他频道", exact=False).wait_for()
    assert not file(5).count()
    scan_case = "initial"
    button("重试核对").click()
    page.get_by_text("保留 0 个已选文件", exact=False).wait_for()
    assert not any(file(i).is_checked() for i in [4, 5, 6])
    assert len(tasks) == previous and not errors, errors
    page.evaluate("mockDesktop.requestQuit()")
    button("确认退出").click()
    page.wait_for_function("mockDesktop.completed.some(input => input.action === 'quit')")
    page.get_by_text("正在保存进度并退出应用…").wait_for()
    assert calls[-1]["action"] == "quit" and not errors, errors


if __name__ == "__main__":
    with sync_playwright() as p:
        browser = p.chromium.launch(executable_path=str(CHROME) if CHROME.exists() else None)
        test = browser.new_page(locale="zh-CN", service_workers="block")
        try:
            hidden_startup(browser.new_page(locale="zh-CN", service_workers="block"))
            flows(test)
            scan_recovery(test)
            print(f"Offline desktop flows passed ({len(calls)} simulated commands).")
        except Exception:
            print(errors)
            print(test.locator("body").inner_text()[-1200:])
            raise
        finally:
            browser.close()
