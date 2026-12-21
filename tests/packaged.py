"""Exercise the Windows install layout with disposable LOCALAPPDATA and WebView2."""
import ctypes
from ctypes import wintypes
import json
import os
from pathlib import Path
import re
import shutil
import socket
import subprocess
import tempfile
import time
from urllib.parse import urlsplit
from urllib.request import ProxyHandler, build_opener

from playwright.sync_api import sync_playwright

BASE = Path(__file__).resolve().parents[1]
EXE = BASE / 'target' / 'release' / 'telegram-enhance.exe'
VERSION = re.search(r'(?m)^version = "([^"]+)"', (BASE / 'Cargo.toml').read_text(encoding='utf8'))[1]
USER = ctypes.WinDLL('user32', use_last_error=True)
ENUM_CALLBACK = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
USER.EnumWindows.argtypes = (ENUM_CALLBACK, wintypes.LPARAM)
USER.GetWindowThreadProcessId.argtypes = (wintypes.HWND, ctypes.POINTER(wintypes.DWORD))
USER.IsWindowVisible.argtypes = (wintypes.HWND,)
USER.GetWindowTextLengthW.argtypes = (wintypes.HWND,)
USER.PostMessageW.argtypes = (wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM)
WM_CLOSE = 0x0010


def main_window(pid):
    handles = []

    @ENUM_CALLBACK
    def collect(hwnd, unused):
        owner = wintypes.DWORD()
        USER.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if owner.value == pid and USER.IsWindowVisible(hwnd) and USER.GetWindowTextLengthW(hwnd):
            handles.append(hwnd)
        return True

    if not USER.EnumWindows(collect, 0):
        raise ctypes.WinError(ctypes.get_last_error())
    return handles[0] if handles else None


def wait_until(proc, condition, message):
    deadline = time.monotonic() + 25
    while time.monotonic() < deadline:
        assert proc.poll() is None, f'app exited unexpectedly ({proc.returncode})'
        result = condition()
        if result:
            return result
        time.sleep(.1)
    raise TimeoutError(message)


def assert_no_server(pid):
    # The temporary debugging port belongs to a WebView2 subprocess, never the application.
    result = subprocess.run([
        'powershell.exe', '-NoProfile', '-NonInteractive', '-Command',
        f'Get-NetTCPConnection -State Listen -ErrorAction Stop | Where-Object OwningProcess -EQ {pid} '
        '| Select-Object -ExpandProperty LocalPort'
    ], check=True, capture_output=True, timeout=20, creationflags=subprocess.CREATE_NO_WINDOW)
    assert not result.stdout.strip(), f'app has listening TCP ports: {result.stdout!r}'


def connect_to_window(pw, proc, endpoint):
    # Wait for the embedded page, not just the debugger's own HTTP endpoint.
    http = build_opener(ProxyHandler({}))

    def ready():
        try:
            with http.open(endpoint + '/json/list', timeout=1) as response:
                return any(urlsplit(t['url']).hostname == 'tauri.localhost' for t in json.load(response))
        except (OSError, ValueError):
            return False

    wait_until(proc, ready, 'embedded WebView2 page did not appear')
    browser = pw.chromium.connect_over_cdp(endpoint, timeout=10000)
    context = browser.contexts[0]
    page = context.pages[0] if context.pages else context.wait_for_event('page', timeout=10000)
    page.set_default_timeout(10000)
    page.wait_for_url('http://tauri.localhost/**')
    page.wait_for_function('!!window.__TAURI_INTERNALS__?.invoke')
    return page


def check_login(page):
    errors = []
    page.on('pageerror', lambda error: errors.append(str(error)))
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
    # Do not save the form or connect to Telegram.
    page.reload()
    page.get_by_role('heading', name='连接 Telegram').wait_for()
    assert page.get_by_label('API Hash', exact=True).input_value() == ''
    assert not errors, errors


