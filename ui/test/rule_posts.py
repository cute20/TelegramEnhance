"""Run the compiled subscription browser with synthetic, read-only API responses."""
import os
from pathlib import Path
from urllib.parse import urlsplit

from playwright.sync_api import expect, sync_playwright

DIST = Path(os.getenv('TE_UI_DIST', Path(__file__).resolve().parents[1] / 'dist')).resolve()
CHROME = Path('C:/Program Files/Google/Chrome/Application/chrome.exe')
ORIGIN = 'http://127.0.0.1:60213'
CHAT = '-10012345'
errors, calls = [], []


def rule(i, archived=False):
    return dict(id=str(i), name=f"旅行收藏 {i}", dir="D:/Files", kind="post" if archived else "channel",
                postId="42" if archived else "", source="@here", revision=1, chatId=CHAT, channelTitle="样例",
                enabled=i == 1, state="archived" if archived else "watching" if i == 1 else "paused",
                main=[] if archived else ['photo'], comments=['video'] if i != 1 else [],
                filter='' if archived else '#日出 北方', range='new', dup='skip', saved=0, skipped=0,
                bytes=0, review=0, issue='')


def file(index, zone="main", kind="photo"):
    return dict(id=str(index), zone=zone, kind=kind, name=f"{zone}-{index}", size=123456)


def post(i):
    return dict(id=f"album-{i}", messageId=str(i), chatId=CHAT, title=f"旅行专辑 {i}",
                text="北方 #日出" if i != 2 else "北方", date=1700000000, complete=i != 3,
                main=[file(1), file(2, kind="video")])


def handle(req):
    action = req['action']
    calls.append(action)
    if action == 'status':
        return dict(generation=3, accountId='123', stage='READY', authorized=True, online=True,
                    displayName='测试', prefs=dict(dir='D:/Files', dup='skip'), proxy={},
                    summary=dict(active=0, attention=0))
    if action == "rules":
        return dict(items=[rule(90, True)] if req.get("archived") else [rule(n) for n in range(1, 15)])
    if action in ('library', 'scans'):
        return dict(items=[], channels=[], total=0)
    if action == 'tasks':
        rows = [dict(id=k, ruleId=k, ruleHeld=True, title=f"任务 {k}", source='测试', count=1, saved=0,
                     skipped=0, bytes=0, totalBytes=1234, state="paused") for k in ['14', '90', '999']]
        return dict(items=rows, counts=dict(all=3, paused=3), total=3)
    if action == 'post':
        assert req['chatId'] == CHAT and req['messageId'] == '42'
        return post(42)
    if action == 'history':
        assert req['chatId'] == CHAT
        more = req['cursor'] == 'older'
        return dict(channel=dict(id=CHAT), items=[post(3)] if more else [post(1), post(2)],
                    cursor=None if more else 'older', done=more)
    if action == 'comments':
        assert req['post']['id'] == 'album-1'
        later = req['cursor'] == 'more'
        if later and calls.count('comments') == 2:
            return dict(error='模拟失联')
        return dict(items=[file(4, 'comment', 'video')] if later
                    else [file(2, 'comment'), file(3, 'comment', 'video')],
                    done=later, hasDiscussion=True, cursor=None if later else 'more')
    raise AssertionError(f'Unexpected action {action}')


def intercept(route):
    try:
        req = route.request
        assert req.url.startswith(ORIGIN + '/')
        path = urlsplit(req.url).path
        if path == '/api':
            result = handle(req.post_data_json)
            return route.fulfill(json=result, status=400 if 'error' in result else 200)
        asset = DIST / (path[1:] or 'index.html')
        assert asset.resolve().is_relative_to(DIST)
        return route.fulfill(path=asset)
    except Exception as err:
        errors.append(repr(err))
        route.abort()


def check(page):
    page.set_default_timeout(4000)
    page.route('**/*', intercept)
    page.on('pageerror', lambda err: errors.append(str(err)))
    page.goto(ORIGIN + '/#token=test')
    click = lambda label: page.get_by_role('button', name=label, exact=True).first.click()
    detail = page.locator('#detail')
    dialog = page.get_by_role('dialog')
    click('自动订阅')
    click('浏览匹配帖子')
    expect(dialog).to_contain_text('旅行专辑 1')
    click('查看匹配文件')
    expect(dialog).to_contain_text('main-1')
    expect(dialog).not_to_contain_text('main-2')
    assert 'comments' not in calls
    page.keyboard.press('Escape')

    query = page.get_by_label('搜索订阅或频道')
    query.fill('收藏 12')
    expect(detail.locator('h2')).to_have_text('旅行收藏 12')
    click('浏览匹配帖子')
    expect(dialog).to_contain_text('历史内容')
    expect(dialog).to_contain_text('旅行专辑 1')
    expect(dialog).not_to_contain_text('旅行专辑 2')
    assert 'comments' not in calls
    click('查看匹配文件')
    expect(dialog).to_contain_text('comment-3')
    expect(dialog).not_to_contain_text('comment-2')
    click('读取更多评论')
    expect(dialog).to_contain_text('模拟失联')
    expect(dialog).to_contain_text('comment-3')
    click('重试读取评论')
    expect(dialog).to_contain_text('comment-4')
    for width in [320, 390, 1366]:
        page.set_viewport_size(dict(width=width, height=768))
        assert dialog.evaluate('d => d.scrollWidth <= d.clientWidth + 1')
    click('下一页')
    expect(dialog).to_contain_text('旅行专辑 3')
    expect(dialog).to_contain_text('结果可能不完整')
    click('上一页')
    expect(dialog).to_contain_text('旅行专辑 1')
    page.keyboard.press('Escape')
    click('查看下载记录')
    click('返回订阅')
    expect(query).to_have_value('收藏 12')
    expect(detail.locator('h2')).to_have_text('旅行收藏 12')

    def linked(rule_id):
        click('下载任务')
        page.locator('.item').filter(has_text=f'任务 {rule_id}').get_by_role('button', name='查看订阅').click()

    linked(14)
    expect(detail.locator('h2')).to_have_text('旅行收藏 14')
    linked(90)
    expect(detail.locator('h2')).to_have_text('旅行收藏 90')
    previous = calls.count('history')
    click('浏览匹配帖子')
    expect(dialog).to_contain_text('旅行专辑 42')
    assert calls.count('history') == previous and calls.count('post') == 1
    page.keyboard.press('Escape')
    linked(999)
    expect(page.get_by_text('当前账号找不到这条订阅')).to_be_visible()
    expect(detail).not_to_be_visible()
    assert not errors, errors


if __name__ == '__main__':
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(executable_path=str(CHROME) if CHROME.is_file() else None)
        try:
            check(browser.new_page(locale='zh-CN', service_workers='block'))
            print('Passed subscription navigation, read-only posts, comment retries and narrow dialogs.')
        finally:
            browser.close()
