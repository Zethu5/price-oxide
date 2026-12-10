"""Check that an extra tray callback does not keep the menu open."""
import os
from pathlib import Path
import subprocess
import tempfile
import time

import win32con
import win32gui
import win32process


def wait_for(check):
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        if result := check():
            return result
        time.sleep(0.025)
    raise AssertionError("Timed out waiting for a window or menu.")


def window(class_name, title, process):
    hwnd = win32gui.FindWindow(class_name, title)
    if hwnd and win32process.GetWindowThreadProcessId(hwnd)[1] == process.pid:
        return hwnd


def check(exe):
    assert not win32gui.FindWindow("Poe2PriceOxideOverlay", None), "Exit Price Oxide first."
    assert not win32gui.FindWindow(None, "Price Oxide"), "Close Settings first."
    with tempfile.TemporaryDirectory(prefix="price-oxide-tray-") as local:
        env = {**os.environ, "LOCALAPPDATA": local, "HTTPS_PROXY": "http://127.0.0.1:1"}
        overlay = subprocess.Popen([exe, "--overlay"], env=env)
        settings = None
        try:
            hwnd = wait_for(lambda: window("Poe2PriceOxideOverlay", None, overlay))
            settings = subprocess.Popen([exe, "--settings"], env=env)
            wait_for(lambda: window(None, "Price Oxide", settings))

            def menu():
                return window("#32768", None, overlay)

            def right_click():
                win32gui.PostMessage(hwnd, win32con.WM_APP + 1, (400 << 16) | 400,
                                     win32con.WM_CONTEXTMENU)

            right_click()
            popup = wait_for(menu)
            right_click()
            # Let the menu dispatch the extra callback before dismissing it.
            time.sleep(0.2)
            win32gui.PostMessage(popup, win32con.WM_KEYDOWN, win32con.VK_ESCAPE, 0)
            wait_for(lambda: not win32gui.IsWindow(popup))
            time.sleep(0.2)
            assert not menu(), "The extra tray callback reopened the menu."

            right_click()
            win32gui.PostMessage(wait_for(menu), win32con.WM_KEYDOWN, ord("X"), 0)
            assert settings.wait(6) == 0, "Tray Exit did not close Settings."
            assert overlay.wait(6) == 0, "Tray Exit did not close the overlay."
            print("The tray menu dismissed, reopened, and closed Settings and the overlay.")
        finally:
            for app in (settings, overlay):
                if app is not None and app.poll() is None:
                    app.terminate()
                    app.wait(5)


if __name__ == "__main__":
    check(Path(__file__).resolve().parents[2] / "target/release/price-oxide.exe")
