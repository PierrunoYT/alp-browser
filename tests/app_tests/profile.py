# Copyright (C) 2026 PierrunoYT
# SPDX-License-Identifier: GPL-3.0-or-later
# Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

"""What Alp and websites keep: private windows, tabs, bookmarks, the history and sizes."""

from .driver import *
from .helpers import notes, type_text


def check_kept(name, before):
    """Checks that the site had what the page `before` kept when the page `name` opened, or nothing."""
    stored = wait_for(f"the page {name!r} did not tell what it had kept",
                      lambda: seen("a", f"/stored?by={name}&"))
    cookie = seen("a", f"/{name}?")[0][4]
    check(stored[0][2] == f"/stored?by={name}&had={before or 'undefined'}", f"the site had {stored[0][2]!r}")
    check(cookie == (f"kept={before}" if before else ""), f"the site had the cookie {cookie!r}")
    requests.clear()


def visit_site_that_keeps(name, before):
    """Opens a page that keeps a cookie and other data, and checks what the site still had."""
    app.go(url("a", name, keep=1))
    wait_title(name)
    check_kept(name, before)


def test_forgets_private_windows():
    app.start_anew()
    # On macOS, the site may still have something from another run of this test.
    app.go(url("a", "public", keep=1))
    wait_for("the page did not tell what it had kept", lambda: seen("a", "/stored?by=public&"))
    wait_title("public")
    requests.clear()
    # WebKit saves what a page keeps a moment later.
    time.sleep(1)
    app.stop()
    app.start("--private", url("a", "hidden"))
    wait_title("hidden")
    check(app.title().endswith(" - Private - Alp"), "the window does not look private")
    visit_site_that_keeps("secret", None)
    # The tabs of the window share what sites keep.
    app.press("new tab")
    wait_title("New tab - Private")
    visit_site_that_keeps("private", "secret")
    app.press("close tab")
    wait_title("secret")
    app.press("close tab")
    wait_for("closing the last tab did not end Alp", lambda: app.process.poll() is not None)
    app.start()
    wait_title("public")
    # The page from the last time has opened once more.
    check_kept("public", "public")
    visit_site_that_keeps("again", "public")
    app.stop()
    # Without a page, the toolbar might not be ready for the keys yet.
    app.start("--private", url("a", "hidden"))
    wait_title("hidden")
    visit_site_that_keeps("later", None)
    # Two private windows know nothing of each other.
    other = subprocess.Popen([app.binary, "--private", url("a", "other", keep=1)], env=app.environment())
    try:
        check_kept("other", None)
    finally:
        close_window(other.pid) if WINDOWS else other.terminate()
        other.wait(20)
    app.stop()
    names = [url("a", name) for name in ("public", "again", "hidden", "secret", "private", "later", "other")]
    known = [name for name in names if name in saved("history.jsonl") + saved("session.json")]
    check(known == names[:2], f"Alp remembers {known}")
    app.start()


def test_deletes_what_sites_keep():
    app.start_anew()
    # On macOS, the site may still have something from another test.
    app.go(url("a", "first", keep=1))
    wait_for("the page did not tell what it had kept", lambda: seen("a", "/stored?by=first&"))
    wait_title("first")
    requests.clear()
    # The button asks before it does anything.
    app.press_control("delete site data")
    visit_site_that_keeps("second", "first")
    app.press_control("delete site data", times=2)
    time.sleep(2)
    visit_site_that_keeps("third", None)


