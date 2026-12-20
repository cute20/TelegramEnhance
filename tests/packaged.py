"""Exercise the Windows release with a fresh profile. No Telegram credentials or requests."""
from pathlib import Path
from urllib.error import HTTPError
from urllib.parse import parse_qs, urlsplit
from urllib.request import Request, ProxyHandler, build_opener
import json
import os
import re
import subprocess
import tempfile
import time

from playwright.sync_api import sync_playwright

BASE = Path(__file__).resolve().parents[1]
MARK = BASE / '.package'
PACKAGE = MARK.read_text(encoding='ascii').strip() if MARK.is_file() else 'out'
assert PACKAGE in ('out', 'out-next')
EXE = BASE / PACKAGE / 'TelegramEnhance.exe'
VERSION = re.search(r'(?m)^version = "([^"]+)"', (BASE / 'Cargo.toml').read_text(encoding='utf8'))[1]
HTTP = build_opener(ProxyHandler({}))


def check_browser(url):
    with sync_playwright() as pw:
        chrome = Path(os.environ.get('ProgramFiles', 'C:/Program Files')) / 'Google/Chrome/Application/chrome.exe'
        browser = pw.chromium.launch(executable_path=str(chrome) if chrome.exists() else None)
        page = browser.new_page(viewport={'width': 1280, 'height': 800})
        errors = []
        page.on('pageerror', lambda error: errors.append(str(error)))
        page.set_default_timeout(7000)
        page.goto(url)
        page.get_by_role('heading', name='连接 Telegram').wait_for()
        assert not urlsplit(page.url).fragment
        if os.environ.get('SMOKE_SCREENSHOT'):
            page.screenshot(path=os.environ['SMOKE_SCREENSHOT'])
        page.get_by_label('API ID', exact=True).fill('1')
        page.get_by_label('API Hash', exact=True).fill('bad')
        page.get_by_role('button', name='下一步').click()
        page.get_by_text('请填写有效的 API ID 和 API Hash。').wait_for()
        page.get_by_label('API Hash', exact=True).fill('0' * 32)
        page.get_by_role('button', name='下一步').click()
        page.get_by_role('combobox').first.select_option('SOCKS5')
        page.get_by_label('代理地址', exact=True).wait_for()
        page.reload()
        page.get_by_role('heading', name='连接 Telegram').wait_for()
        assert page.get_by_label('API Hash', exact=True).input_value() == ''
        assert not errors, errors
        browser.close()


def check_launcher(root):
    marker = root / 'runtime.json'
    assert not root.exists()
    subprocess.run(
        ['cmd.exe', '/d', '/c', 'start.cmd', '-NoBrowser', '-DataDirectory', str(root)],
        cwd=BASE,
        check=True, timeout=15, creationflags=subprocess.CREATE_NO_WINDOW,
    )
    for _ in range(120):
        try:
            parsed = urlsplit(json.loads(marker.read_bytes())['url'])
            break
        except (ValueError, OSError):
            time.sleep(.1)
    else:
        raise RuntimeError('launcher did not start the isolated service')
    assert parsed.hostname == '127.0.0.1' and parsed.scheme == 'http'
    token = parse_qs(parsed.fragment)['token'][0]
    base = 'http://' + parsed.netloc

    def send(action):
        headers = {'X-Session': token, 'Content-Type': 'application/json', 'Origin': base}
        req = Request(base + '/api', json.dumps({'action': action}).encode(), headers)
        with HTTP.open(req, timeout=5) as res:
            return json.load(res)

    try:
        status = send('status')
        assert status['version'] == VERSION and status['nativeLoaded'] and not status['authorized']
    finally:
        send('quit')
        for _ in range(150):
            if not marker.exists():
                break
            time.sleep(.1)
        assert not marker.exists(), 'launcher service did not exit'


def check(root, browser):
    args = [str(EXE), '--no-browser', '--home', str(root)]
    marker = root / 'runtime.json'
    flags = getattr(subprocess, 'CREATE_NO_WINDOW', 0)
    proc = subprocess.Popen(args, creationflags=flags)
    try:
        for _ in range(120):
            assert proc.poll() is None, 'program quit during startup'
            if marker.exists():
                try:
                    info = json.loads(marker.read_bytes())
                    if info['pid'] == proc.pid:
                        break
                except (ValueError, OSError):
                    pass
            time.sleep(.1)
        else:
            raise RuntimeError('startup timed out')
        url = info['url']
        parsed = urlsplit(url)
        assert parsed.hostname == '127.0.0.1' and parsed.scheme == 'http'
        token = parse_qs(parsed.fragment)['token'][0]
        base = 'http://' + parsed.netloc

        def api(action, code=200, **headers):
            values = {'X-Session': token, 'Content-Type': 'application/json', 'Origin': base, **headers}
            request = Request(base + '/api', json.dumps({'action': action}).encode(), values)
            try:
                response = HTTP.open(request, timeout=5)
            except HTTPError as exc:
                response = exc
            with response:
                assert response.status == code, (action, response.status)
                assert response.headers.get('cache-control') == 'no-store'
                return json.load(response)

        status = api('status')
        assert status['version'] == VERSION
        assert status['nativeLoaded'] and status['nativeVersion'] == '1.8.72'
        assert status['stage'] == 'DISCONNECTED' and not status['authorized']
        api('status', 401, **{'X-Session': 'not-valid'})
        api('status', 401, Origin='https://invalid.example')
        api('status', 401, Host='invalid.example')
        api('tasks', 400)
        subprocess.run(args, check=True, timeout=8, creationflags=flags)
        assert json.loads(marker.read_bytes()) == info and proc.poll() is None
        if browser:
            check_browser(url)
        api('quit')
        assert proc.wait(timeout=15) == 0 and not marker.exists()
        return token
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='telegram-enhance-') as tmp:
        check_launcher(Path(tmp) / '启动 测试')
        root = Path(tmp) / '空白 工作区'
        assert check(root, True) != check(root, False)
    print(f'PASS: {PACKAGE} {VERSION}, launcher, native library, local access controls, Chrome, single instance, quit and restart')
