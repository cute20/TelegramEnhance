"""Vue desktop commands against the real Rust worker via inherited pipes."""
import json
import os
import sys
from pathlib import Path


from playwright.sync_api import expect, sync_playwright


sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "ui" / "test"))
import browser as fixture


def command(payload):
    print(json.dumps(payload), flush=True)
    reply = json.loads(sys.stdin.readline())
    if "error" in reply:
        raise fixture.CommandError(reply["error"])
    return reply["ok"]


def workflow(browser):
    page = browser.new_page(locale="zh-CN", viewport={"width": 1366, "height": 820})
    page.set_default_timeout(12000)
    errors = []
    page.on("pageerror", lambda _: errors.append("page"))
    page.on("response", lambda response: errors.append(response.status) if response.status >= 400 else None)
    fixture.mount(page, command)

    def button(label):
        return page.get_by_role("button", name=label, exact=True)

    button("新建下载").first.click()
    page.get_by_label("搜索频道或粘贴链接").fill(os.environ["TE_TEST_PRIVATE_POST"])
    expect(page.get_by_label("主帖链接")).to_be_visible()
    page.get_by_role("group", name="主帖附件").get_by_text("视频").click()
    page.get_by_role("group", name="评论区媒体").get_by_text("视频").click()
    button("预览并选文件").click()
    expect(page.get_by_label("选择当前已读取的 1 项")).to_be_checked()
    button("下载已选项").click()
    button("确认加入队列").click()
    dialog = page.get_by_role("dialog")
    expect(dialog).to_contain_text("已完成", timeout=25000)
    expect(dialog).to_contain_text("已保存 1")
    expect(dialog).to_contain_text("海岸-01 (1).mp4")
    expect(dialog.get_by_role("button", name="查看位置")).to_be_visible()
    dialog.get_by_label("关闭").click()
    print("Post selected, transfer completed and collision-safe destination displayed.", file=sys.stderr, flush=True)

    button("自动订阅").click()
    button("新建订阅").click()
    page.get_by_label("搜索频道或粘贴链接").fill("@coast_fixture")
    page.get_by_label("订阅名称（可选）").fill("跟踪海岸摄影")
    button("保存并启用").click()
    expect(page.get_by_role("heading", name="跟踪海岸摄影")).to_be_visible()
    button("暂停订阅").click()
    dialog.get_by_role("button", name="暂停订阅").click()
    expect(button("启用订阅")).to_be_visible()
    button("查看下载记录").click()
    expect(page.get_by_text("还没有下载批次")).to_be_visible()
    assert not errors, errors
    print("Subscription created and paused. Initial channel history was not queued.", file=sys.stderr, flush=True)


if __name__ == "__main__":
    chrome = Path("C:/Program Files/Google/Chrome/Application/chrome.exe")
    with sync_playwright() as playwright:
        chrome_path = str(chrome) if chrome.exists() else None
        browser = playwright.chromium.launch(executable_path=chrome_path)
        try:
            workflow(browser)
        except Exception as exc:
            # Playwright traces can include a caller-provided post URL.
            report = str(exc).replace(os.environ["TE_TEST_PRIVATE_POST"], "[redacted]")
            print(report[:1600], file=sys.stderr)
            sys.exit(1)
        finally:
            browser.close()
