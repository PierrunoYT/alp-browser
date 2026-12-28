# Copyright (C) 2026 PierrunoYT
# SPDX-License-Identifier: GPL-3.0-or-later
# Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

"""Starts Alp, uses it like a person, and waits for what it does."""

from .server import *


def wait_for(what, check, seconds=15):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if result := check():
            return result
        time.sleep(0.1)
    # Keys that went elsewhere look like a page that does not open.
    if MAC:
        focus = ""
    elif WINDOWS:
        messages = app.home / "messages.txt"
        said = messages.read_text(errors="replace").splitlines()[-3:] if messages.exists() else []
        front = user32.GetForegroundWindow()
        focus = (f"; the window {text_of(front)!r} has the keyboard in {keyboard_in(front)}; Alp said {said}; "
                 f"requests: {requests[-4:]}")
    else:
        focus = f"; window {output('xdotool', 'getwindowfocus')} has the keyboard, not {app.window()}"
    raise AssertionError(f"{what}; the title is {app.title()!r}{focus}")


class OtherWindow:
    """The process of a window that Alp has opened itself, with the methods of `Popen`."""

    def __init__(self, process):
        self.pid = process

    def poll(self):
        if WINDOWS:
            return None if is_running(self.pid) else 0
        try:
            os.kill(self.pid, 0)
        except ProcessLookupError:
            return 0

    def wait(self, timeout):
        end = time.monotonic() + timeout
        while self.poll() is None:
            if time.monotonic() > end:
                raise subprocess.TimeoutExpired("alp", timeout)
            time.sleep(0.1)

    def terminate(self):
        os.kill(self.pid, signal.SIGTERM)

    def kill(self):
        # On Windows, this is all that there is.
        try:
            os.kill(self.pid, signal.SIGTERM if WINDOWS else signal.SIGKILL)
        except PermissionError:
            # Windows says this about a process that is ending already.
            if not WINDOWS:
                raise


