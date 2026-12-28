# Copyright (C) 2026 PierrunoYT
# SPDX-License-Identifier: GPL-3.0-or-later
# Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

"""Tabs, what they play, captures, shortcuts and searches."""

from .driver import *


def check_tabs(*names):
    for key, name in zip(("first tab", "second tab", "last tab"), names, strict=True):
        app.press(key)
        wait_title(name)


def test_moves_tabs():
    open_tabs("red", "green", "blue")
    app.press("move left")
    time.sleep(0.5)
    check(app.title().startswith("blue"), "moving a tab switched to another one")
    check_tabs("red", "blue", "green")
    # There is no place after the last one.
    app.press("move right")
    app.drag_tab(0, 2)
    wait_title("red")
    check_tabs("blue", "green", "red")
    app.drag_tab(1, 0)
    wait_title("green")
    check_tabs("green", "blue", "red")
    app.stop()
    requests.clear()
    app.start()
    # Until the page loads, its title comes from the last time, and Alp may miss the keys.
    wait_for("the page did not load again", lambda: seen("a", "/red"))
    wait_title("red")
    app.focus()
    time.sleep(0.5)
    check_tabs("green", "blue", "red")


def test_duplicates_a_tab():
    open_tabs("red", "green")
    app.press("first tab")
    wait_title("red")
    requests.clear()
    app.press("duplicate")
    wait_for("the page did not load once more", lambda: seen("a", "/red"))
    wait_title("red")
    check_tabs("red", "red", "green")


def test_closes_tabs_with_the_menu():
    open_tabs("red", "green", "blue")
    app.press("second tab")
    wait_title("green")
    app.choose_in_tab_menu(1, "Close tabs to the right")
    check_tabs("red", "green", "green")
    app.press("reopen")
    wait_title("blue")
    # The active tab goes, too.
    app.choose_in_tab_menu(1, "Close other tabs")
    wait_title("green")
    check_tabs("green", "green", "green")
    app.press("reopen")
    wait_title("red")
    app.press("reopen")
    wait_title("blue")
    check_tabs("red", "green", "blue")


def test_ignores_the_menu_of_a_tab_that_is_gone():
    open_tabs("red", "green")
    app.go(url("a", "opener", link=url("a", "brief", close=5000), target="_blank"))
    wait_title("opener")
    app.click_page()
    wait_title("brief")
    app.choose_in_tab_menu(2, "Close other tabs", wait=5)
    wait_title("opener")
    check_tabs("red", "opener", "opener")


def test_pins_a_tab():
    open_tabs("red", "green", "blue")
    app.choose_in_tab_menu(1, "Pin tab")
    check_tabs("green", "red", "blue")
    # Nothing gets in front of it.
    app.press("move left")
    app.press("move left")
    time.sleep(0.5)
    check_tabs("green", "blue", "red")
    app.choose_in_tab_menu(1, "Close other tabs", pinned=1)
    check_tabs("green", "blue", "blue")
    app.press_control("restore tabs")
    wait_for("the setting was not saved", lambda: '"restore_tabs": false' in saved("settings.json"))
    app.stop()
    app.start()
    wait_title("New tab")
    app.press("first tab")
    wait_title("green")
    app.press("last tab")
    wait_title("New tab")
    app.choose_in_tab_menu(0, "Unpin tab", pinned=1)
    wait_for("the tab is still pinned", lambda: '"pinned"' not in saved("session.json"))
    app.start_anew()


