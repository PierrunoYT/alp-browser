# Copyright (C) 2026 PierrunoYT
# SPDX-License-Identifier: GPL-3.0-or-later
# Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

"""What differs between the systems, and how to press keys and look at the screen on Windows.

The other files take everything from here with `*`, also what this one imports."""

import json
import os
import plistlib
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import threading
import time
import uuid
import zlib
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlencode, urlparse

MAC = sys.platform == "darwin"
WINDOWS = sys.platform == "win32"
# WebKitGTK and WebView2 send all hosts below `localhost` to this computer by themselves.
DOMAIN = "test" if MAC else "localhost"
PORT = int(os.environ.get("ALP_TEST_PORT", "8123"))
SHOTS = Path("target/app-test")
# The height of the title bar, which only counts as a part of the window on macOS, and of the toolbar.
TITLE_BAR = 32 if MAC else 0
TOOLBAR = 82

# What the arrow keys can reach in the menu of a tab if there are other tabs on both sides.
TAB_MENU = ["Pin tab", "Duplicate tab", "Mute tab", "Close tab", "Close other tabs", "Close tabs to the right",
            # On Windows, they also reach what is not possible. No tab may be closed before the others are used.
            *(["Reopen closed tab"] if WINDOWS else []),
            # The last ones are only there in the sidebar.
            "Show next to the active tab", "Add to favorites", "New folder with this tab", "Change name and icon"]

# The same with two selected tabs in the sidebar.
SELECTION_MENU = ["Pin 2 tabs", "Mute 2 tabs", "Copy links to 2 tabs", "Open 2 tabs as split view", "Close 2 tabs",
                  "Archive 2 tabs", "New folder with 2 tabs"]

FOLDER_MENU = ["Rename folder", "New folder inside", "Copy links to its tabs", "Copy folder to share",
               "Turn into a space"]


def output(*command):
    return subprocess.run(command, capture_output=True, text=True).stdout.strip()


def ask_to_close(window):
    """Does on Linux what a click on the button that closes the window does. The test has no window manager."""
    import ctypes

    x11 = ctypes.CDLL("libX11.so.6")
    x11.XOpenDisplay.restype, x11.XInternAtom.restype = ctypes.c_void_p, ctypes.c_ulong
    display = ctypes.c_void_p(x11.XOpenDisplay(None))
    atom = lambda name: x11.XInternAtom(display, name, False)
    # An `XClientMessageEvent`, whose fields all start at a multiple of eight bytes.
    fields = [33, 0, True, display.value, window, atom(b"WM_PROTOCOLS"), 32, atom(b"WM_DELETE_WINDOW")]
    event = (ctypes.c_long * 24)(*fields)
    x11.XSendEvent(display, ctypes.c_ulong(window), False, ctypes.c_long(0), ctypes.byref(event))
    x11.XCloseDisplay(display)


