"""Offline Chrome checks for the built media library. No Telegram or external images."""
import os
from pathlib import Path
import sys

from playwright.sync_api import expect, sync_playwright

sys.dont_write_bytecode = True
import browser as fixture


def samples(page):
    # Distinct landscape and portrait test patterns, in both preview sizes.
    return page.evaluate("""() => {
      const canvas = document.createElement('canvas')
      const ctx = canvas.getContext('2d')
      const colors = [['#374267','#ffa46f'], ['#286587','#b6edee'], ['#625483','#ebbcca'],
                      ['#093f55','#90d8c2'], ['#51789b','#f7dcab'], ['#395376','#b7ccf9']]
      return colors.map(([sky, horizon], i) => [384, 1152].map(size => {
        canvas.width = i === 1 ? size * 2 / 3 : size
        canvas.height = i === 1 ? size : size * 2 / 3
        ctx.scale(canvas.width, canvas.height)
        const light = ctx.createLinearGradient(0, 0, 0, .7)
        light.addColorStop(0, sky)
        light.addColorStop(1, horizon)
        ctx.fillStyle = light
        ctx.fillRect(0, 0, 1, 1)
        ctx.fillStyle = '#fff3d9'
        ctx.beginPath()
        ctx.ellipse(.65 - i * .08, .32, .06, .06 * canvas.width / canvas.height, 0, 0, 7)
        ctx.fill()
        ctx.fillStyle = '#132b45a0'
        for (let j = 0; j < 3; j++) {
          ctx.beginPath()
          ctx.moveTo(0, 1)
          for (let x = 0; x <= 64; x++)
            ctx.lineTo(x / 64, .55 + .13*j + .12*Math.sin(x*.1 + i + 2*j) + .03*Math.cos(x*.31+i))
          ctx.lineTo(1, 1)
          ctx.fill()
        }
        return canvas.toDataURL('image/jpeg')
      }))
    }""")


def verify_preferences(page, first):
    button = lambda name: page.get_by_role("button", name=name, exact=True)
    root = page.locator("html")
    sidebar = page.locator("#sidebar")
    expect(root).to_have_attribute("data-theme", "light")
    expect(button("卡片")).to_have_attribute("aria-pressed", "true")
    normal_width = first.bounding_box()["width"]
    expanded_width = sidebar.bounding_box()["width"]
    button("列表").click()
    expect(button("列表")).to_have_attribute("aria-pressed", "true")
    button("大图").click()
    expect(button("大图")).to_have_attribute("aria-pressed", "true")
    assert first.bounding_box()["width"] > normal_width

    button("切换到深色模式").click()
    expect(root).to_have_attribute("data-theme", "dark")
    button("收起侧栏").click()
    expect(button("展开侧栏")).to_be_visible()
    assert sidebar.bounding_box()["width"] < expanded_width
    page.reload()
    expect(button("展开侧栏")).to_be_visible()
    expect(button("资源库")).to_have_attribute("aria-current", "page")
    expect(button("下载任务")).to_be_visible()
    expect(root).to_have_attribute("data-theme", "dark")
    expect(button("大图")).to_have_attribute("aria-pressed", "true")
    assert sidebar.bounding_box()["width"] < expanded_width
    button("展开侧栏").click()
    expect(button("收起侧栏")).to_be_visible()
    expect(first.locator("img").first).to_be_visible()
    assert first.bounding_box()["width"] > normal_width
    fixture.screen(page, "gallery-dark")

    # Exercise the narrow layouts with the user's larger text preference.
    root.evaluate("el => el.style.fontSize = '200%'")
    for width, height in [(375, 812), (844, 390)]:
        page.set_viewport_size(dict(width=width, height=height))
        expect(first).to_be_visible()
        assert root.evaluate("el => el.scrollWidth <= window.innerWidth"), (width, height)
    root.evaluate("el => el.style.removeProperty('font-size')")
    page.set_viewport_size(dict(width=1366, height=800))
    button("切换到浅色模式").click()
    button("卡片").click()
    expect(root).to_have_attribute("data-theme", "light")
    expect(button("卡片")).to_have_attribute("aria-pressed", "true")
    assert abs(first.bounding_box()["width"] - normal_width) < 1