def test_shows_the_icons_of_websites():
    app.start_anew()

    def shows(place, color):
        # Private windows open at another place.
        left, top, *_ = app.bounds()
        # Tabs are 220 wide as long as there is room, and begin with the icon.
        return lambda: app.has_color(left + 6 + 220 * place + 20, top + TITLE_BAR + 22, color)

    app.go(url("a", "red", icon="e00000"))
    wait_title("red")
    wait_for("the tab does not show the icon", shows(0, "e00000"))
    app.press("new tab")
    wait_title("New tab")
    app.go(url("b", "green", icon="00a000"))
    wait_title("green")
    wait_for("the other tab does not show its icon", shows(1, "00a000"))
    check(shows(0, "e00000")(), "the first tab lost its icon")
    # Another website has none.
    app.go(url("shop", "plain"))
    wait_title("plain")
    wait_for("the icon stayed for another website", lambda: not shows(1, "00a000")())
    app.press("back")
    wait_title("green")
    wait_for("the icon did not come back", shows(1, "00a000"))
    app.stop()
    requests.clear()
    app.start()
    wait_title("green")
    wait_for("the icon of a page that has not loaded is gone", shows(0, "e00000"))
    check(not seen("a", "/red"), "the page has loaded")
    # Only the site of an open tab keeps its icon.
    icons = lambda: sorted(file.name.split(".")[0] for file in (app.profile / "icons").glob("*.png"))
    app.go(url("a", "home"))
    wait_title("home")
    app.press("first tab")
    wait_title("red")
    check(icons() == ["site-a", "site-b"], f"there are other icons: {icons()}")
    clear_history(2)
    wait_for("the icon stayed after clearing the history", lambda: icons() == ["site-a"])
    app.stop()
    app.start("--private", url("b", "secret", icon="0000e0"))
    wait_title("secret")
    wait_for("the private window does not show the icon", lambda: any(shows(place, "0000e0")() for place in (0, 1)))
    app.stop()
    check(icons() == ["site-a"], f"the private window has saved an icon: {icons()}")
    requests.clear()
    app.start()
    # Until the page loads, its title comes from the last time, and Alp may miss the keys.
    wait_for("the page did not load again", lambda: seen("a", "/red"))
    wait_title("red")
    app.focus()
    time.sleep(0.5)
    # A favorite shows the icon in place of a letter.
    app.press("sidebar")
    app.open_with_command_bar("add tab to fav", suggestion=True)
    left, top, *_ = app.bounds()
    # It fills the first line of the sidebar, which is 250 wide.
    wait_for("the favorite does not show the icon",
             lambda: app.has_color(left + 125, top + TITLE_BAR + 166, "e00000"))
    app.screenshot("favorite")
    app.start_anew()


def test_colors_the_toolbar_like_the_website():
    app.start_anew()

    def is_bar(color, below=41):
        # Above the address, at the left edge.
        left, top, *_ = app.bounds()
        return lambda: app.has_color(left + 3, top + TITLE_BAR + below, color)

    app.go(url("a", "purple", theme="rebeccapurple"))
    wait_title("purple")
    time.sleep(1)
    check(not is_bar("663399")(), "the toolbar has the color without being asked")
    app.stop()
    (app.profile / "settings.json").write_text(json.dumps({"color_toolbar": True}))
    app.start()
    wait_title("purple")
    wait_for("the toolbar has another color", is_bar("663399"))
    app.screenshot("dark_toolbar")
    app.go(url("b", "yellow", theme="hsl(51 100% 50%)"))
    wait_title("yellow")
    wait_for("the toolbar kept the color of the other website", is_bar("ffd900"))
    app.screenshot("light_toolbar")
    # This is no color.
    app.go(url("shop", "plain", theme="url(x)"))
    wait_title("plain")
    wait_for("the toolbar kept its color", lambda: not is_bar("ffd900")())
    app.press("back")
    wait_title("yellow")
    wait_for("the color did not come back", is_bar("ffd900"))
    app.press("sidebar")
    wait_for("the sidebar has another color", is_bar("ffd900", 400))
    app.screenshot("light_sidebar")
    app.open_with_command_bar("stop coloring", suggestion=True)
    wait_for("the sidebar kept the color", lambda: not is_bar("ffd900", 400)())
    app.open_with_command_bar("color the toolbar", suggestion=True)
    wait_for("the sidebar did not take the color again", is_bar("ffd900", 400))
    app.stop()
    app.start("--private", url("b", "secret", theme="#ffd900"))
    wait_title("secret")
    time.sleep(1)
    check(not is_bar("ffd900", 400)(), "a private window looks like a website")
    app.start_anew()


