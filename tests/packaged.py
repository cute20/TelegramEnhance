"""Windows native release smoke test. All process/window actions target a disposable install."""
import ctypes
from ctypes import wintypes
import json
import msvcrt
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import time

BASE = Path(__file__).resolve().parents[1]
EXE = BASE / 'target' / 'release' / 'telegram-enhance.exe'
VERSION = re.search(r'(?m)^version = "([^"]+)"', (BASE / 'Cargo.toml').read_text(encoding='utf8'))[1]
USER = ctypes.WinDLL('user32', use_last_error=True)
ENUM_CALLBACK = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
USER.EnumWindows.argtypes = (ENUM_CALLBACK, wintypes.LPARAM)
USER.GetWindowThreadProcessId.argtypes = (wintypes.HWND, ctypes.POINTER(wintypes.DWORD))
USER.IsWindowVisible.argtypes = (wintypes.HWND,)
USER.GetClassNameW.argtypes = USER.GetWindowTextW.argtypes = (wintypes.HWND, wintypes.LPWSTR, ctypes.c_int)
USER.PostMessageW.argtypes = (wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM)
WM_CLOSE, WM_COMMAND, IDYES = 0x0010, 0x0111, 6


def owner(hwnd):
    pid = wintypes.DWORD()
    USER.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
    return pid.value


def window(proc, kind='main'):
    handles = []

    @ENUM_CALLBACK
    def collect(hwnd, unused):
        if owner(hwnd) != proc.pid:
            return True
        cls = ctypes.create_unicode_buffer(256)
        USER.GetClassNameW(hwnd, cls, len(cls))
        title = ctypes.create_unicode_buffer(256)
        USER.GetWindowTextW(hwnd, title, len(title))
        if kind == 'tray':
            match = cls.value == 'tray_icon_app'
        elif kind == 'exit':
            match = cls.value == '#32770' and title.value == '退出 Telegram 资源台？' and USER.IsWindowVisible(hwnd)
        else:
            match = cls.value != '#32770' and title.value == 'Telegram 资源台' and USER.IsWindowVisible(hwnd)
        if match:
            handles.append(hwnd)
        return True

    if not USER.EnumWindows(collect, 0):
        raise ctypes.WinError(ctypes.get_last_error())
    assert len(handles) <= 1, f'duplicate {kind} windows: {handles}'
    return handles[0] if handles else None


def post(proc, hwnd, message, command=0):
    assert proc.poll() is None and owner(hwnd) == proc.pid
    if not USER.PostMessageW(hwnd, message, command, 0):
        raise ctypes.WinError(ctypes.get_last_error())


def wait_until(proc, condition, message):
    deadline = time.monotonic() + 25
    while time.monotonic() < deadline:
        assert proc.poll() is None, f'app exited unexpectedly ({proc.returncode})'
        result = condition()
        if result:
            return result
        time.sleep(.1)
    raise TimeoutError(message)


def assert_locked(profile, expected):
    with (profile / 'running.lock').open('r+b') as lock:
        try:
            msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
        except PermissionError:
            assert expected, 'the test profile is still locked after shutdown'
        else:
            msvcrt.locking(lock.fileno(), msvcrt.LK_UNLCK, 1)
            assert not expected, 'running test profile has no exclusive lock'


def snapshot(proc, profile, stage):
    """Sample the actual process, never other Telegram clients running in this session."""
    assert proc.poll() is None
    # This build should have no WebView2 process at all, not just a smaller renderer.
    script = r'''
    $ErrorActionPreference = 'Stop'
    $target = PID_UNDER_TEST
    $modules = (Get-Process -Id $target).Modules.ModuleName
    $webview = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$target AND Name='msedgewebview2.exe'")
    $ports = @(Get-NetTCPConnection -State Listen | Where-Object OwningProcess -EQ $target)
    $memory = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess=$target"
    [pscustomobject]@{
        privateWorkingSet=$memory.WorkingSetPrivate
        tdlib=($modules -contains 'tdjson.dll')
        webview=($webview.Count + @($modules -match 'webview2|embeddedbrowserwebview').Count)
        ports=$ports.Count
    } | ConvertTo-Json -Compress
    '''.replace('PID_UNDER_TEST', str(proc.pid))
    result = subprocess.run(
        ['powershell.exe', '-NoProfile', '-NonInteractive', '-Command', script],
        check=True, capture_output=True, timeout=30, creationflags=subprocess.CREATE_NO_WINDOW)
    data = json.loads(result.stdout)
    assert proc.poll() is None
    assert data['tdlib'], 'TDLib was not loaded'
    assert not data['ports'], 'native app has a TCP listener'
    assert not data['webview'] and not (profile / 'webview').exists(), 'unexpected WebView2 runtime'
    assert data['privateWorkingSet'] > 0
    assert_locked(profile, True)
    print(f'{stage}: PID {proc.pid} private working set {data["privateWorkingSet"] / 2**20:.1f} MiB', flush=True)