class App:
    def __init__(self, binary):
        self.binary = str(Path(binary).resolve())
        self.process = None
        # Windows that Alp has opened itself.
        self.others = []
        # More environment variables for the next start.
        self.variables = {}
        self.home = Path(tempfile.mkdtemp(prefix="alp-app-test-"))
        name = "alp"
        info = Path(self.binary).parent.parent / "Info.plist"
        if info.exists():
            name = plistlib.loads(info.read_bytes())["CFBundleIdentifier"]
        self.profile = self.home / (f"Library/Application Support/{name}" if MAC else "data/alp")
        self.downloads = self.home / "Downloads"
        if WINDOWS:
            self.profile = self.home / "Alp"
            # WebView2 always takes the folder of the user.
            self.downloads = downloads_folder()
        elif not MAC:
            # Keeps the test out of the downloads of the user.
            (self.home / "config").mkdir()
            (self.home / "config/user-dirs.dirs").write_text(f'XDG_DOWNLOAD_DIR="{self.downloads}"\n')

    def script(self, text):
        return output("osascript", "-e", 'tell application "System Events" to tell (first process whose '
                      f"unix id is {self.process.pid})\n{text}\nend tell")

    def window(self):
        if WINDOWS:
            return window_of(self.process.pid)
        # Menus have the name of the program.
        search = ("xdotool", "search", "--all", "--onlyvisible", "--pid", str(self.process.pid), "--name", " - Alp$")
        return output(*search).split("\n")[-1]

    def opened(self, option):
        """The window that this one has opened with an option."""
        if WINDOWS:
            find = lambda: children(self.process.pid, option)
        else:
            find = lambda: output("pgrep", "-P", str(self.process.pid), "-f", "--", option)
        self.others.append(OtherWindow(int(wait_for("no other window opened", find, 30).split()[0])))
        return self.others[-1]

    @contextmanager
    def using(self, window, comes_to_front=False):
        """Uses another window for a while. It may have to come to the front by itself."""
        before, self.process = self.process, window
        try:
            wait_for("the window did not open", self.title, 60)
            if comes_to_front and WINDOWS:
                wait_for("the window is not in front", lambda: user32.GetForegroundWindow() == self.window())
            elif comes_to_front and MAC:
                wait_for("the window is not in front", lambda: self.script("get frontmost") == "true")
            else:
                self.focus()
            yield
        finally:
            self.process = before

    def press_in_another_program(self, key, held):
        """Presses keys while another program is in front, or none on Linux, where it holds them for a while."""
        if MAC:
            script = lambda text: output("osascript", "-e", f'tell application "System Events" to {text}')
            script('set frontmost of process "Finder" to true')
            time.sleep(0.5)
            script(f'keystroke "{key}" using {held}')
        elif WINDOWS:
            user32.ShowWindow(wintypes.HWND(self.window()), 6)
            wait_for("Alp is still in front", lambda: user32.GetForegroundWindow() != self.window())
            codes = [KEYS[name] for name in held] + [ord(key.upper())]
            for code in codes:
                send_key(code)
            time.sleep(0.05)
            for code in reversed(codes):
                send_key(code, RELEASED)
        else:
            output("xdotool", "windowfocus", output("xdotool", "search", "--maxdepth", "0", "").split("\n")[0])
            keys = "+".join([*held, key])
            output("xdotool", "keydown", keys, "sleep", "1.5", "keyup", keys)

    def close(self):
        """Closes the window like a person. Alp then does what it does at the end."""
        if MAC:
            self.focus()
            self.press("quit")
        elif WINDOWS:
            close_window(self.process.pid)
        else:
            ask_to_close(int(self.window()))
        wait_for("the window did not close", lambda: self.process.poll() is not None)

    def scale(self):
        """How many pixels of the screen are one of the window. Only used on Windows."""
        return user32.GetDpiForWindow(wintypes.HWND(self.window())) / 96

    def environment(self):
        # On macOS, this only moves the profile. WebKit keeps its data apart from the installed app itself.
        folders = ({"HOME": self.home} if MAC else {"LOCALAPPDATA": self.home} if WINDOWS
                   else {"XDG_DATA_HOME": self.home / "data", "XDG_CONFIG_HOME": self.home / "config"})
        return {**os.environ, **{name: str(folder) for name, folder in folders.items()}, **self.variables}

    def start(self, *addresses):
        # Windows gives a program without a console nothing to write to.
        # Those of the last start would look like the cause of a failure.
        errors = open(self.home / "messages.txt", "wb") if WINDOWS else None
        self.process = subprocess.Popen([self.binary, *addresses], env=self.environment(), stderr=errors)
        if errors:
            errors.close()
        wait_for("the window did not open", self.title, 90)
        self.focus()

    def focus(self):
        if MAC:
            self.script("set frontmost to true")
        elif WINDOWS:
            # Only the program that sent the last key may bring a window to the front. This one does nothing.
            send_key(0xE8)
            send_key(0xE8, RELEASED)
            window = self.window()
            user32.SetForegroundWindow(wintypes.HWND(window))
            wait_for("Alp did not come to the front", lambda: user32.GetForegroundWindow() == window)
        else:
            output("xdotool", "windowfocus", "--sync", self.window())

    def delete_profile(self):
        shutil.rmtree(self.profile, ignore_errors=True)
        return not self.profile.exists()

    def start_anew(self):
        self.stop()
        self.end_others()
        if WINDOWS:
            # The processes of WebView2 end a little later than Alp, and keep their files until then.
            wait_for("the profile is still in use", self.delete_profile, 30)
        else:
            self.delete_profile()
        (self.profile / "lists").mkdir(parents=True)
        for name in LISTS:
            text = RULES if name == LISTS[0] else "! Title: Empty\n"
            (self.profile / "lists" / f"{name}.txt").write_text(text)
        # Without settings, Alp shows its welcome.
        (self.profile / "settings.json").write_text("{}")
        # As if Alp had just asked for the latest version.
        (self.profile / "latest-version.txt").write_text("0.0.1")
        self.start(url("a", "home"))
        if WINDOWS:
            # Alp has the rules before it opens the window.
            start = time.monotonic()
            wait_title("home probe=true plain=none", 60)
            if (seconds := time.monotonic() - start) > 15:
                print(f"slow    the first page took {seconds:.0f} s", flush=True)
            # Virtual machines often have a small screen, which the window would not fit on.
            self.place(20, 40, 960, 640)
            return
        compiled = self.profile / "lists.compiled"
        wait_for("the rules were not compiled", lambda: compiled.exists() and "hiding" in compiled.read_text(), 60)
        wait_title("home")

    def stop(self):
        if self.process and self.process.poll() is None:
            # Alp also saves its tabs while it runs.
            if MAC:
                self.press("quit")
            elif WINDOWS:
                close_window(self.process.pid)
            else:
                self.process.terminate()
            try:
                self.process.wait(10)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()
        self.process = None

    def end_others(self):
        """Ends the windows that a failed test has left."""
        for window in self.others:
            if window.poll() is None:
                window.kill()
                window.wait(15)
        self.others.clear()

    def title(self):
        if self.process is None or self.process.poll() is not None:
            return ""
        if MAC:
            return self.script("get name of window 1")
        window = self.window()
        if WINDOWS:
            return text_of(window) if window else ""
        return output("xdotool", "getwindowname", window) if window else ""

    def front_window(self):
        """The window that has the keyboard on Windows, if it is the one of Alp or a list in front of it."""
        front = user32.GetForegroundWindow()
        return front if user32.GetAncestor(wintypes.HWND(front), 3) == self.window() else None

    def check_keyboard(self):
        """Keeps keys away from other programs on Windows."""
        check(self.front_window(), "Alp is not in front")

    def key(self, keys):
        """Presses keys together, on Windows and Linux."""
        if WINDOWS:
            self.check_keyboard()
            codes = [KEYS.get(key) or ord(key.upper()) for key in keys.split("+")]
            for code in codes:
                send_key(code)
            # Alp looks at Ctrl, Shift and Alt when it learns of the other key, which takes a while on a busy PC.
            time.sleep(0.12)
            for code in reversed(codes):
                send_key(code, RELEASED)
        else:
            output("xdotool", "key", keys)

    def press(self, action):
        if not MAC and not WINDOWS and not output("xdotool", "getwindowfocus"):
            # Without a window manager, the display sometimes takes the keyboard away from a new window.
            self.focus()
        if MAC:
            key = {"address": 'keystroke "l"', "back": 'keystroke "["', "forward": 'keystroke "]"',
                   "reload": 'keystroke "r"', "close tab": 'keystroke "w"', "quit": 'keystroke "q"',
                   "new tab": 'keystroke "t"', "first tab": 'keystroke "1"', "second tab": 'keystroke "2"',
                   "last tab": 'keystroke "9"', "settings": 'keystroke ","', "move left": "key code 116", "move right": "key code 121",
                   "mute": 'keystroke "m"', "new window": 'keystroke "n"', "private window": 'keystroke "n"',
                   "downloads": 'keystroke "l"', "duplicate": 'keystroke "k"', "reopen": 'keystroke "t"',
                   "zoom in": 'keystroke "="', "zoom reset": 'keystroke "0"', "bookmark": 'keystroke "d"',
                   "bookmarks": 'keystroke "b"', "reload without cache": 'keystroke "r"',
                   "history": 'keystroke "y"', "bookmarks bar": 'keystroke "b"',
                   "sidebar": 'keystroke "l"'}.get(action)
            if action == "split":
                key = 'keystroke "d"'
            if action in ("next space", "previous space"):
                key = f"key code {124 if action == 'next space' else 123}"
            if action == "next tab":
                key = "key code 48"
            if action == "own":
                key = 'keystroke "e"'
            if action in ("copy address", "paste"):
                key = f'keystroke "{"c" if action == "copy address" else "v"}"'
            if action in ("first space", "second space"):
                key = f'keystroke "{1 if action == "first space" else 2}"'
            held = ("{control down, shift down}" if action.startswith("move")
                    else "{command down, shift down}" if action in ("private window", "duplicate", "reopen",
                                                                    "reload without cache", "bookmarks bar",
                                                                    "sidebar", "split", "copy address")
                    else "{command down, option down}" if action in ("downloads", "bookmarks", "next space",
                                                                     "previous space")
                    else "control down" if action in ("mute", "first space", "second space", "next tab")
                    else "command down")
            self.script(f"{key} using {held}")
        else:
            self.key({"address": "ctrl+l", "back": "alt+Left", "forward": "alt+Right",
                      "reload": "F5", "close tab": "ctrl+w", "new tab": "ctrl+t",
                      "first tab": "ctrl+1", "second tab": "ctrl+2", "last tab": "ctrl+9",
                      "settings": "ctrl+comma", "move left": "ctrl+shift+Prior", "move right": "ctrl+shift+Next",
                      "mute": "ctrl+m", "new window": "ctrl+n", "private window": "ctrl+shift+n",
                      "downloads": "ctrl+j", "duplicate": "ctrl+shift+k",
                      "reopen": "ctrl+shift+t", "zoom in": "ctrl+equal",
                      "zoom reset": "ctrl+0", "bookmark": "ctrl+d",
                      "bookmarks": "ctrl+shift+o", "reload without cache": "ctrl+shift+r",
                      "history": "ctrl+h", "bookmarks bar": "ctrl+shift+b", "sidebar": "ctrl+shift+l",
                      "first space": "alt+1", "second space": "alt+2", "split": "ctrl+shift+d",
                      "next space": "ctrl+alt+Right", "previous space": "ctrl+alt+Left",
                      "copy address": "ctrl+shift+c", "paste": "ctrl+v", "next tab": "ctrl+Tab",
                      "own": "ctrl+e"}[action])

    def type(self, text):
        """Types text on Windows and Linux."""
        if WINDOWS:
            self.check_keyboard()
            send_text(text)
        else:
            output("xdotool", "type", "--delay", "5", text)

    def add_picture_to_note(self, file):
        """Adds a PNG file to the note on screen, whose title has the keyboard."""
        if MAC:
            output("osascript", "-e", f'set the clipboard to (read (POSIX file "{file}") as «class PNGf»)')
            self.press("paste")
        elif WINDOWS:
            output("powershell", "-NoProfile", "-Command", f"Set-Clipboard -LiteralPath '{file}'")
            self.press("paste")
        else:
            # WebKitGTK does not tell pages about pictures in the clipboard. This button is the second one.
            for key in ("Tab", "Tab", "space"):
                self.key(key)
            dialog = lambda: output("xdotool", "search", "--onlyvisible", "--name", "Select Files")
            window = wait_for("there is no dialog for the file", dialog)
            output("xdotool", "windowfocus", "--sync", window)
            # The first key only shows the field.
            for text in ("/", str(file)[1:]):
                time.sleep(0.5)
                self.type(text)
            self.key("Return")
            wait_for("the dialog for the file is still there", lambda: not dialog())
            self.focus()
        time.sleep(0.2)

    def arrow_down(self):
        self.script("key code 125") if MAC else self.key("Down")

    def press_control(self, name, times=1):
        """Presses a control in the settings."""
        # The keyboard starts at the chosen search engine. On macOS, Tab alone only goes to text fields.
        steps = {"restore tabs": 1, "delete site data": 2, "keys for a small window": 6}[name]
        left, top, width, _ = self.bounds()
        # The settings are in the middle, and at most 800 wide.
        left += max(24, (width - 800) // 2)
        # That one is here.
        engine = lambda: self.pixels(left + 10, top + TITLE_BAR + 200, 40)[0]
        before, start = engine(), time.monotonic()
        self.press("settings")
        wait_for("the settings did not open", lambda: engine() != before)
        if (seconds := time.monotonic() - start) > 1:
            print(f"slow    the settings took {seconds:.1f} s", flush=True)
        time.sleep(1)
        for _ in range(steps):
            self.script("key code 48 using option down") if MAC else self.key("Tab")
            time.sleep(0.2)
        for _ in range(times):
            self.script("key code 49") if MAC else self.key("space")
            time.sleep(0.5)
        self.screenshot(name.replace(" ", "_"))

    def go(self, address, suggestion=False):
        """Opens an address, or the first suggestion for it."""
        self.press("address")
        time.sleep(0.5)
        self.enter(address, suggestion)

    def open_with_command_bar(self, text, action="new tab", suggestion=False):
        """Takes the first offer for the text, or the second one."""
        self.press(action)
        time.sleep(1)
        self.enter(text, suggestion)

    def enter(self, text, suggestion=False):
        """Types text and presses Enter."""
        self.script(f'keystroke "{text}"') if MAC else self.type(text)
        if suggestion:
            time.sleep(1)
            self.arrow_down()
        time.sleep(0.3)
        self.script("key code 36") if MAC else self.key("Return")

    def bounds(self):
        if MAC:
            # A busy Mac sometimes does not answer.
            place = lambda: self.script("get {position, size} of window 1")
            numbers = wait_for("macOS does not tell where the window is", place).split(",")
        elif WINDOWS:
            _, inner = self.rectangles()
            numbers = [round(number / self.scale()) for number in inner]
        else:
            lines = output("xdotool", "getwindowgeometry", "--shell", self.window()).split("\n")
            values = dict(line.split("=") for line in lines)
            numbers = [values[name] for name in ("X", "Y", "WIDTH", "HEIGHT")]
        return [int(number) for number in numbers]

    def rectangles(self):
        """The place and size of the window on Windows, with its title bar and edges and without them."""
        window = wintypes.HWND(self.window())
        outer, inner, corner = wintypes.RECT(), wintypes.RECT(), wintypes.POINT()
        user32.GetWindowRect(window, ctypes.byref(outer))
        user32.GetClientRect(window, ctypes.byref(inner))
        user32.ClientToScreen(window, ctypes.byref(corner))
        return ([outer.left, outer.top, outer.right - outer.left, outer.bottom - outer.top],
                [corner.x, corner.y, inner.right, inner.bottom])

    def place(self, x, y, width, height):
        """Moves the window and changes its size."""
        if MAC:
            self.script(f"set position of window 1 to {{{x}, {y}}}\nset size of window 1 to {{{width}, {height}}}")
        elif WINDOWS:
            wanted = [round(number * self.scale()) for number in (x, y, width, height)]
            place = [number + outer - inner for number, outer, inner in zip(wanted, *self.rectangles())]
            # Leaves the order of the windows and the keyboard alone.
            user32.SetWindowPos(wintypes.HWND(self.window()), None, *place, 0x14)
        else:
            window = self.window()
            output("xdotool", "windowmove", window, str(x), str(y), "windowsize", window, str(width), str(height))

    def processes_of_pages(self):
        """The processes of WebKitGTK or WebView2 that show the toolbar and the pages."""
        if WINDOWS:
            engine = children(self.process.pid, "--embedded-browser-webview")
            return [int(process) for process in children(engine, "--type=renderer").split()] if engine else []
        lines = [line.split(None, 2) for line in output("ps", "-eo", "pid=,ppid=,args=").split("\n")]
        family = {str(self.process.pid)}
        # A parent can come after its children.
        for _ in range(10):
            family |= {pid for pid, parent, _ in lines if parent in family}
        return [int(pid) for pid, _, program in lines
                if pid in family and program.split()[0].endswith("/WebKitWebProcess")]

    def move_mouse(self, x, y):
        """Moves the mouse on Windows."""
        if not user32.SetCursorPos(round(x * self.scale()), round(y * self.scale())):
            raise ctypes.WinError(ctypes.get_last_error())

    def rest_on(self, x, y):
        """Moves the mouse there from a place next to it, as a hand does."""
        if MAC:
            output("cliclick", f"m:{x + 3},{y}", "w:100", f"m:{x},{y}")
        elif WINDOWS:
            self.move_mouse(x + 3, y)
            time.sleep(0.1)
            self.move_mouse(x, y)
        else:
            output("xdotool", "mousemove", str(x + 3), str(y), "sleep", "0.1", "mousemove", str(x), str(y))

    def click_on_windows(self, x, y, button):
        self.move_mouse(x, y)
        time.sleep(0.3)
        send_button(button, True)
        time.sleep(0.05)
        send_button(button, False)

    def zoom_with_wheel(self, steps, pause=0.1):
        """Turns the mouse wheel above the page while Ctrl is pressed, on Windows."""
        left, top, *_ = self.bounds()
        self.move_mouse(left + 200, top + TOOLBAR + 150)
        self.check_keyboard()
        send_key(KEYS["ctrl"])
        turn_wheel(steps, pause)
        send_key(KEYS["ctrl"], RELEASED)

    def click(self, x, y):
        if MAC:
            output("cliclick", f"m:{x},{y}", "w:300", f"c:{x},{y}")
        elif WINDOWS:
            self.click_on_windows(x, y, "left")
        else:
            output("xdotool", "mousemove", str(x), str(y), "sleep", "0.3", "click", "1")

    def click_to_peek(self, x, y, key="shift"):
        """Clicks while Shift or another key is pressed."""
        if MAC:
            output("cliclick", f"m:{x},{y}", "w:300", f"kd:{key}", f"c:{x},{y}", "w:300", f"ku:{key}")
        elif WINDOWS:
            self.check_keyboard()
            send_key(KEYS[key])
            self.click_on_windows(x, y, "left")
            time.sleep(0.3)
            send_key(KEYS[key], RELEASED)
        else:
            output("xdotool", "mousemove", str(x), str(y), "sleep", "0.3", "keydown", key, "click", "1",
                   "sleep", "0.3", "keyup", key)

    def click_with_command(self, x, y):
        """Clicks while the Command key is pressed, or Ctrl on the other systems."""
        self.click_to_peek(x, y, "cmd" if MAC else "ctrl")

    def click_with_middle(self, x, y):
        """Clicks with the middle button."""
        if MAC:
            # `cliclick` cannot do this.
            output("osascript", "-l", "JavaScript", "-e", f"""ObjC.import("CoreGraphics");
                for (const kind of [$.kCGEventMouseMoved, $.kCGEventOtherMouseDown, $.kCGEventOtherMouseUp]) {{
                  $.CGEventPost($.kCGHIDEventTap,
                    $.CGEventCreateMouseEvent($(), kind, {{ x: {x}, y: {y} }}, $.kCGMouseButtonCenter));
                  delay(0.2);
                }}""")
        else:
            self.click_for_new_tab(x, y)

    def click_for_new_tab(self, x, y):
        """Clicks with the middle button, or with the Command key on macOS."""
        if MAC:
            output("cliclick", f"m:{x},{y}", "w:300", "kd:cmd", f"c:{x},{y}", "ku:cmd")
        elif WINDOWS:
            self.click_on_windows(x, y, "middle")
        else:
            output("xdotool", "mousemove", str(x), str(y), "sleep", "0.3", "click", "2")

    def choose_in_tab_menu(self, place, name, pinned=0, wait=0, menu=TAB_MENU):
        """Right-clicks the tab at this place, counted from zero, and chooses an entry after some seconds.
        `pinned` tells how many tabs are."""
        left, top, *_ = self.bounds()
        x = 44 * place + 22 if place < pinned else 44 * pinned + 220 * (place - pinned) + 80
        self.choose_in_menu_at(left + 6 + x, top + TITLE_BAR + 22, name, wait, menu)

    def right_click(self, x, y):
        if MAC:
            output("cliclick", f"m:{x},{y}", "w:300", f"rc:{x},{y}")
        elif WINDOWS:
            self.click_on_windows(x, y, "right")
        else:
            output("xdotool", "mousemove", str(x), str(y), "sleep", "0.3", "click", "3")

    def choose_in_menu_at(self, x, y, name, wait=0, menu=TAB_MENU):
        self.right_click(x, y)
        time.sleep(1)
        self.screenshot("tab_menu")
        time.sleep(wait)
        if MAC:
            self.script(f'keystroke "{name}"')
        else:
            # GTK has no search by name in menus. Windows only looks at the first letter.
            for _ in range(menu.index(name.replace("Unpin", "Pin")) + 1):
                self.key("Down")
                time.sleep(0.1)
        time.sleep(0.3)
        self.script("key code 36") if MAC else self.key("Return")
        time.sleep(0.5)

    def drag_tab(self, start, end):
        """Drags the tab at one place, counted from zero, to another one."""
        left, top, *_ = self.bounds()
        # Tabs are 220 wide as long as there is room.
        from_x, to_x = (left + 6 + 220 * place + 80 for place in (start, end))
        y = top + TITLE_BAR + 22
        self.drag((from_x, y), (to_x, y))

    def drag(self, start, end, during=lambda: None):
        """Moves the mouse from one place on the screen to another with the left button pressed. `during` is called
        before that goes up."""
        steps = [tuple(a + (b - a) * step // 10 for a, b in zip(start, end)) for step in range(1, 11)]
        if MAC:
            at = lambda place: f"{place[0]},{place[1]}"
            moves = [part for place in steps for part in (f"dm:{at(place)}", "w:30")]
            output("cliclick", f"m:{at(start)}", "w:300", f"dd:{at(start)}", "w:100", *moves)
            during()
            output("cliclick", f"du:{at(end)}")
        elif WINDOWS:
            self.move_mouse(*start)
            time.sleep(0.3)
            send_button("left", True)
            time.sleep(0.1)
            for place in steps:
                self.move_mouse(*place)
                time.sleep(0.03)
            during()
            send_button("left", False)
        else:
            moves = [part for x, y in steps for part in ("mousemove", str(x), str(y), "sleep", "0.03")]
            output("xdotool", "mousemove", *map(str, start), "sleep", "0.3", "mousedown", "1", "sleep", "0.1", *moves)
            during()
            output("xdotool", "mouseup", "1")

    def in_sidebar(self, place, rows=0):
        """The middle of the tab at this place in the sidebar, counted from zero and below that many rows of
        pinned tabs, folders and favorites. These have negative places."""
        left, top, *_ = self.bounds()
        # There is a line above the tabs that are not pinned.
        return left + 80, top + TITLE_BAR + 198 + 38 * (rows + place) - (32 if place < 0 else 0)

    def click_page(self, click=None):
        """Clicks what fills the top of the page. `click` can be another way to do that."""
        # The page may still have to paint.
        time.sleep(0.5)
        left, top, *_ = self.bounds()
        (click or self.click)(left + 200, top + TITLE_BAR + TOOLBAR + 150)

    def click_shield(self):
        left, top, width, _ = self.bounds()
        self.click(left + width - 91, top + TITLE_BAR + 61)

    def shield(self):
        """What screen readers say about the shield."""
        return self.script("""
            set found to entire contents of window 1
            repeat with element in found
              try
                set said to description of element
                if said starts with "Block ads on this site" then return said
              end try
            end repeat""")

    def speaker(self):
        """The place of the button that mutes the first tab."""
        left, top, *_ = self.bounds()
        return left + 6 + 181, top + TITLE_BAR + 22

    def sound(self):
        """The pixels of the button that mutes the first tab. Screen readers on macOS do not see it, as it is a
        part of the tab."""
        x, y = self.speaker()
        # Without the edge of the button, which shows the keyboard focus.
        pixels, depth = self.pixels(x - 8, y - 8, 16)
        # Nothing but the color of the tab.
        return b"" if pixels == pixels[:depth] * (len(pixels) // depth) else pixels

    def pixels(self, x, y, size):
        """The pixels of a square on the screen, and how many bytes each has."""
        if MAC:
            png, bmp = str(self.home / "pixels.png"), self.home / "pixels.bmp"
            output("screencapture", "-x", "-R", f"{x},{y},{size},{size}", png)
            output("sips", "-s", "format", "bmp", png, "--out", str(bmp))
            content = bmp.read_bytes()
            pixels, depth = content[int.from_bytes(content[10:14], "little"):], content[28] // 8
        elif WINDOWS:
            place = [round(number * self.scale()) for number in (x, y, size, size)]
            pixels, depth = pixels_of_screen(*place), 4
        else:
            command = ["import", "-window", "root", "-crop", f"{size}x{size}+{x}+{y}", "-depth", "8", "rgb:-"]
            pixels, depth = subprocess.run(command, capture_output=True, check=True).stdout, 3
        assert pixels, "there is no picture of the screen"
        return pixels, depth

    def color(self, x, y):
        """How much red, green and blue there is at a place on the screen."""
        pixels, _ = self.pixels(x, y, 1)
        red, green, blue = pixels[:3] if not MAC and not WINDOWS else pixels[2::-1]
        return red, green, blue

    def has_color(self, x, y, wanted):
        """Whether a place on the screen has this color, such as `ff0000`. Screens change colors a little."""
        return all(abs(is_ - to_be) < 60 for is_, to_be in zip(self.color(x, y), bytes.fromhex(wanted)))

    def screenshot(self, name):
        SHOTS.mkdir(parents=True, exist_ok=True)
        file = str(SHOTS / f"{name}.png")
        if WINDOWS:
            width, height = user32.GetSystemMetrics(0), user32.GetSystemMetrics(1)
            write_png(file, width, height, pixels_of_screen(0, 0, width, height))
            return
        program = "screencapture" if MAC else "import"
        if shutil.which(program):
            output(program, *(["-x", file] if MAC else ["-window", "root", file]))


def wait_title(text, seconds=15):
    wait_for(f"the page {text!r} did not appear", lambda: app.title().startswith(text), seconds)


def check(condition, message):
    if not condition:
        raise AssertionError(f"{message}; the title is {app.title()!r}; requests: {requests[-8:]}")


def check_no(host, text=""):
    # Something wrong may arrive late.
    time.sleep(0.5)
    check(not seen(host, text), f"the server got a request for {text or host!r}")


def open_tabs(*names):
    """Opens pages with these names in the only tabs."""
    app.start_anew()
    app.go(url("a", names[0]))
    wait_title(names[0])
    for name in names[1:]:
        app.press("new tab")
        wait_title("New tab")
        app.go(url("a", name))
        wait_title(name)


def saved(name):
    """What a file in the profile contains."""
    file = app.profile / name
    if not file.exists():
        return ""
    return read_shared(file) if WINDOWS else file.read_text()


def write_large_picture(file, width, height):
    """Writes a PNG file with random columns."""
    file.write_bytes(png_file(width, height, (b"\0" + os.urandom(width * 3)) * height))


def clear_history(period):
    """Clears a part of the history: 0 for the last hour, 1 for the last day and 2 for everything."""
    app.press("history")
    time.sleep(1)
    left, top, width, _ = app.bounds()
    # On macOS, the button is at the left of the second line. "Everything" is at the right of it, with "Last day"
    # to its left.
    margin, y = max(24, (width - 800) // 2), top + TITLE_BAR + TOOLBAR + 80
    if MAC:
        # The keyboard only goes to text fields there, until the first choice gets it.
        app.click(left + margin + 48, y)
    else:
        app.key("shift+Tab")
        time.sleep(0.2)
        app.key("space")
    time.sleep(0.5)
    app.screenshot("clear_history")
    if MAC and period:
        app.click(left + width - margin - 84 - 96 * (2 - period), y)
    else:
        for _ in range(period):
            app.key("Tab")
            time.sleep(0.2)
        app.script("key code 49") if MAC else app.key("space")
    time.sleep(0.5)
    app.press("history")


def widths_of(name):
    """How wide the page has been, from the first time that it told to the last."""
    told = [parse_qs(urlparse(request[2]).query) for request in requests if f"/width?of={name}&" in request[2]]
    return [int(query["is"][0]) for query in sorted(told, key=lambda query: float(query["at"][0]))]


def width_of(name):
    """How wide the page was when it told that last."""
    return (widths_of(name) or [0])[-1]


# `tests/app.py` makes sure that there is one.
app = App(sys.argv[1])