def test_welcomes_new_users():
    app.start_anew()
    app.stop()
    due = lambda: json.loads(saved("settings.json") or "{}").get("welcome")
    for file in ("settings.json", "session.json"):
        (app.profile / file).unlink()
    # A link of another program goes first.
    app.start(url("a", "home"))
    wait_title("home")
    check(due(), "Alp forgets the welcome")
    in_sidebar = lambda: json.loads(saved("settings.json"))["sidebar"]
    check(in_sidebar(), "a new profile does not start with the sidebar")
    # The user may close Alp before the end.
    for _ in range(2):
        app.stop()
        app.start()
        time.sleep(3)
        app.screenshot("welcome")
        check(due(), "Alp forgets the welcome")
    enter = lambda: app.script("key code 36") if MAC else app.key("Return")
    left, top, width, height = app.bounds()
    middle, page = left + width // 2, top + TITLE_BAR
    # There is no other browser in this folder, so the place of the tabs is next.
    enter()
    time.sleep(1)
    app.screenshot("welcome_tabs")
    for side, chosen in ((-150, False), (150, True)):
        app.click(middle + side, page + (height - TITLE_BAR) * 4 // 10 + 20)
        wait_for("the place of the tabs was not chosen", lambda: in_sidebar() == chosen)
    for _ in range(3):
        check(due(), "the welcome has ended too early")
        app.click(middle + 250, page + (height - TITLE_BAR) * 8 // 10 - 36)
        time.sleep(1)
        app.screenshot("welcome_later")
    wait_for("the welcome did not end", lambda: not due())
    # The address bar has the keyboard now.
    app.enter(url("a", "home"))
    wait_title("home")
    app.start_anew()


def test_keeps_a_note_that_cannot_be_saved():
    app.start_anew()
    app.stop()
    (app.profile / "shortcuts.json").write_text(json.dumps({"newNote": "Cmd+E" if MAC else "Ctrl+E"}))
    app.start()
    wait_title("home")
    app.focus()
    time.sleep(1)
    app.press("own")
    wait_for("there is no new note", notes)
    time.sleep(1)
    [file] = (app.profile / "notes").glob("*.json")
    # Alp cannot write a new version of the file as long as this is there.
    obstacle = file.with_name(f"{file.name}.new")
    obstacle.mkdir()
    type_text("Ferrets")
    time.sleep(1.5)
    app.screenshot("note_not_saved")
    check("Ferrets" not in notes(), "the note was saved after all")
    # The user goes on elsewhere, and then closes the last tab.
    app.press("history")
    time.sleep(1)
    for _ in range(2):
        app.press("close tab")
        time.sleep(3)
        check(app.process.poll() is None, "Alp has closed without saving the note")
        app.screenshot("note_keeps_alp_open")
    obstacle.rmdir()
    app.press("close tab")
    wait_for("Alp is still running", lambda: app.process.poll() is not None)
    check(list(notes()) == ["Ferrets"], f"the text is lost: {list(notes())}")
    app.start_anew()


def test_ends_the_welcome_with_the_keyboard():
    app.start_anew()
    is_due = lambda: json.loads(saved("settings.json")).get("welcome")
    for action in ("new tab", "address", "Escape", "history"):
        app.stop()
        (app.profile / "session.json").write_text('{"tabs": [], "active": 0}')
        (app.profile / "settings.json").write_text('{"welcome": true}')
        app.start()
        # A busy computer needs a while until the welcome is there.
        time.sleep(6)
        check(is_due(), "Alp forgets the welcome")
        if action == "Escape":
            # Nothing there takes the keyboard.
            left, top, _, height = app.bounds()
            app.click(left + 12, top + TITLE_BAR + (height - TITLE_BAR) // 2)
            time.sleep(0.5)
            app.script("key code 53") if MAC else app.key("Escape")
        else:
            app.press(action)
        wait_for(f"the welcome comes back after {action!r}", lambda: not is_due())
        if action == "history":
            app.press("address")
        time.sleep(1)
        # The address bar has the keyboard.
        app.enter(url("a", "home"))
        wait_title("home")
    app.start_anew()


def test_starts_without_the_last_tabs():
    open_tabs("red", "green")
    app.press_control("restore tabs")
    wait_for("the setting was not saved", lambda: '"restore_tabs": false' in saved("settings.json"))
    app.stop()
    app.start()
    wait_title("New tab")
    app.press("first tab")
    time.sleep(0.5)
    check(app.title().startswith("New tab"), "a tab of the last time came back")
    app.start_anew()


def test_opens_the_window_where_it_was():
    app.start_anew()
    app.place(90, 70, 900, 620)
    wait_for("the window did not move", lambda: app.bounds() == [90, 70, 900, 620])
    wait_for("the place was not saved", lambda: "[900.0,620.0]" in saved("window.json") or MAC)
    time.sleep(1.5)
    app.stop()
    app.start()
    wait_title("home")
    wait_for("the window is somewhere else", lambda: app.bounds() == [90, 70, 900, 620])
    app.start_anew()


def test_survives_crashed_pages():
    if MAC:
        # The processes of WebKit do not belong to Alp there.
        return
    app.go(url("a", "fragile"))
    wait_title("fragile")
    processes = wait_for("there are no processes of pages", app.processes_of_pages)
    for process in processes:
        # On Windows, every signal ends the process at once.
        os.kill(process, signal.SIGTERM if WINDOWS else signal.SIGKILL)
    if WINDOWS:
        # WebView2 shows its own error, and the title stays. Only the toolbar gets a new process by itself.
        wait_for("the toolbar did not come back", lambda: set(app.processes_of_pages()) - set(processes))
        requests.clear()
    else:
        wait_title(f"a.{DOMAIN}")
    time.sleep(1)
    check(f'"a.{DOMAIN}"' not in saved("history.jsonl"), "the history has the title of the error")
    # WebView2 does not answer when it should skip the cache for a crashed page.
    app.press("reload without cache")
    if WINDOWS:
        wait_for("the page did not load again", lambda: seen("a", "/fragile"))
    wait_title("fragile")
    # The toolbar was gone, too.
    time.sleep(1)
    app.go(url("a", "after"))
    wait_title("after")


def test_opens_links_of_other_programs_in_a_tab():
    open_tabs("red", "green")
    link = url("a", "linked")
    if MAC:
        command = ["open", "-a", str(Path(app.binary).parent.parent.parent), link]
    else:
        command = [app.binary, link]
    process = subprocess.run(command, env=app.environment(), timeout=30)
    check(process.returncode == 0, "the second Alp failed")
    wait_title("linked")
    app.press("first tab")
    wait_title("red")
    app.press("last tab")
    wait_title("linked")


def test_renames_a_bookmark():
    app.start_anew()
    app.go(url("a", "dull"))
    wait_title("dull")
    app.press("bookmark")
    wait_for("the bookmark was not saved", lambda: '"dull probe' in saved("bookmarks.json"))
    app.press("bookmarks")
    time.sleep(1)
    left, top, width, _ = app.bounds()
    # The button is next to the one that removes the first bookmark.
    right = left + width - max(24, (width - 800) // 2)
    # The search field is in a second line, below the names of the lists.
    app.click(right - 48, top + TITLE_BAR + 214)
    time.sleep(0.5)
    app.script('keystroke "Great"') if MAC else app.type("Great")
    time.sleep(0.3)
    app.screenshot("rename")
    app.script("key code 36") if MAC else app.key("Return")
    wait_for("the bookmark has its old title", lambda: '"title": "Great"' in saved("bookmarks.json"))
    app.press("bookmarks")


def test_shares_with_other_computers():
    folder = app.home / "shared"
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir()

    def start_as(device):
        """Starts Alp like on another computer that shares through the same folder."""
        app.start_anew()
        app.stop()
        sync = {"folder": str(folder), "password": "ferret 123", "device": device, "records": {}, "behind": {}}
        (app.profile / "sync.json").write_text(json.dumps(sync))
        app.start()
        wait_title("home")
        # The title is there before the page is.
        app.focus()
        time.sleep(1)

    bookmarks = lambda: [bookmark["url"] for bookmark in json.loads(saved("bookmarks.json") or "[]")]
    session = lambda: json.loads(saved("session.json"))
    trips = lambda: [space for space in session()["spaces"] if space["name"] == "Trip"]
    pinned = lambda: [tab["home"] for tab in session()["tabs"] if tab.get("pinned")]
    records = lambda: json.loads(saved("sync.json"))["records"]
    page, map_ = url("a", "shared"), url("b", "map")

    start_as("one")
    app.go(page)
    wait_title("shared")
    # Closes before the next exchange.
    app.press("bookmark")
    wait_for("the bookmark was not saved", lambda: bookmarks() == [page])
    app.press("close tab")
    wait_for("closing the last tab did not end Alp", lambda: app.process.poll() is not None)

    start_as("two")
    wait_for("the bookmark did not come from the other computer", lambda: bookmarks() == [page], 30)
    app.stop()
    changed = session()
    changed["spaces"].append({"id": 5, "name": "Trip"})
    changed["next_space"] = 6
    changed["tabs"].append({"url": map_, "title": "map", "pinned": True, "home": map_, "space": 5})
    (app.profile / "session.json").write_text(json.dumps(changed))
    before = (folder / "two.alp-sync").stat().st_mtime_ns
    app.start()
    wait_for("the space was not shared", lambda: any(name.startswith("tab ") for name in records()))
    wait_for("the file of the computer is old", lambda: (folder / "two.alp-sync").stat().st_mtime_ns != before)
    [trip] = trips()

    start_as("three")
    wait_for("the space did not come from the other computer", trips, 30)
    [space] = trips()
    check(space["key"] == trip["key"] and space["id"] != 5, f"the space is {space}")
    wait_for("the pinned tab did not come along", lambda: pinned() == [map_])
    app.stop()
    # Damaged files delete nothing.
    for name in ("bookmarks.json", "session.json"):
        (app.profile / name).write_text("{")
    app.start()
    wait_for("the bookmark is lost", lambda: saved("bookmarks.json") != "{" and bookmarks() == [page], 30)
    wait_for("the space is lost", lambda: saved("session.json") != "{" and trips() and pinned() == [map_])
    check(trips()[0]["key"] == trip["key"], "this is another space")
    check(all(record["value"] for name, record in records().items() if map_ in name or page in name),
          "Alp tells the other computers to delete something")
    app.stop()
    # The user has deleted the last one, such as in another window.
    (app.profile / "bookmarks.json").write_text("[]")
    app.start()
    wait_for("the bookmark is not deleted for the others", lambda: records()[f"bookmark {page}"]["value"] is None, 30)
    check(bookmarks() == [], "the bookmark is back")
    app.start_anew()


def test_takes_over_pinned_tabs_of_other_computers():
    folder = app.home / "shared-pins"
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir()
    app.start_anew()
    app.stop()
    session = lambda: json.loads(saved("session.json"))
    records = lambda: json.loads(saved("sync.json"))["records"]
    fresh = saved("session.json")
    # The files of each computer.
    computers = {name: {"session.json": fresh, "sync.json": json.dumps(
        {"folder": str(folder), "password": "ferret 123", "device": name, "records": {}, "behind": {}})}
        for name in ("one", "two")}

    def use(computer, change=None):
        """Starts Alp like on that computer, after a change to its tabs, and waits until the others can know it."""
        files = computers[computer]
        if change:
            state = json.loads(files["session.json"])
            change(state)
            files["session.json"] = json.dumps(state)
        for name, content in files.items():
            (app.profile / name).write_text(content, encoding="utf-8")
        file = folder / f"{computer}.alp-sync"
        told = lambda: file.stat().st_mtime_ns if file.exists() else 0
        before = told()
        app.start()
        wait_for("the computer tells the others nothing", lambda: told() != before, 30)

    def leave(computer):
        app.stop()
        computers[computer] = {name: saved(name) for name in ("session.json", "sync.json")}

    map_ = url("b", "map")
    pinned = lambda: [tab["home"] for tab in session()["tabs"] if tab.get("pinned")]
    folders = lambda: sorted(folder["name"] for folder in session()["folders"])
    known = lambda text: next((record for name, record in records().items() if text in name), {"value": "unknown"})

    def pin_twice(state):
        state["folders"] = [{"id": number, "space": 0, "name": name, "open": True}
                            for number, name in enumerate(("Work", "Twice", "Empty"), 1)]
        state["tabs"] += [{"url": map_, "title": "map", "pinned": True, "home": map_, "space": 0, "folder": number}
                          for number in (1, 2)]

    def rename(state):
        state["folders"][0]["name"] = "Projects"

    def unpin(state):
        state["tabs"] = [tab for tab in state["tabs"] if not tab.get("pinned")]
        state["folders"] = []

    use("one", pin_twice)
    leave("one")
    use("two")
    wait_for("the pinned tab did not come", lambda: pinned() == [map_] and folders() == ["Work"], 30)
    leave("two")
    use("two", rename)
    leave("two")
    use("one")
    wait_for("the folder has its old name", lambda: folders() == ["Empty", "Projects", "Twice"], 30)
    check(pinned() == [map_, map_], f"the pinned tabs are {pinned()}")
    leave("one")
    use("two", unpin)
    leave("two")
    use("one")
    wait_for("the tab is still pinned", lambda: pinned() == [] and folders() == ["Empty"], 30)
    wait_for("the change was not saved", lambda: known(map_)["value"] is None)
    leave("one")
    # What is there now would be news for the others.
    use("one")
    check(known(map_)["value"] is None, "the pinned tab comes back")
    leave("one")

    # This one knows a pinned tab of a space that it has not heard of.
    trip = url("b", "trip")

    def add_space(state):
        state["spaces"].append({"id": 5, "name": "Trip"})
        state["next_space"] = 6
        state["tabs"].append({"url": trip, "title": "trip", "pinned": True, "home": trip, "space": 5})

    use("one", add_space)
    [name] = [name for name in records() if trip in name]
    record = records()[name]
    leave("one")
    sync = json.loads(computers["two"]["sync.json"])
    sync["records"][name], sync["behind"][name] = record, None
    computers["two"]["sync.json"] = json.dumps(sync)
    use("two")
    wait_for("the space did not come", lambda: "Trip" in [space["name"] for space in session()["spaces"]], 30)
    wait_for("the space has no pinned tab", lambda: pinned() == [trip])
    app.start_anew()


def test_shows_a_bookmarks_bar():
    app.start_anew()

    def click_first_bookmark():
        left, top, *_ = app.bounds()
        app.click(left + 40, top + TITLE_BAR + TOOLBAR + 15)

    app.go(url("a", "kept"))
    wait_title("kept")
    app.press("bookmark")
    wait_for("the bookmark was not saved", lambda: '"kept probe' in saved("bookmarks.json"))
    app.press("bookmarks bar")
    wait_for("the setting was not saved", lambda: '"bookmarks_bar": true' in saved("settings.json"))
    app.go(url("a", "links", link=url("a", "target")))
    wait_title("links")
    app.screenshot("bookmarks_bar")
    # The page is below the bar. Its link begins at once.
    left, top, *_ = app.bounds()
    app.click(left + 200, top + TITLE_BAR + TOOLBAR + 34 + 8)
    wait_title("target")
    click_first_bookmark()
    wait_title("kept")
    app.go(url("a", "other"))
    wait_title("other")
    # The bar stays where it is while there are suggestions.
    app.press("address")
    time.sleep(0.5)
    app.script(f'keystroke "a.{DOMAIN}"') if MAC else app.type(f"a.{DOMAIN}")
    time.sleep(1)
    app.screenshot("bookmarks_bar_with_suggestions")
    click_first_bookmark()
    wait_title("kept")
    app.go(url("a", "other"))
    wait_title("other")
    left, top, *_ = app.bounds()
    app.click_for_new_tab(left + 40, top + TITLE_BAR + TOOLBAR + 15)
    wait_title("kept")
    app.press("close tab")
    wait_title("other")
    app.stop()
    app.start()
    wait_title("other")
    app.focus()
    time.sleep(1)
    click_first_bookmark()
    wait_title("kept")
    app.go(url("a", "links", link=url("a", "target")))
    wait_title("links")
    app.press("bookmarks bar")
    wait_for("the setting was not saved", lambda: '"bookmarks_bar": false' in saved("settings.json"))
    time.sleep(0.5)
    # The place of the bar belongs to the page again.
    click_first_bookmark()
    wait_title("target")
    app.start_anew()


def test_clears_parts_of_the_history():
    app.start_anew()
    app.stop()
    # The oldest visit is first in this file.
    file = app.profile / "history.jsonl"
    often = url("a", "often")
    old = [("https://older.test/", 30, 1), ("https://old.test/", 3, 1), (often, 2, 5)]
    lines = [json.dumps({"url": address, "title": "Old", "time": int(time.time()) - hours * 3600, "visits": visits})
             for address, hours, visits in old]
    file.write_text("\n".join(lines) + "\n" + saved("history.jsonl"))
    app.start()
    # The title comes from the last time, so the toolbar may still be loading.
    wait_title("home")
    app.focus()
    time.sleep(1)
    app.go(often)
    wait_title("often")
    # The last line of a page counts.
    visits = lambda: [json.loads(line)["visits"] for line in saved("history.jsonl").splitlines() if often in line][-1:]
    wait_for("the visit was not saved", lambda: visits() == [6])
    clear_history(0)
    wait_for("the last visit is still there", lambda: url("a", "home") not in saved("history.jsonl"))
    check("https://old.test/" in saved("history.jsonl"), "an older visit is gone, too")
    check(visits() == [5], "the older visits of a page are gone, too")
    clear_history(1)
    wait_for("the visits of the day are still there", lambda: "https://old.test/" not in saved("history.jsonl"))
    check(not visits(), "one of the pages of the day is still there")
    check("https://older.test/" in saved("history.jsonl"), "a visit of the day before is gone, too")
    clear_history(2)
    wait_for("the oldest visit is still there", lambda: "https://older.test/" not in saved("history.jsonl"))


def test_keeps_the_size_of_each_site():
    app.start_anew()
    app.go(url("a", "normal", size=1))
    full = wait_for("the page did not tell its width", lambda: width_of("normal"))
    wait_title("normal")
    large = range(int(full / 1.25) - 3, int(full / 1.25) + 4)
    app.press("zoom in")
    app.press("zoom in")
    wait_for("the page did not get larger", lambda: width_of("normal") in large)
    app.screenshot("zoom")
    app.go(url("b", "other", size=1))
    wait_for("another site got larger, too", lambda: abs(width_of("other") - full) < 3)
    wait_title("other")
    app.go(url("a", "next", size=1))
    wait_for("the next page has another size", lambda: width_of("next") in large)
    wait_title("next")
    app.stop()
    requests.clear()
    app.start()
    wait_for("Alp forgot the size", lambda: width_of("next") in large)
    wait_title("next")
    app.focus()
    app.press("zoom reset")
    wait_for("the page did not get its normal size back", lambda: abs(width_of("next") - full) < 3)
    check(f"a.{DOMAIN}" not in saved("zoom.json"), "the normal size was saved")