def test_mutes_a_tab():
    app.start_anew()
    app.go(url("a", "song", tone=1))
    wait_title("song")
    app.click_page()
    wait_title("playing")
    wait_for("the tab does not show that it plays sound", app.sound)
    # The first picture may show a button that is not complete.
    time.sleep(0.5)
    playing = app.sound()
    app.press("mute")
    wait_for("the tab does not show that it is muted", lambda: app.sound() not in (b"", playing))
    # The button also works while another tab is active, and does not switch to its own.
    app.press("new tab")
    wait_title("New tab")
    app.click(*app.speaker())
    time.sleep(1)
    check(app.title().startswith("New tab"), "the button switched to its tab")
    # Also moves the mouse away from the button, which looks different below it.
    x, y = app.speaker()
    app.click(x - 100, y)
    wait_title("playing")
    wait_for("the button did not unmute the tab", lambda: app.sound() == playing)
    app.click_page()
    wait_title("silent")
    wait_for("the button stayed after the sound", lambda: not app.sound())


def test_shows_which_tab_uses_the_camera():
    if WINDOWS:
        # WebView2 does not tell.
        return
    # WebKit only pretends to have a camera if the program asks for that, which this library does.
    source, library = app.home / ("camera.m" if MAC else "camera.c"), app.home / "camera.so"
    if MAC:
        source.write_text("""
            #import <WebKit/WebKit.h>
            #import <objc/runtime.h>
            @interface WKPreferences (Camera)
            - (void)_setMockCaptureDevicesEnabled:(BOOL)enabled;
            @end
            @implementation WKWebView (Camera)
            + (void)load {
              method_exchangeImplementations(class_getInstanceMethod(self, @selector(initWithFrame:configuration:)),
                class_getInstanceMethod(self, @selector(cameraWithFrame:configuration:)));
            }
            - (instancetype)cameraWithFrame:(CGRect)frame configuration:(WKWebViewConfiguration *)configuration {
              [configuration.preferences _setMockCaptureDevicesEnabled:YES];
              return [self cameraWithFrame:frame configuration:configuration];
            }
            @end
        """)
        options = ["-dynamiclib", "-framework", "WebKit", "-framework", "Foundation"]
        app.variables["DYLD_INSERT_LIBRARIES"] = str(library)
    else:
        source.write_text("""
            #define _GNU_SOURCE
            #include <dlfcn.h>
            void webkit_settings_set_enable_mock_capture_devices(void *settings, int enabled);
            void webkit_settings_set_enable_webaudio(void *settings, int enabled) {
              ((void (*)(void *, int)) dlsym(RTLD_NEXT, "webkit_settings_set_enable_webaudio"))(settings, enabled);
              webkit_settings_set_enable_mock_capture_devices(settings, 1);
            }
        """)
        options = ["-shared", "-fPIC", "-ldl"]
        app.variables["LD_PRELOAD"] = str(library)
    subprocess.run(["cc", source, "-o", library, *options], check=True)
    try:
        app.start_anew()
        # Only sites with encryption and this computer may ask.
        app.go(f"{LOCAL}/call?record=1")
        wait_title("call")
        window = app.window() if not MAC else None
        app.click_page()
        if MAC:
            time.sleep(2)
            app.screenshot("asks_for_the_camera")
            # In the middle of the window, on the right of the button that does not allow it.
            left, top, width, height = app.bounds()
            app.click(left + width // 2 + 59, top + height // 2 + 26)
        else:
            windows = lambda: set(output("xdotool", "search", "--onlyvisible", "--class", "alp").split()) - {window}
            dialog = wait_for("Alp did not ask", windows).pop()
            app.screenshot("asks_for_the_camera")
            output("xdotool", "windowfocus", "--sync", dialog)
            # The first button blocks.
            for key in ("Tab", "space"):
                time.sleep(0.5)
                app.key(key)
            app.focus()
        wait_title("recording")
        wait_for("the tab does not show that it uses the camera", app.sound)
        app.screenshot("camera_sign")
        app.press("new tab")
        wait_title("New tab")
        check(app.sound(), "the sign is gone in another tab")
        app.click(*app.speaker())
        time.sleep(1)
        check(app.title().startswith("New tab"), "the sign switched to its tab")
        app.press("first tab")
        wait_title("paused")
        app.click(*app.speaker())
        wait_title("recording")
        app.click_page()
        wait_title("over")
        wait_for("the sign stayed after the call", lambda: not app.sound())
    finally:
        app.variables.clear()
    app.start_anew()


def test_captures_pages():
    # On Windows, this folder may have pictures of the user.
    folder = app.downloads / "Alp captures"
    app.start_anew()
    app.press("sidebar")
    app.go(url("a", "shown"))
    wait_title("shown")

    def capture(what):
        """The content of the next picture."""
        before = set(folder.glob("*"))
        app.press("new tab")
        time.sleep(1)
        app.enter(f"capture {what}", suggestion=True)
        if what == "an area":
            time.sleep(1.5)
            left, top, *_ = app.bounds()
            app.drag((left + 400, top + TITLE_BAR + 100), (left + 600, top + TITLE_BAR + 200))
        [file] = wait_for(f"there is no picture of {what}", lambda: set(folder.glob("*")) - before)
        # The file may not be complete yet.
        time.sleep(0.5)
        content = file.read_bytes()
        file.unlink()
        return content

    def size(picture):
        check(picture.startswith(b"\x89PNG"), "this is no picture")
        return int.from_bytes(picture[16:20], "big"), int.from_bytes(picture[20:24], "big")

    (width, height), (part_width, part_height) = size(capture("what is visible")), size(capture("an area"))
    check(width > part_width and height > part_height, f"{part_width}x{part_height} of {width}x{height}")
    # High-resolution screens have more pixels, so only the shape is known.
    check(abs(part_width / part_height - 2) < 0.1, f"the area has {part_width}x{part_height}")
    whole = capture("the whole page")
    check(whole.startswith(b"%PDF") if MAC else size(whole)[0] >= width - 40, "this is not the whole page")
    app.start_anew()


def test_hides_what_the_user_chooses():
    app.start_anew()
    app.press("sidebar")
    app.go(url("a", "chosen", link=url("a", "other"), forge=1))
    wait_title("chosen")
    app.press("new tab")
    time.sleep(1)
    app.enter("hide an element", suggestion=True)
    time.sleep(1.5)
    left, top, *_ = app.bounds()
    app.click(left + 500, top + TITLE_BAR + 100)
    time.sleep(0.5)
    app.screenshot("picker")
    # The button that hides it has the keyboard.
    app.script("key code 36") if MAC else app.key("Return")
    rules = lambda: json.loads(saved("adblock.json") or "{}").get("rules")
    wait_for("the rule was not saved", rules)
    check(rules() == f"a.{DOMAIN}##body > a\n", f"the rules are {rules()!r}")
    app.start_anew()


def test_controls_what_another_tab_plays():
    app.start_anew()
    app.press("sidebar")
    app.go(url("a", "song", audio=1))
    wait_title("song")
    left, top, _, height = app.bounds()
    # The page is next to the sidebar.
    time.sleep(0.5)
    app.click(left + 500, top + TITLE_BAR + 100)
    count = lambda state: len(seen("a", f"/audio?is={state}"))
    try:
        wait_for("the page does not play", lambda: count("playing") == 1)
    except AssertionError as error:
        raise AssertionError(f"{error}; it told {[request[2] for request in seen('a', '/audio')]}") from None
    app.open_with_command_bar(url("b", "other"))
    wait_title("other")
    # The player comes with the sound.
    time.sleep(3)
    app.screenshot("player")
    pause = (left + 66, top + height - 68)
    app.click(*pause)
    wait_for("the player did not pause", lambda: count("paused") == 1)
    time.sleep(1)
    check(app.title().startswith("other"), "the player switched to its tab")
    app.click(*pause)
    wait_for("the player did not go on", lambda: count("playing") == 2)
    app.start_anew()


def test_lets_unused_tabs_sleep():
    app.start_anew()
    app.stop()
    # Tabs sleep as soon as Alp looks at them, which is once a minute.
    (app.profile / "settings.json").write_text('{"sleep_after": 0, "check_version": false}')
    app.start()
    wait_title("home")
    app.focus()
    time.sleep(1)
    app.go(url("a", "before"))
    wait_title("before")
    # Nobody has used the frame of this one.
    frame = url("b", "frame")
    app.go(url("a", "sleeper", tick=1, frame=frame))
    wait_title("sleeper")
    app.press("mute")
    popup = url("b", "popup", talk=1, tick=1)
    with_input = {"typed": {"draft": 1}, "hidden": {"draft": "hidden"}, "searched": {"draft": "search"},
                  "emptied": {"draft": "emptied"}, "chosen": {"draft": "chosen"}, "framed": {"frame": frame}}
    for name, query in (*with_input.items(), ("opener", {"popup": popup}), ("active", {})):
        app.press("new tab")
        wait_title("New tab")
        app.go(url("a", name, tick=1, **query))
        wait_title(name)
        if name in ("opener", "searched", "framed"):
            app.click_page()
        if name == "opener":
            wait_title("popup")
        if name == "searched":
            time.sleep(0.5)
            app.script('keystroke "ferret"') if MAC else app.type("ferret")
            wait_title("ferret")
        if name == "framed":
            # The user goes back to the page around the frame.
            time.sleep(0.5)
            app.click_page(lambda x, y: app.click(x, y + 250))

    ages = lambda name: [float(path.split("?")[1]) for _, _, path, page, _ in requests
                         if path.startswith("/tick") and f"/{name}?" in page]

    # By then, Alp has looked at them.
    time.sleep(70)
    app.screenshot("sleeping")
    before = {name: len(ages(name)) for name in ("sleeper", *with_input, "opener", "popup")}
    # WebView2 lets the timers of pages out of sight run only once a minute.
    time.sleep(65)
    ticks = {name: len(ages(name)) - count for name, count in before.items()}
    check(ticks["sleeper"] == 0, "the unused tab does not sleep")
    for name in with_input:
        check(ticks[name] > 0, f"the tab {name!r} sleeps although it has input of the user")
    check(ticks["opener"] > 0 and ticks["popup"] > 0, "a popup or its opener sleeps, although they need each other")
    # On Windows, the window is too narrow for tabs of the usual width, and sleeping tabs keep their pages anyway.
    if not WINDOWS:
        # Its button does not wake it up. The mouse stays there, as the tab looks different below it.
        app.rest_on(*app.speaker())
        time.sleep(0.5)
        muted = app.sound()
        app.click(*app.speaker())
        wait_for("the button did not unmute the tab that sleeps", lambda: app.sound() != muted)
        time.sleep(1)
        check(len(ages("sleeper")) == before["sleeper"], "the button has woken the tab up")
    app.press("first tab")
    wait_title("sleeper")
    wait_for("the tab does not wake up", lambda: len(ages("sleeper")) > before["sleeper"])
    # WebKit cannot stop a page, so it loads again, maybe from the cache. The page tells how old it is in milliseconds.
    age = ages("sleeper")[-1]
    check((age > 60_000) == WINDOWS, f"the page is {age / 1000:.0f} seconds old")
    app.press("back")
    wait_title("before")
    app.press("forward")
    wait_title("sleeper")
    app.start_anew()


def test_switches_to_an_open_tab():
    open_tabs("red", "green", "blue")
    app.go("green", suggestion=True)
    wait_title("green")
    check_tabs("red", "green", "blue")
    # A new tab goes when the user leaves it like this.
    app.press("new tab")
    wait_title("New tab")
    app.go("red", suggestion=True)
    wait_title("red")
    check_tabs("red", "green", "blue")
    pages = [request[2] for request in seen("a") if request[2] in ("/home", "/red", "/green", "/blue")]
    check(sorted(pages) == ["/blue", "/green", "/home", "/red"], f"a page was loaded again: {pages}")


def test_uses_own_shortcuts():
    app.start_anew()
    app.stop()
    own = {"newTab": "Cmd+E" if MAC else "Ctrl+E"}
    (app.profile / "shortcuts.json").write_text(json.dumps(own))
    app.start()
    wait_title("home")
    app.press("own")
    wait_title("New tab")
    app.press("first tab")
    wait_title("home")
    # The usual one does nothing now.
    app.press("new tab")
    time.sleep(1)
    check(app.title().startswith("home"), "the usual shortcut still works")
    (app.profile / "shortcuts.json").unlink()
    app.start_anew()


def test_searches_on_a_site():
    app.stop()
    requests.clear()
    (app.profile / "searches.json").write_text(json.dumps({"Docs": url("a", "find") + "?text=%s"}))
    app.start(url("a", "home"))
    wait_title("home")
    app.go("@docs red ferrets")
    wait_title("find")
    check(seen("a", "/find?text=red%20ferrets"), "the text did not arrive")
    # The first letters and Tab do the same, in the address bar and in the command bar.
    for number, open_field in enumerate(("address", "sidebar")):
        requests.clear()
        app.press(open_field)
        if open_field == "sidebar":
            time.sleep(0.5)
            app.press("new tab")
        time.sleep(1)
        app.script('keystroke "doc"') if MAC else app.type("doc")
        time.sleep(1)
        app.script("key code 48") if MAC else app.key("Tab")
        time.sleep(0.5)
        app.enter(f"blue{number}")
        wait_for(f"Tab did not choose the search ({open_field})", lambda: seen("a", f"/find?text=blue{number}"))
    (app.profile / "searches.json").unlink()
    app.start_anew()


def test_calculates():
    app.start_anew()
    # In the address bar, and in the command bar.
    for sum, result, number in (("12*3.5", "42", 1), ("20% of 50", "10", 2)):
        if number == 1:
            app.go(sum)
        else:
            app.press("sidebar")
            time.sleep(0.5)
            app.open_with_command_bar(sum)
        time.sleep(1)
        app.screenshot(f"calculates{number}")
        check(app.title().startswith("home"), "the sum was searched")
        app.press("address")
        time.sleep(0.5)
        app.script(f'keystroke "{url("a", "result")}?is="') if MAC else app.type(url("a", "result") + "?is=")
        time.sleep(0.3)
        app.press("paste")
        time.sleep(0.3)
        app.script("key code 36") if MAC else app.key("Return")
        wait_title("result")
        check(seen("a", f"/result?is={result}"), "the result was not copied")
        app.go(url("a", "home"))
        wait_title("home")
    # These could be anything, so they are searched. The arrow key leads to a search for a sum, too.
    for text, query, suggestion in (("24/7", "24%2F7", False), ("120/80", "120%2F80", False),
                                    ("8.5x11", "8.5x11", False), ("12+30", "12%2B30", True)):
        app.go(text, suggestion)
        # Alp saves the address before the site answers.
        wait_for(f"{text} was not searched",
                 lambda: f"https://duckduckgo.com/?q={query}" in saved("session.json"))
    app.start_anew()


def test_searches_with_the_chosen_engine():
    app.start_anew()
    app.press("settings")
    time.sleep(1)
    # The chosen engine has the keyboard. This chooses the next one.
    app.arrow_down()
    wait_for("the search engine was not saved", lambda: '"bing"' in saved("settings.json"))
    app.go("ferret")
    # Alp saves the address before the site answers.
    wait_for("the search went elsewhere", lambda: "https://www.bing.com/search?q=ferret" in saved("session.json"))