def verify(page):
    images = samples(page)
    fixture.channel["id"] = "-1000000123456"
    fixture.status.update(authorized=True, stage="READY", online=True, accountId="sample", generation=3)
    names = ["暮色与山谷", "湖畔晨光", "长途旅行中的最后一场日落", "云层之上", "旧照片", "风声采样"]
    files = {}
    posts = []
    for n, title in enumerate(names, 1):
        kind = {2: "video", 6: "audio"}.get(n, "photo")
        ext = {"photo": ".jpg", "video": ".mp4", "audio": ".ogg"}[kind]
        cover = dict(fixture.media(n), kind=kind, thumbnail=n != 6, name=title + ext)
        files[str(n)] = [cover]
        posts.append(dict(fixture.post(n), title=title, cover=cover, main=[cover], files=1,
                          date=fixture.now - 86400*n, tags=["#风光"], sourceStatus="available", done=True))
    second = dict(fixture.media(7), thumbnail=True, name="山间清晨.jpg", kind="photo")
    comment = dict(fixture.media(8, "comment"), thumbnail=True, name="远行记录.mp4",
                   chatId="-1000000345678", threadId=str(9 << 20), postId="1")
    comment["unseen"] = True
    posts[0].update(main=[posts[0]["cover"], second], files=3, albumId="11", unseen=1)
    files["1"].extend([second, comment])
    fallback = fixture.handle
    calls = []

    def handle(body):
        calls.append(body)
        action = body["action"]
        if action == "seen":
            assert body["id"] == "1"
            posts[0]["unseen"] = 0
            comment["unseen"] = False
            return dict(ok=True)
        if action not in ("library", "libraryPost", "thumbnail"):
            return fallback(body)
        assert body["accountId"] == "sample" and body["generation"] == 3
        if action == "thumbnail":
            n = body["media"]["fileId"]
            assert n != 6, "requested a missing thumbnail"
            image = {1: 0, 7: 1, 8: 2, 2: 3, 3: 4, 4: 5}
            return dict(dataUrl="" if n == 5 else images[image[n]][int(body.get("large", False))])
        assert body["browseOnly"] is True
        if action == "libraryPost":
            item = next(p for p in posts if p["id"] == body["id"])
            return dict(item, cursor=None, media=files[body["id"]])
        items = []
        for post in posts:
            if body.get("filter") == "new" and not post["unseen"]:
                continue
            matches = [m for m in files[post["id"]] if (not body.get("kind") or m["kind"] == body["kind"])
                       and body.get("q", "") in post["title"] + m["name"]]
            if matches:
                items.append(dict(post, cover=matches[0]))
        if body.get("sort") == "oldest":
            items.reverse()
        start = body.get("offset", 0)
        return dict(items=items[start:start + body["limit"]], channels=[fixture.channel],
                    total=len(items), deletedCount=0, deletedToken="")

    fixture.handle = handle
    page.route("**/*", fixture.intercept)
    page.on("pageerror", lambda e: fixture.errors.append(str(e)))
    page.set_default_timeout(5000)
    page.goto(fixture.ORIGIN + "/#token=" + fixture.TOKEN)
    cards = page.get_by_role("article")
    expect(cards).to_have_count(len(posts))
    preview = lambda name: page.get_by_role("button", name="预览 " + name, exact=True)
    first = preview(names[0])
    cover = first.locator("img").first
    expect(cover).to_be_visible()
    assert cover.evaluate("img => img.naturalWidth > 0 && img.width >= 200 && img.height >= 120")
    # The unavailable preview and the audio-only card still expose post details.
    for name in names[-2:]:
        card = cards.filter(has_text=name)
        expect(card.get_by_role("button", name="查看详情")).to_be_visible()
        expect(card.locator("img")).to_have_count(0)
    fixture.screen(page, "gallery")
    assert not any(r.get("large") for r in calls)
    page.emulate_media(reduced_motion="reduce")
    for width, height in [(320, 690), (375, 812), (844, 390), (1024, 768), (1536, 860)]:
        page.set_viewport_size(dict(width=width, height=height))
        assert page.evaluate("document.documentElement.scrollWidth <= window.innerWidth")
        page.get_by_role("button", name="筛选", exact=True).click()
        for control in page.locator(".library-tools button:visible, .library-tools select:visible").all():
            box = control.bounding_box()
            assert box["height"] >= 44 and box["width"] >= 44, (width, box)
        assert page.locator(".unseen").evaluate("el => el.scrollWidth <= el.clientWidth")
        page.get_by_role("button", name="收起筛选", exact=True).click()
    page.set_viewport_size(dict(width=1366, height=800))
    verify_preferences(page, first)

    shortcut = page.get_by_role("button", name="筛选频道 " + fixture.channel["title"])
    with page.expect_request(lambda req: req.url.endswith("/api") and
                             req.post_data_json.get("action") == "library" and
                             req.post_data_json.get("chatId") == fixture.channel["id"]):
        shortcut.click()
    expect(shortcut).to_have_attribute("aria-pressed", "true")
    shortcut.click()
    expect(shortcut).to_have_attribute("aria-pressed", "false")
    page.keyboard.press("/")
    expect(page.get_by_label("搜索收录内容")).to_be_focused()

    first.click()
    viewer = page.get_by_role("dialog").last
    base = "https://t.me/c/123456/"
    target = lambda path: expect(viewer.locator(f'a[href="{base}{path}"]')).to_be_visible()
    target("1?single")
    page.wait_for_function("""() => [...document.querySelectorAll('dialog[open] img')].some(
        img => img.naturalWidth > 800 && img.width > 500 && img.height > 320)""")
    fixture.screen(page, "gallery-viewer")
    viewer.get_by_role("button", name="放大预览").click()
    expect(viewer.get_by_role("button", name="适应窗口")).to_be_visible()
    page.keyboard.press("ArrowRight")
    target("7?single")
    expect(viewer.get_by_role("button", name="放大预览")).to_be_visible()
    page.keyboard.press("ArrowLeft")
    target("1?single")
    viewer.get_by_role("button", name="下一项").click()
    target("7?single")
    viewer.get_by_role("button", name="上一项").click()
    target("1?single")
    viewer.get_by_role("button", name="下一项").click()
    target("7?single")
    page.keyboard.press("ArrowRight")
    target("1?comment=8")
    page.keyboard.press("ArrowRight")
    target("2?single")
    page.keyboard.press("Escape")
    expect(viewer).not_to_be_visible()
    expect(first).to_be_focused()
    cards.first.get_by_role("button", name="查看详情").click()
    expect(viewer.locator(".media-grid .line")).to_have_count(3)
    expect(viewer.locator(".media-grid img")).to_have_count(3)
    fixture.screen(page, "gallery-details")
    page.keyboard.press("Escape")

    # The control filters existing posts locally. Opening one doesn't clear
    # its badge, and marking the post affects neither Telegram nor downloads.
    new_media = page.get_by_role("checkbox", name="只看有新增媒体的帖子")
    page.get_by_role("button", name="筛选", exact=True).click()
    expect(new_media).not_to_be_checked()
    new_media.check()
    expect(cards).to_have_count(1)
    expect(cards).to_contain_text("新增 1 项媒体")
    fixture.screen(page, "gallery-new-media")
    cards.get_by_role("button", name="查看详情").click()
    expect(viewer.locator(".media-grid .flag")).to_have_text("新增")
    viewer.get_by_role("button", name="将本帖新增的 1 项标为已查看").click()
    expect(viewer.locator(".media-grid .flag")).to_have_count(0)
    page.keyboard.press("Escape")
    expect(page.get_by_text("当前范围内没有待查看的新增媒体")).to_be_visible()
    page.get_by_role("button", name="取消新增媒体筛选").click()
    expect(new_media).not_to_be_checked()
    expect(cards).to_have_count(len(posts))
    assert [r["id"] for r in calls if r["action"] == "seen"] == ["1"]

    sort = page.get_by_label("排序方式", exact=True)
    sort.select_option("oldest")
    expect(cards.first).to_contain_text(names[-1])
    page.get_by_role("button", name="视频", exact=True).click()
    expect(cards).to_have_count(2)
    search = page.get_by_label("搜索收录内容", exact=True)
    search.fill("远行记录")
    expect(cards).to_have_count(1)
    first.click()
    target("1?comment=8")
    page.keyboard.press("Escape")
    expect(search).to_have_value("远行记录")
    expect(sort).to_have_value("oldest")
    cards.get_by_role("button", name="查看详情").click()
    preview(comment["name"]).click()
    target("1?comment=8")
    page.keyboard.press("Escape")
    expect(preview(comment["name"])).to_be_visible()
    page.keyboard.press("Escape")
    expect(search).to_have_value("远行记录")
    # At a page boundary the next post loads in the viewer, without navigating
    # the library behind it. A return to the previous page also stays in place.
    for n in range(9, 28):
        cover = dict(fixture.media(n), kind="photo", thumbnail=True, fileId=1)
        posts.append(dict(fixture.post(n), cover=cover, main=[cover], sourceStatus="available"))
        files[str(n)] = [cover]
    page.reload()
    expect(cards).to_have_count(24)
    cards.last.get_by_role("button", name="预览", exact=False).click()
    target("26?single")
    page.keyboard.press("ArrowRight")
    target("27?single")
    page.keyboard.press("ArrowLeft")
    target("26?single")
    page.keyboard.press("Escape")
    expect(cards.last).to_contain_text(fixture.post(26)["title"])
    assert not [r for r in calls if r["action"] in ("create", "saveRule", "taskAction", "import", "syncPost")]
    assert not fixture.errors, fixture.errors


if __name__ == "__main__":
    fixture.DIST = Path(os.getenv("TE_UI_DIST", fixture.DIST)).resolve()
    with sync_playwright() as pw:
        chrome = pw.chromium.launch(executable_path=str(fixture.CHROME) if fixture.CHROME.exists() else None)
        try:
            verify(chrome.new_page(locale="zh-CN", viewport=dict(width=1366, height=800), service_workers="block"))
            print("Passed gallery covers, lightbox, navigation, media filters and search recovery.")
        finally:
            chrome.close()