if WINDOWS:
    import ctypes
    import msvcrt
    from ctypes import wintypes

    user32 = ctypes.WinDLL("user32", use_last_error=True)
    gdi32 = ctypes.WinDLL("gdi32", use_last_error=True)
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    for function in (user32.GetDC, user32.GetForegroundWindow, user32.GetAncestor, gdi32.CreateCompatibleDC,
                     gdi32.CreateCompatibleBitmap, gdi32.SelectObject, kernel32.CreateFileW, kernel32.OpenProcess):
        function.restype = wintypes.HANDLE
    # Otherwise, Windows changes all places and sizes if the screen is scaled.
    user32.SetProcessDpiAwarenessContext(wintypes.HANDLE(-4))

    # The names are those of `xdotool`. Letters and digits have the code of their character.
    KEYS = {"Tab": 0x09, "Return": 0x0D, "shift": 0x10, "ctrl": 0x11, "alt": 0x12, "Escape": 0x1B, "space": 0x20,
            "Prior": 0x21, "Next": 0x22, "Left": 0x25, "Up": 0x26, "Right": 0x27, "Down": 0x28, "super": 0x5B,
            "F5": 0x74, "F11": 0x7A, "equal": 0xBB, "comma": 0xBC}
    EXTENDED, RELEASED, CHARACTER = 1, 2, 4
    MOUSE = {("left", True): 0x2, ("left", False): 0x4, ("right", True): 0x8, ("right", False): 0x10,
             ("middle", True): 0x20, ("middle", False): 0x40}
    WM_CLOSE = 0x10

    class MouseInput(ctypes.Structure):
        _fields_ = [("x", wintypes.LONG), ("y", wintypes.LONG), ("data", wintypes.DWORD),
                    ("flags", wintypes.DWORD), ("time", wintypes.DWORD), ("extra", ctypes.c_size_t)]

    class KeyInput(ctypes.Structure):
        _fields_ = [("key", wintypes.WORD), ("scan", wintypes.WORD), ("flags", wintypes.DWORD),
                    ("time", wintypes.DWORD), ("extra", ctypes.c_size_t)]

    class AnyInput(ctypes.Union):
        _fields_ = [("mouse", MouseInput), ("key", KeyInput)]

    class Input(ctypes.Structure):
        _fields_ = [("kind", wintypes.DWORD), ("value", AnyInput)]

    def send(event):
        if not user32.SendInput(1, ctypes.byref(event), ctypes.sizeof(event)):
            raise ctypes.WinError(ctypes.get_last_error())

    def send_key(key, flags=0):
        # Without this, these count as keys of the number pad, which Shift changes.
        if KEYS["Prior"] <= key <= KEYS["Down"]:
            flags |= EXTENDED
        send(Input(1, AnyInput(key=KeyInput(key=key, scan=user32.MapVirtualKeyW(key, 0), flags=flags))))

    def send_text(text):
        for character in text:
            for flags in (CHARACTER, CHARACTER | RELEASED):
                send(Input(1, AnyInput(key=KeyInput(scan=ord(character), flags=flags))))
            time.sleep(0.005)

    def send_button(button, pressed):
        send(Input(0, AnyInput(mouse=MouseInput(flags=MOUSE[button, pressed]))))

    def turn_wheel(steps, pause):
        """Turns the mouse wheel, away from the user if the number is positive."""
        for _ in range(abs(steps)):
            turn = 120 if steps > 0 else -120
            send(Input(0, AnyInput(mouse=MouseInput(data=turn & 0xFFFFFFFF, flags=0x800))))
            time.sleep(pause)

    def text_of(window):
        text = ctypes.create_unicode_buffer(1024)
        user32.GetWindowTextW(wintypes.HWND(window), text, len(text))
        return text.value

    class ThreadInfo(ctypes.Structure):
        _fields_ = [("size", wintypes.DWORD), ("flags", wintypes.DWORD)] + [
            (name, wintypes.HWND) for name in ("active", "focus", "capture", "menu", "moved", "caret")
        ] + [("place", wintypes.RECT)]

    def keyboard_in(window):
        """The part of this window that has the keyboard, with those around it."""
        info = ThreadInfo(size=ctypes.sizeof(ThreadInfo))
        thread = user32.GetWindowThreadProcessId(wintypes.HWND(window), None)
        user32.GetGUIThreadInfo(thread, ctypes.byref(info))
        parts, part = [], info.focus
        while part:
            name = ctypes.create_unicode_buffer(256)
            user32.GetClassNameW(wintypes.HWND(part), name, len(name))
            shown = "" if user32.IsWindowVisible(wintypes.HWND(part)) else " (hidden)"
            parts.append(f"{name.value}{shown}")
            part = user32.GetAncestor(wintypes.HWND(part), 1) if part != window else None
        return parts

    def window_of(process):
        """The window of the Alp with this process ID."""
        found = []

        @ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
        def look(window, _):
            owner = wintypes.DWORD()
            user32.GetWindowThreadProcessId(wintypes.HWND(window), ctypes.byref(owner))
            if (owner.value == process and user32.IsWindowVisible(wintypes.HWND(window))
                    and text_of(window).endswith("Alp")):
                found.append(window)
            return True

        user32.EnumWindows(look, 0)
        return found[0] if found else None

    def close_window(process):
        user32.PostMessageW(wintypes.HWND(window_of(process)), WM_CLOSE, 0, 0)

    def is_running(process):
        """Whether there is a process with this ID that has not ended."""
        handle = kernel32.OpenProcess(0x100000, False, process)
        if not handle:
            return False
        ended = kernel32.WaitForSingleObject(wintypes.HANDLE(handle), 0) == 0
        kernel32.CloseHandle(wintypes.HANDLE(handle))
        return not ended

    def children(process, text):
        """The IDs of the processes that this one has started and that have the text in their command line."""
        condition = f"ParentProcessId={process} and CommandLine like '%{text}%'"
        return output("powershell", "-NoProfile", "-Command",
                      f'(Get-CimInstance Win32_Process -Filter "{condition}").ProcessId')

    def pixels_of_screen(x, y, width, height):
        """Four bytes for each pixel: blue, green, red and an unused one."""
        screen = wintypes.HDC(user32.GetDC(None))
        memory = wintypes.HDC(gdi32.CreateCompatibleDC(screen))
        bitmap = wintypes.HBITMAP(gdi32.CreateCompatibleBitmap(screen, width, height))
        before = wintypes.HANDLE(gdi32.SelectObject(memory, bitmap))
        copied = gdi32.BitBlt(memory, 0, 0, width, height, screen, x, y, 0x00CC0020)
        gdi32.SelectObject(memory, before)
        # A negative height puts the first row at the top.
        header = ctypes.create_string_buffer(struct.pack("<LllHHLLllLL", 40, width, -height, 1, 32, *[0] * 6))
        pixels = ctypes.create_string_buffer(width * height * 4)
        rows = gdi32.GetDIBits(memory, bitmap, 0, height, pixels, header, 0)
        gdi32.DeleteObject(bitmap)
        gdi32.DeleteDC(memory)
        user32.ReleaseDC(None, screen)
        return pixels.raw if copied and rows else b""

    def write_png(file, width, height, pixels):
        colors = bytearray(width * height * 3)
        for index in range(3):
            colors[index::3] = pixels[2 - index::4]
        rows = b"".join(b"\0" + colors[start:start + width * 3] for start in range(0, len(colors), width * 3))
        parts = [(b"IHDR", struct.pack(">LLBBBBB", width, height, 8, 2, 0, 0, 0)), (b"IDAT", zlib.compress(rows)),
                 (b"IEND", b"")]
        Path(file).write_bytes(b"\x89PNG\r\n\x1a\n" + b"".join(
            struct.pack(">L", len(data)) + kind + data + struct.pack(">L", zlib.crc32(kind + data))
            for kind, data in parts))

    def downloads_folder():
        folder = ctypes.c_wchar_p()
        name = uuid.UUID("374DE290-123F-4565-9164-39C4925E467B").bytes_le
        ctypes.OleDLL("shell32").SHGetKnownFolderPath(name, 0, None, ctypes.byref(folder))
        return Path(folder.value)

    def read_shared(file):
        """Reads a file without keeping Alp from replacing it meanwhile, unlike `open`."""
        handle = kernel32.CreateFileW(str(file), 0x80000000, 7, None, 3, 0, None)
        if handle == wintypes.HANDLE(-1).value:
            raise ctypes.WinError(ctypes.get_last_error())
        with open(msvcrt.open_osfhandle(handle, os.O_RDONLY), encoding="utf-8") as content:
            return content.read()
