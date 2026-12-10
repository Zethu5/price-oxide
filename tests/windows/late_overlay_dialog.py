"""Verify recovery dismisses an error dialog that opens after the overlay is ready."""
import ctypes as c
from ctypes import wintypes as w
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

import win32con
import win32gui
import win32process

user = c.WinDLL("user32")
user.FindWindowExW.argtypes = [w.HWND, w.HWND, w.LPCWSTR, w.LPCWSTR]
user.FindWindowExW.restype = w.HWND
user.MessageBoxW.argtypes = [w.HWND, w.LPCWSTR, w.LPCWSTR, w.UINT]


def wait_for(check, seconds=10):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if result := check():
            return result
        time.sleep(0.025)
    raise AssertionError("Timed out waiting for the expected window state.")


def title(root, role):
    return f"Poe2PriceOxideOwner:{role}:{root}"


def owner(root, role):
    return user.FindWindowExW(-3, None, "STATIC", title(root, role))


def fixture(root):
    marker = win32gui.CreateWindow("STATIC", title(root, "overlay-error"),
                                  0, 0, 0, 0, 0, -3, 0, 0, None)
    try:
        assert not owner(root, "overlay-ready"), "Overlay already recovered at readiness check."
        (root / "checked").touch()
        wait_for(lambda: (root / "show").exists(), seconds=20)
        result = user.MessageBoxW(None, "Delayed startup error (test)", "Price Oxide", win32con.MB_ICONERROR)
        assert result in (win32con.IDOK, win32con.IDCANCEL)
    finally:
        win32gui.DestroyWindow(marker)


def check(exe):
    assert exe.is_file(), f"Desktop EXE not found: {exe}"
    assert not win32gui.FindWindow("Poe2PriceOxideOverlay", None), "Exit the running overlay first."
    assert not win32gui.FindWindow(None, "Price Oxide"), "Close Price Oxide before the test."
    with tempfile.TemporaryDirectory(prefix="price-oxide-late-dialog-") as local:
        root = Path(local) / "price-oxide"
        root.mkdir()
        failed = subprocess.Popen([sys.executable, __file__, "--fixture", root])
        overlay = None
        try:
            wait_for(lambda: (root / "checked").exists())
            overlay = subprocess.Popen([exe, "--overlay"], env={**os.environ, "LOCALAPPDATA": local})
            wait_for(lambda: owner(root, "overlay-ready"))
            time.sleep(1.5)
            assert failed.poll() is None and not win32gui.FindWindow("#32770", "Price Oxide")
            (root / "show").touch()
            try:
                result = failed.wait(5)
            except subprocess.TimeoutExpired as error:
                raise AssertionError("Recovery did not dismiss the late dialog.") from error
            assert result == 0, "The delayed dialog fixture failed."
            assert not win32gui.FindWindow("#32770", "Price Oxide") and overlay.poll() is None
            print("Recovery dismissed the dialog that appeared 1.5 seconds after startup.")
        finally:
            for hwnd in (win32gui.FindWindow("#32770", "Price Oxide"),
                         win32gui.FindWindow("Poe2PriceOxideOverlay", None)):
                if hwnd and win32process.GetWindowThreadProcessId(hwnd)[1] in (failed.pid, overlay and overlay.pid):
                    win32gui.PostMessage(hwnd, win32con.WM_CLOSE, 0, 0)
            for process in (failed, overlay):
                if process and process.poll() is None:
                    try:
                        process.wait(6)
                    except subprocess.TimeoutExpired:
                        process.terminate()
                        process.wait(5)


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "--fixture":
        fixture(Path(sys.argv[2]))
    else:
        default_exe = Path(__file__).resolve().parents[2] / "target/release/price-oxide.exe"
        check(Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else default_exe)