def tray_command(proc, name):
    # muda 0.22.3 allocates WM_COMMAND IDs from 1000 in creation order. Check the
    # pinned mapping before sending anything. Never send global mouse or key events.
    lock = (BASE / 'Cargo.lock').read_text(encoding='utf8')
    assert 'name = "muda"\nversion = "0.22.3"' in lock, 'recheck the native tray command mapping'
    tray = (BASE / 'src/gui/tray.rs').read_text(encoding='utf8')
    names = re.findall(r'MenuItem::with_id\(\s*"([^"]+)"', tray)
    assert names == ['open', 'startup', 'notify', 'quit'] and name in ('open', 'quit')
    post(proc, window(proc, 'tray'), WM_COMMAND, 1000 + names.index(name))


def check_desktop(parent, *, existing_db=None):
    # Verify the release uses the GUI subsystem even when the runner hides console windows.
    with EXE.open('rb') as f:
        f.seek(0x3c)
        f.seek(int.from_bytes(f.read(4), 'little'))
        assert f.read(4) == b'PE\0\0'
        f.seek(20 + 68, 1)
        assert int.from_bytes(f.read(2), 'little') == 2, 'packaged app opens a console'

    local_app_data = parent / '用户 目录'
    folder = local_app_data / 'Programs' / 'TelegramEnhance'
    folder.mkdir(parents=True)
    installed_exe = folder / 'TelegramEnhance.exe'
    shutil.copyfile(EXE, installed_exe)
    shutil.copyfile(BASE / 'native' / 'tdjson.dll', folder / 'tdjson.dll')
    (folder / 'installed.flag').touch()

    config = local_app_data / 'TelegramEnhance'
    profile = config / 'data'
    start_hidden = existing_db is not None
    if start_hidden:
        profile = parent / '已有 记录'
        profile.mkdir()
        shutil.copyfile(existing_db, profile / 'workspace.redb')
        (profile / 'runtime.json').write_text('{}', encoding='utf8')
        config.mkdir()
        (config / 'profile.txt').write_text(str(profile) + '\n', encoding='utf-8-sig')

    env = dict(os.environ, LOCALAPPDATA=str(local_app_data), APPDATA=str(parent / 'Roaming'))
    args = [str(installed_exe)]
    options = dict(cwd=folder, env=env, creationflags=subprocess.CREATE_NO_WINDOW)
    proc = subprocess.Popen(args + (['--tray'] if start_hidden else []), **options)
    db = profile / 'workspace.redb'
    try:
        wait_until(proc, lambda: window(proc, 'tray') and db.is_file(), 'native tray or database missing')
        assert not (profile / 'runtime.json').exists()
        if start_hidden:
            snapshot(proc, profile, 'Cold tray')
            assert not window(proc), 'background start unexpectedly showed the window'
            tray_command(proc, 'open')
        hwnd = wait_until(proc, lambda: window(proc), 'main window did not appear')
        snapshot(proc, profile, 'Native window')
        post(proc, hwnd, WM_CLOSE)
        wait_until(proc, lambda: owner(hwnd) != proc.pid, 'close failed to destroy the GUI window')
        snapshot(proc, profile, 'After close')
        assert not window(proc) and window(proc, 'tray')
        # A second launch must signal the first process, never take over its data.
        subprocess.run(args, **options, check=True, timeout=12)
        wait_until(proc, lambda: window(proc), 'second launch failed to reopen the main window')
        snapshot(proc, profile, 'Reopened window')
        if start_hidden:
            assert not (config / 'data').exists(), 'restart created a second database directory'
        tray_command(proc, 'quit')
        dialog = wait_until(proc, lambda: window(proc, 'exit'), 'exit confirmation missing')
        post(proc, dialog, WM_COMMAND, IDYES)
        assert proc.wait(timeout=20) == 0
        assert_locked(profile, False)
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
    return db


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='telegram-enhance-') as tmp:
        root = Path(tmp).resolve()
        database = check_desktop(root / 'window')
        check_desktop(root / 'tray', existing_db=database)
    print(f'PASS: {VERSION}, native GUI, TDLib, no WebView2 or TCP listener, tray, single instance and quit')