def check_desktop(parent, *, start_hidden=False, existing_db=None):
    # Verify the release uses the GUI subsystem even if the runner hides console windows.
    with EXE.open('rb') as f:
        f.seek(0x3c)
        f.seek(int.from_bytes(f.read(4), 'little'))
        assert f.read(4) == b'PE\0\0'
        f.seek(20 + 68, 1)
        assert int.from_bytes(f.read(2), 'little') == 2, 'packaged app opens a console'

    # Match the names and locations used by packaging/windows/setup.nsi.
    local_app_data = parent / '用户 目录'
    folder = local_app_data / 'Programs' / 'TelegramEnhance'
    folder.mkdir(parents=True)
    installed_exe = folder / 'TelegramEnhance.exe'
    shutil.copyfile(EXE, installed_exe)
    shutil.copyfile(BASE / 'native' / 'tdjson.dll', folder / 'tdjson.dll')
    loader = EXE.parent / 'WebView2Loader.dll'
    if loader.is_file():
        shutil.copyfile(loader, folder / loader.name)
    (folder / 'installed.flag').touch()

    config = local_app_data / 'TelegramEnhance'
    profile = config / 'data'
    if existing_db is not None:
        # An existing install may have chosen another data directory. Reuse
        # the offline database from our first run, without sharing WebView2.
        profile = parent / '已有 记录'
        profile.mkdir()
        shutil.copyfile(existing_db, profile / 'workspace.redb')
        (profile / 'runtime.json').write_text('{}', encoding='utf8')
        config.mkdir()
        (config / 'profile.txt').write_text(str(profile) + '\n', encoding='utf-8-sig')

    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        port = sock.getsockname()[1]
    env = dict(os.environ, LOCALAPPDATA=str(local_app_data), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=(
                   f'--remote-debugging-port={port} --remote-debugging-address=127.0.0.1'))
    env.pop('WEBVIEW2_USER_DATA_FOLDER', None)
    args = [str(installed_exe)]
    options = dict(cwd=folder, env=env, creationflags=subprocess.CREATE_NO_WINDOW)
    proc = subprocess.Popen(args + (['--tray'] if start_hidden else []), **options)
    try:
        with sync_playwright() as pw:
            if start_hidden:
                wait_until(proc, lambda: (profile / 'webview').is_dir(), 'background start failed')
                assert not main_window(proc.pid), 'background start showed the window'
                subprocess.run(args, **options, check=True, timeout=12)
            hwnd = wait_until(proc, lambda: main_window(proc.pid), 'main window was not shown')
            page = connect_to_window(pw, proc, f'http://127.0.0.1:{port}')
            status = page.evaluate("() => window.__TAURI_INTERNALS__.invoke('desk_api', {input:{action:'status'}})")
            assert status['version'] == VERSION
            assert status['nativeLoaded'] and status['nativeVersion'] == '1.8.72'
            assert status['stage'] == 'DISCONNECTED' and not status['authorized']
            assert status['trayAvailable']
            info = page.evaluate("() => window.__TAURI_INTERNALS__.invoke('desk_api', {input:{action:'diagnostics'}})")
            assert profile.samefile(info['root']), 'app opened a different profile'
            assert (profile / 'workspace.redb').is_file()
            assert any((profile / 'webview').iterdir()), 'WebView2 did not use the isolated data directory'
            assert not (profile / 'runtime.json').exists()
            assert_no_server(proc.pid)
            if not start_hidden:
                check_login(page)
            if not USER.PostMessageW(hwnd, WM_CLOSE, 0, 0):
                raise ctypes.WinError(ctypes.get_last_error())
            wait_until(proc, lambda: not USER.IsWindowVisible(hwnd), 'WM_CLOSE did not hide the window')
            subprocess.run(args, **options, check=True, timeout=12)
            wait_until(proc, lambda: USER.IsWindowVisible(hwnd), 'second launch failed to restore the same window')
            if existing_db is not None:
                assert not (config / 'data').exists(), 'restart created a second database directory'
            page.get_by_role('button', name='退出应用').click()
            page.get_by_role('button', name='确认退出').click(no_wait_after=True)
            assert proc.wait(timeout=20) == 0
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
    return profile / 'workspace.redb'


if __name__ == '__main__':
    tmp = tempfile.TemporaryDirectory(prefix='telegram-enhance-')
    try:
        root = Path(tmp.name).resolve()
        database = check_desktop(root / 'window')
        check_desktop(root / 'tray', start_hidden=True, existing_db=database)
    finally:
        # The WebView2 subprocess can hold its cache open briefly after the host exits.
        deadline = time.monotonic() + 10
        while True:
            try:
                tmp.cleanup()
                break
            except PermissionError:
                if time.monotonic() >= deadline:
                    raise
                time.sleep(.2)
    print(f'PASS: {VERSION}, installed profiles, embedded GUI, TDLib, native IPC, no TCP listener, tray, single instance and quit')
