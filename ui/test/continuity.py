"""Exercise lost acknowledgments and active scans using only local browser fixtures."""
import browser as fixture
from playwright.sync_api import sync_playwright


def run(page):
    api_calls = []
    delayed = []
    errors = []
    fixture.status.update(accountId="234567", displayName="测试", generation=1,
                          stage="READY", authorized=True, online=True,
                          pendingWrite=dict(operationId="original", action="saveRule"))
    fixture.rules.append(dict(id="sub", name="已有订阅", source="@example", kind="channel",
                              main=[], comments=["video"], range="new", dir=fixture.prefs["dir"],
                              dup="skip", filter="", start="", end="", enabled=True, revision=1,
                              chatId=fixture.channel["id"], channelTitle="测试", state="watching",
                              saved=0, skipped=0, bytes=0, review=0, checked=0, nextAt=1,
                              lastAt=1, issue="", latest=None))

    def route(req):
        if req.request.url.endswith("/api"):
            v = req.request.post_data_json
            api_calls.append(v["action"])
            if v["action"] == "acknowledge":
                assert v["operationId"] == "original"
                fixture.status.pop("pendingWrite")
                return req.fulfill(json=dict(rule=True, id="sub"))
            if v["action"] == "inspectRecords":
                return req.fulfill(json=dict(records=38, batches=2, files=7))
            if v["action"] == "history":
                cursor = v.get("cursor")
                if cursor == "next":
                    delayed.append(req)
                    return
                return req.fulfill(json=dict(channel=fixture.channel,
                    items=[fixture.post(3 if not cursor else 1)],
                    cursor=None if cursor else "next", done=bool(cursor)))
        fixture.intercept(req)

    page.route("**/*", route)
    page.on("pageerror", lambda e: errors.append(str(e)))
    page.set_default_timeout(6500)
    page.goto(fixture.ORIGIN + "/index.html#token=" + fixture.TOKEN)
    button = lambda text: page.get_by_role("button", name=text, exact=True).first
    button("核对上次提交").click()
    button("编辑").wait_for()
    assert "saveRule" not in api_calls and "create" not in api_calls
    button("设置").click()
    button("检查记录完整性").click()
    page.get_by_text("38 条记录，2 个批次，7 个文件条目", exact=False).wait_for()
    button("新建下载").click()
    page.get_by_label("搜索频道或粘贴链接").fill("@example")
    button("预览并选文件").click()
    page.get_by_label("选中当前已读取的 1 帖").check()
    with page.expect_request(lambda r: r.url.endswith("/api") and r.post_data_json.get("cursor") == "next"):
        button("继续扫描全部").click()
    button("下载任务").click()
    button("停止读取").wait_for()
    assert len(delayed) == 1
    with page.expect_response(lambda r: r.url.endswith("/api") and
                              r.request.post_data_json.get("cursor") == "last"):
        delayed[0].fulfill(json=dict(channel=fixture.channel, items=[fixture.post(2)],
                                     cursor="last", done=False))
    button("停止读取").wait_for(state="hidden")
    button("回到选帖").click()
    page.get_by_text("已选 1 帖 · 已读到末尾").wait_for()
    assert page.get_by_role("checkbox", name="日出与云海 · 第 3 辑").is_checked()
    assert not page.get_by_role("checkbox", name="日出与云海 · 第 2 辑").is_checked()
    assert not errors and not fixture.errors, (errors, fixture.errors)
    assert api_calls.count("history") == 3


if __name__ == "__main__":
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=str(fixture.CHROME) if fixture.CHROME.exists() else None)
        page = browser.new_page(locale="zh-CN", service_workers="block")
        try:
            run(page)
            print("PASS: recovered submission, on-demand record checks and cross-page scanning")
        finally:
            browser.close()
