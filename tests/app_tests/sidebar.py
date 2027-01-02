# Copyright (C) 2026 PierrunoYT
# SPDX-License-Identifier: GPL-3.0-or-later
# Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

"""The sidebar with spaces and folders, the command bar, split views, previews, the archive and boosts."""

from .driver import *


def test_shows_tabs_in_a_sidebar():
    app.start_anew()
    app.go(url("a", "first", size=1))
    full = wait_for("the page did not tell its width", lambda: width_of("first"))
    wait_title("first")
    narrow = lambda width: lambda: abs(full - width_of("first") - width) < 3
    app.press("sidebar")
    wait_for("there is no room for the sidebar", narrow(250))
    app.open_with_command_bar(url("a", "second"))
    wait_title("second")
    app.screenshot("sidebar")
    app.click(*app.in_sidebar(0))
    wait_title("first")
    app.drag(app.in_sidebar(0), app.in_sidebar(1))
    app.press("first tab")
    wait_title("second")
    app.click(*app.in_sidebar(1))
    wait_title("first")
    left, top, *_ = app.bounds()
    app.drag((left + 247, top + 400), (left + 347, top + 400))
    wait_for("the sidebar did not get wider", narrow(350))
    app.press("sidebar")
    wait_for("the sidebar is still there", narrow(0))
    app.press("settings")
    time.sleep(1)
    app.screenshot("settings_without_sidebar")
    app.press("settings")
    wait_for("the sidebar is back", narrow(0))
    app.press("address")
    wait_for("the sidebar did not come back for the address", narrow(350))
    app.stop()
    requests.clear()
    app.start()
    wait_title("first")
    wait_for("Alp forgot the sidebar", narrow(350))
    app.start_anew()


def test_sorts_tabs_into_spaces():
    app.start_anew()
    app.press("sidebar")
    app.open_with_command_bar(url("a", "news"))
    wait_title("news")
    session = lambda: json.loads(saved("session.json"))
    tab = lambda name: next(tab for tab in session()["tabs"] if url("a", name) in tab["url"])
    app.choose_in_menu_at(*app.in_sidebar(0), "New folder with this tab")
    app.enter("Reading")
    wait_for("the folder has no name", lambda: [folder["name"] for folder in session()["folders"]] == ["Reading"])
    check(tab("home")["pinned"] and "folder" in tab("home"), "the tab is not in the folder")
    app.choose_in_menu_at(*app.in_sidebar(-2, 2), "New folder inside", menu=FOLDER_MENU)
    app.enter("Later")
    folders = lambda: {folder["name"]: folder for folder in session()["folders"]}
    wait_for("there is no folder inside", lambda: folders().get("Later", {}).get("parent") == folders()["Reading"]["id"])
    # The folder closes, and its tab is out of sight.
    app.click(*app.in_sidebar(-2, 2))
    wait_for("the folder is still open", lambda: not session()["folders"][0]["open"])
    app.screenshot("folder")

    left, top, _, height = app.bounds()
    app.click(left + 58, top + height - 24)
    wait_title("New tab")
    time.sleep(0.5)
    app.enter("Work")
    wait_for("the space has no name", lambda: [space["name"] for space in session()["spaces"]] == ["Main", "Work"])
    app.go(url("b", "work"))
    wait_title("work")
    app.screenshot("spaces")
    app.press("first space")
    wait_title("news")
    # The other tab is in another space.
    app.press("last tab")
    time.sleep(0.5)
    wait_title("news")
    app.press("second space")
    wait_title("work")
    # After the last one comes the first.
    app.press("next space")
    wait_title("news")
    app.press("previous space")
    wait_title("work")
    app.stop()
    app.start()
    wait_title("work")
    app.press("first space")
    wait_title("news")
    app.start_anew()


def test_lets_the_user_type_a_name_right_away():
    app.start_anew()
    app.stop()
    own = {"newSpace": "Cmd+E" if MAC else "Ctrl+E"}
    (app.profile / "shortcuts.json").write_text(json.dumps(own))
    app.start()
    wait_title("home")
    app.focus()
    time.sleep(1)
    # This also shows the sidebar, as spaces are only there.
    app.press("own")
    wait_title("New tab")
    time.sleep(0.5)
    app.enter("Work")
    session = lambda: json.loads(saved("session.json"))
    spaces = lambda: [space["name"] for space in session()["spaces"]]
    wait_for("there is no new space", lambda: spaces() == ["Main", "Work"])
    left, top, _, height = app.bounds()
    app.right_click(left + 24, top + height - 24)
    wait_title("home")
    time.sleep(1)
    app.screenshot("space_editor")
    app.enter("Private")
    wait_for("the space has no other name", lambda: spaces() == ["Private", "Work"])
    app.open_with_command_bar("new folder with", suggestion=True)
    time.sleep(1)
    app.enter("Reading")
    wait_for("the folder has no name", lambda: [folder["name"] for folder in session()["folders"]] == ["Reading"])
    app.start_anew()


def test_undoes_closing_and_moving():
    app.start_anew()
    app.press("sidebar")
    for name in ("one", "two"):
        app.open_with_command_bar(url("a", name))
        wait_title(name)
    names = lambda: [tab["url"].split("/")[-1].split("?")[0] for tab in json.loads(saved("session.json"))["tabs"]]
    wait_for("the tabs are not there", lambda: names() == ["home", "one", "two"])

    def undo(what):
        app.press("new tab")
        time.sleep(1)
        app.enter(f"undo {what}", suggestion=True)

    app.choose_in_menu_at(*app.in_sidebar(0), "New folder with this tab")
    app.enter("Reading")
    wait_for("there is no folder", lambda: json.loads(saved("session.json")).get("folders"))
    undo("moving")
    wait_for("the folder is still there", lambda: not json.loads(saved("session.json")).get("folders"))
    check(names() == ["home", "one", "two"], f"the tabs are {names()}")
    # The sidebar has another name for this, by which the test finds it on macOS.
    app.choose_in_menu_at(*app.in_sidebar(0), "Archive other tabs" if MAC else "Close other tabs")
    wait_for("the others are still open", lambda: names() == ["home"])
    undo("closing")
    wait_for("the tabs are not back", lambda: names() == ["home", "one", "two"])
    app.start_anew()


def test_selects_several_tabs():
    app.start_anew()
    app.press("sidebar")
    for name in ("one", "two", "three"):
        app.open_with_command_bar(url("a", name))
        wait_title(name)
    session = lambda: json.loads(saved("session.json"))
    name_of = lambda tab: tab["url"].split("/")[-1].split("?")[0]
    names = lambda: [name_of(tab) for tab in session()["tabs"]]
    everything = ["home", "one", "two", "three"]
    wait_for("the tabs are not there", lambda: names() == everything)

    def undo(what):
        app.press("new tab")
        time.sleep(1)
        app.enter(f"undo {what}", suggestion=True)

    # This selects the active tab, too.
    app.click_with_command(*app.in_sidebar(1))
    time.sleep(0.5)
    app.screenshot("selection")
    check(app.title().startswith("three"), "selecting a tab went to it")
    app.choose_in_menu_at(*app.in_sidebar(1), "Close 2 tabs", menu=SELECTION_MENU)
    wait_for("the tabs are still open", lambda: names() == ["home", "two"])
    undo("closing")
    wait_for("not all tabs are back", lambda: names() == everything)
    app.click(*app.in_sidebar(0))
    wait_title("home")
    app.click_to_peek(*app.in_sidebar(2))
    time.sleep(0.5)
    app.drag(app.in_sidebar(0), app.in_sidebar(3))
    wait_for("the tabs did not move together", lambda: names() == ["three", "home", "one", "two"])
    undo("moving")
    wait_for("the tabs are not back in one step", lambda: names() == everything)
    # The keyboard goes on from the tab that was clicked last.
    app.click(*app.in_sidebar(3))
    wait_title("three")
    app.click_with_command(*app.in_sidebar(0))
    time.sleep(0.5)
    app.arrow_down()
    time.sleep(0.3)
    app.script("key code 36 using command down") if MAC else app.key("ctrl+space")
    app.click_with_command(*app.in_sidebar(3))
    time.sleep(0.5)
    app.choose_in_menu_at(*app.in_sidebar(1), "New folder with 2 tabs", menu=SELECTION_MENU)
    app.enter("Reading")
    inside = lambda: [name_of(tab) for tab in session()["tabs"] if "folder" in tab]
    wait_for("the tabs are not in the folder", lambda: inside() == ["home", "one"])
    undo("moving")
    wait_for("the tabs are still in the folder", lambda: not inside() and names() == everything)
    app.click(*app.in_sidebar(1))
    wait_title("one")
    app.click_with_command(*app.in_sidebar(2))
    time.sleep(0.5)
    app.choose_in_menu_at(*app.in_sidebar(2), "Open 2 tabs as split view", menu=SELECTION_MENU)
    wait_for("the tabs are not next to each other", lambda: [split["tabs"] for split in session()["splits"]] == [[1, 2]])
    app.click(*app.in_sidebar(0))
    wait_title("home")
    app.click_with_command(*app.in_sidebar(3))
    time.sleep(0.5)
    app.script("key code 53") if MAC else app.key("Escape")
    time.sleep(0.5)
    app.choose_in_menu_at(*app.in_sidebar(0), "Pin tab")
    wait_for("the tab is not pinned", lambda: "pinned" in saved("session.json"))
    pinned = [name_of(tab) for tab in session()["tabs"] if tab.get("pinned")]
    check(pinned == ["home"], f"Escape did not end the selection: {pinned}")
    app.start_anew()


def test_finds_tabs_and_commands_with_the_command_bar():
    app.start_anew()
    app.press("sidebar")
    app.open_with_command_bar(url("b", "second"))
    wait_title("second")
    # The first offer would search for the word.
    app.press("new tab")
    time.sleep(1)
    app.enter("home", suggestion=True)
    wait_title("home")
    app.press("new tab")
    time.sleep(1)
    app.screenshot("command_bar")
    app.enter("add tab to fav", suggestion=True)
    favorites = lambda: [tab["url"] for tab in json.loads(saved("session.json"))["tabs"] if tab.get("favorite")]
    wait_for("the tab is no favorite", lambda: favorites() == [url("a", "home")])
    # Escape closes the bar, and the page has the keyboard again.
    app.press("new tab")
    time.sleep(1)
    app.script("key code 53") if MAC else app.key("Escape")
    time.sleep(0.5)
    app.press("close tab")
    wait_title("second")
    app.start_anew()


def test_shows_a_card_about_a_tab():
    app.start_anew()
    app.press("sidebar")
    app.open_with_command_bar(url("a", "second", size=1, blur=1))
    wait_title("second")
    left, top, *_ = app.bounds()
    # The corner of a card is here, right of the sidebar.
    tab, card = app.in_sidebar(0), (left + 252, top + TITLE_BAR + 178)
    away = (left + 700, top + 500)
    look = lambda: app.pixels(*card, 24)[0]

    def rest():
        app.rest_on(*away)
        time.sleep(1)
        empty = look()
        app.rest_on(*tab)
        wait_for("there is no card", lambda: look() != empty, 5)
        return lambda: look() == empty

    time.sleep(1)
    requests.clear()
    is_gone = rest()
    app.screenshot("card")
    # The mouse can go to the card, which stays then.
    app.rest_on(left + 300, tab[1])
    time.sleep(1.5)
    check(not is_gone(), "the card did not wait for the mouse")
    app.rest_on(*away)
    wait_for("the card is still there without the mouse", is_gone, 5)
    is_gone = rest()
    app.script("key code 53") if MAC else app.key("Escape")
    wait_for("the card is still there after a key", is_gone, 5)
    time.sleep(1.5)
    check(is_gone(), "the card came back by itself")
    check(not seen("a", "/width"), "the size of the page has changed")
    check(not seen("a", "/blurred"), "the page has lost the keyboard")
    is_gone = rest()
    app.click(left + 300, tab[1])
    wait_title("home")
    wait_for("the card is still there after a click", is_gone, 5)
    if not MAC:
        # On macOS, Tab only goes to text fields.
        app.rest_on(*away)
        app.press("address")
        time.sleep(1)
        empty = look()
        for _ in range(12):
            app.key("shift+Tab")
            time.sleep(1.5)
            if look() != empty:
                break
        check(look() != empty, "the keyboard shows no card")
        app.screenshot("card_of_keyboard")
        app.key("Escape")
        wait_for("Escape did not close the card", lambda: look() == empty, 5)
    app.press("new tab")
    time.sleep(1)
    app.enter("turn off previews", suggestion=True)
    wait_for("the setting was not saved", lambda: not json.loads(saved("settings.json"))["tab_previews"])
    app.rest_on(*away)
    time.sleep(1)
    empty = look()
    app.rest_on(*tab)
    time.sleep(1.5)
    check(look() == empty, "there is a card although they are off")
    app.start_anew()


def test_copies_the_address():
    app.start_anew()
    app.go(url("a", "copied"))
    wait_title("copied")
    app.press("copy address")
    time.sleep(0.5)
    app.press("new tab")
    wait_title("New tab")
    requests.clear()
    app.press("address")
    time.sleep(0.5)
    app.press("paste")
    time.sleep(0.3)
    app.script("key code 36") if MAC else app.key("Return")
    wait_title("copied")
    check(seen("a", "/copied"), "the page did not come from the address")


def test_copies_the_address_without_trackers():
    app.start_anew()
    address = url("a", "clean", part="1", utm_source="mail", fbclid="x", last="2")
    # The other parameters stay as they are and in their order.
    clean = url("a", "clean", part="1", last="2")
    for wanted in (clean, address):
        requests.clear()
        app.go(address)
        # The page before has the same title.
        wait_for("the page did not load", lambda: seen("a", "/clean"))
        time.sleep(0.5)
        wait_title("clean")
        app.press("copy address")
        time.sleep(0.5)
        app.press("new tab")
        wait_title("New tab")
        requests.clear()
        app.press("address")
        time.sleep(0.5)
        app.press("paste")
        time.sleep(0.3)
        app.script("key code 36") if MAC else app.key("Return")
        wait_title("clean")
        path = wanted.split(f":{PORT}")[1]
        check([request[2] for request in seen("a", "/clean")] == [path], "another address was copied")
        app.stop()
        (app.profile / "settings.json").write_text('{"copy_without_trackers": false, "check_version": false}')
        app.start()
        wait_title("clean")
        app.focus()
        time.sleep(0.5)
    app.start_anew()


def test_copies_a_link_to_a_quote():
    app.start_anew()
    app.press("sidebar")
    app.go(url("a", "quote", quote=1, utm_source="mail"))
    wait_title("quote")
    places = lambda: [int(request[2].split("=")[1]) for request in seen("a", "/scrolled")]
    wait_for("the page did not stay at its top", lambda: places() == [0])
    app.press("new tab")
    time.sleep(1)
    app.enter("copy link to the sel", suggestion=True)
    time.sleep(1)
    app.screenshot("copies_no_quote")
    left, top, *_ = app.bounds()
    app.click(left + 500, top + TITLE_BAR + 100)
    time.sleep(0.5)
    app.press("new tab")
    time.sleep(1)
    app.enter("copy link to the sel", suggestion=True)
    time.sleep(1)
    app.screenshot("copies_a_quote")
    requests.clear()
    app.press("new tab")
    time.sleep(1)
    app.press("paste")
    time.sleep(1)
    app.script("key code 36") if MAC else app.key("Return")
    # The same text is at the top, too.
    wait_for("the page did not go to the quote", lambda: places() and places()[0] > 1500)
    app.screenshot("opens_a_quote")
    check([request[2] for request in seen("a", "/quote")] == ["/quote?quote=1"], "another address was copied")
    # The link still works after a restart.
    app.stop()
    requests.clear()
    app.start()
    wait_for("the page did not go to the quote again", lambda: places() and places()[0] > 1500)
    app.start_anew()


def test_shares_a_space():
    app.start_anew()
    app.press("sidebar")
    app.open_with_command_bar(url("a", "shared"))
    wait_title("shared")
    app.press("new tab")
    time.sleep(1)
    app.enter("copy this space to sh", suggestion=True)
    time.sleep(1)
    # A space does not fit into a split view.
    app.press("split")
    time.sleep(1)
    app.press("paste")
    time.sleep(0.5)
    app.script("key code 36") if MAC else app.key("Return")
    time.sleep(1)
    check(len(json.loads(saved("session.json"))["spaces"]) == 1, "the split view took a space")
    app.press("address")
    time.sleep(0.5)
    app.press("paste")
    time.sleep(0.5)
    app.screenshot("shares_a_space")
    app.script("key code 36") if MAC else app.key("Return")
    session = lambda: json.loads(saved("session.json"))
    wait_for("there is no second space", lambda: len(session()["spaces"]) == 2)
    own, added = [space["id"] for space in session()["spaces"]]
    pages = lambda space: [tab["url"] for tab in session()["tabs"] if tab["space"] == space]
    wait_for("the space has other pages", lambda: pages(added) == pages(own) == [url("a", "home"), url("a", "shared")])
    app.start_anew()


def test_gives_a_tab_a_name():
    app.start_anew()
    app.press("sidebar")
    app.open_with_command_bar(url("a", "news"))
    wait_title("news")
    app.choose_in_menu_at(*app.in_sidebar(0), "Change name and icon")
    app.enter("Start")
    session = lambda: json.loads(saved("session.json"))
    wait_for("the tab has no name", lambda: session()["tabs"][0].get("name") == "Start")
    app.screenshot("tab_name")
    # The command bar finds it by that name.
    app.press("new tab")
    time.sleep(1)
    app.enter("start", suggestion=True)
    wait_title("home")
    app.stop()
    app.start()
    wait_title("home")
    # Alp writes the file again while it starts.
    wait_for("the name is gone", lambda: session()["tabs"][0].get("name") == "Start")
    if not MAC:
        # On macOS, the sidebar stays in fullscreen.
        app.stop()
        (app.profile / "shortcuts.json").write_text(json.dumps({"renameTab": "Ctrl+E"}))
        app.start()
        wait_title("home")
        time.sleep(1)
        app.key("F11")
        time.sleep(1)
        app.press("own")
        time.sleep(1)
        app.enter("Full")
        wait_for("there was no form in fullscreen", lambda: session()["tabs"][0].get("name") == "Full")
    app.start_anew()


def test_goes_through_recent_tabs():
    app.start_anew()
    app.press("sidebar")
    for name in ("one", "two", "three"):
        app.open_with_command_bar(url("a", name))
        wait_title(name)
    app.press("first tab")
    wait_title("home")
    app.press("next tab")
    wait_title("three")
    # After a while, it goes back and forth between two.
    time.sleep(2)
    app.press("next tab")
    wait_title("home")
    # Right away, it would go on from there.
    time.sleep(2)
    app.press("next tab")
    app.press("next tab")
    wait_title("two")
    time.sleep(2)
    app.press("next tab")
    wait_title("home")
    app.start_anew()


def test_shows_tabs_next_to_each_other():
    app.start_anew()
    app.go(url("a", "left", size=1))
    full = wait_for("the page did not tell its width", lambda: width_of("left"))
    wait_title("left")
    part = lambda name, count: lambda: abs(width_of(name) - (full - 6 * (count - 1)) / count) < 3
    app.open_with_command_bar(url("a", "right", size=1), "split")
    wait_title("right")
    wait_for("the pages do not share the window", lambda: part("left", 2)() and part("right", 2)())
    app.screenshot("split")
    left, top, width, _ = app.bounds()
    y = top + TITLE_BAR + TOOLBAR + 200
    app.click(left + 100, y)
    wait_title("left")
    app.click(left + width - 100, y)
    wait_title("right")
    # The gap between them can be moved.
    middle = left + width // 2
    app.drag((middle, y), (middle - 100, y))
    wait_for("the gap did not move", lambda: abs(width_of("left") - ((full - 6) / 2 - 100)) < 6)
    check(abs(width_of("right") - ((full - 6) / 2 + 100)) < 6, "the other page has the wrong width")
    app.drag((middle - 100, y), (middle, y))
    wait_for("the gap did not move back", lambda: part("left", 2)() and part("right", 2)())
    app.open_with_command_bar(url("a", "third", size=1), "split")
    wait_title("third")
    wait_for("the third page has another width", lambda: all(part(name, 3)() for name in ("left", "right", "third")))
    app.press("close tab")
    wait_for("the others did not take the room", lambda: part("left", 2)() and part("right", 2)())
    app.press("reopen")
    wait_for("the third page is not back in its place", lambda: all(part(name, 3)() for name in ("left", "right", "third")))
    wait_title("third")
    app.press("close tab")
    wait_for("the others did not take the room again", lambda: part("left", 2)() and part("right", 2)())
    # Another tab is alone, and does not end the split.
    app.press("new tab")
    wait_title("New tab")
    app.go(url("a", "alone", size=1))
    wait_for("another tab is in the split, too", part("alone", 1))
    app.press("first tab")
    wait_title("left")
    app.stop()
    requests.clear()
    app.start()
    wait_title("left")
    wait_for("Alp forgot the split", lambda: part("left", 2)() and part("right", 2)())
    app.press("close tab")
    wait_title("right")
    wait_for("the last page does not fill the window", part("right", 1))
    app.start_anew()


def test_splits_by_dragging_a_tab():
    open_tabs("one", "two")
    left, top, width, height = app.bounds()
    middle, first = left + (250 + width) // 2, (left + 86, top + TITLE_BAR + 22)
    splits = lambda: [(split["tabs"], split["stacked"]) for split in json.loads(saved("session.json"))["splits"]]

    def look(name):
        # The first time, the page that shows the place has to load.
        time.sleep(1.5)
        app.screenshot(name)

    def cancel():
        look("drag_tab")
        app.script("key code 53") if MAC else app.key("Escape")
        time.sleep(0.5)

    bottom = middle, top + height - 60
    app.drag(first, bottom, during=cancel)
    time.sleep(1)
    check(app.title().startswith("two") and not splits(), "Escape did not stop it")
    app.drag(first, bottom, during=lambda: look("drag_tab_again"))
    wait_title("one")
    wait_for("the tab is not below the other one", lambda: splits() == [([1, 0], True)])
    app.press("sidebar")
    app.open_with_command_bar(url("a", "three"))
    wait_title("three")
    side = lambda share: (left + 250 + int((width - 250) * share), top + TITLE_BAR + 250)
    app.drag(app.in_sidebar(0), side(0.1), during=lambda: look("drag_tab_from_sidebar"))
    wait_title("one")
    wait_for("the tab is not on the left", lambda: splits() == [([0, 2], False)])
    # It can also change its place.
    app.drag(app.in_sidebar(0), side(0.95))
    wait_for("the tab is not on the right", lambda: splits() == [([2, 0], False)])
    # Above its own page, nothing happens.
    app.drag(app.in_sidebar(0), side(0.75))
    time.sleep(1)
    check(splits() == [([2, 0], False)] and app.title().startswith("one"), f"the split is {splits()}")
    app.start_anew()


def test_undoes_a_split_with_a_tab_of_another_space():
    app.start_anew()
    app.stop()
    # At the top, the tabs of both spaces are next to each other.
    spaces = [{"id": 0, "name": "Main"}, {"id": 1, "name": "Work", "own_logins": True}]
    tabs = [{"url": url("a", name), "title": name, "space": space} for space, name in enumerate(("one", "two"))]
    (app.profile / "session.json").write_text(json.dumps({"tabs": tabs, "active": 1, "space": 1, "spaces": spaces}))
    (app.profile / "shortcuts.json").write_text(json.dumps({"undo": "Cmd+E" if MAC else "Ctrl+E"}))
    app.start()
    wait_title("two")
    app.focus()
    time.sleep(1)
    session = lambda: json.loads(saved("session.json"))
    places = lambda: ([tab["space"] for tab in session()["tabs"]], [split["tabs"] for split in session()["splits"]])
    left, top, width, height = app.bounds()

    def look():
        # The first time, the page that shows the place has to load.
        time.sleep(1.5)
        app.screenshot("drag_to_other_logins")

    app.drag((left + 86, top + TITLE_BAR + 22), (left + width // 2, top + height - 60), during=look)
    wait_title("one")
    wait_for("the tabs are not in one space", lambda: places() == ([1, 1], [[1, 0]]))
    app.press("own")
    wait_for("the tab is not back in its space", lambda: places() == ([0, 1], []))
    wait_title("one")
    app.start_anew()


def test_knows_the_page_of_a_split_that_was_used_last():
    app.start_anew()
    app.press("sidebar")
    app.open_with_command_bar(url("a", "left"))
    wait_title("left")
    app.open_with_command_bar(url("a", "right"), "split")
    wait_title("right")
    left, top, *_ = app.bounds()
    app.click(left + 300, top + TITLE_BAR + 500)
    wait_title("left")
    time.sleep(2)
    app.press("next tab")
    wait_title("right")
    app.start_anew()


def test_has_a_look_at_a_link():
    app.start_anew()
    app.go(url("a", "list", size=1, link=url("a", "look", size=1)))
    full = wait_for("the page did not tell its width", lambda: width_of("list"))
    wait_title("list")
    left, top, *_ = app.bounds()
    place = left + 200, top + TITLE_BAR + TOOLBAR + 150
    app.click_to_peek(*place)
    wait_title("look")
    app.screenshot("peek")
    check(width_of("look") < full - 80, f"the page is {width_of('look')} wide, and not in front of the other one")
    check(abs(width_of("list") - full) < 3, "the page behind has changed its size")
    # A click next to it closes it. The page behind also gets that click, but there is no link.
    app.click(left + 10, top + TITLE_BAR + TOOLBAR + 420)
    wait_title("list")
    app.press("last tab")
    time.sleep(0.5)
    wait_title("list")
    app.click_to_peek(*place)
    wait_title("look")
    app.press("close tab")
    wait_title("list")
    app.start_anew()


def test_keeps_pinned_tabs_on_their_site():
    app.start_anew()
    app.press("sidebar")
    app.go(url("a", "list", size=1, link=url("b", "other", size=1)))
    full = wait_for("the page did not tell its width", lambda: width_of("list"))
    wait_title("list")
    app.choose_in_menu_at(*app.in_sidebar(0), "Pin tab")
    wait_for("the tab is not pinned", lambda: '"pinned":true' in saved("session.json"))
    left, top, width, _ = app.bounds()
    app.click(left + width - 200, top + TITLE_BAR + 150)
    wait_title("other")
    check(width_of("other") < full - 80, "the page is not in front of the pinned one")
    app.press("close tab")
    wait_title("list")
    for click in (app.click_with_command, app.click_with_middle):
        requests.clear()
        click(left + width - 200, top + TITLE_BAR + 150)
        wait_title("other")
        check(abs(width_of("other") - full) < 3, "the new tab is in front of the pinned one")
        app.press("close tab")
        wait_title("list")
    # A link in a frame stays there.
    app.go(url("a", "outer", size=1, frame=url("b", "inner", link=url("shop", "framed"))))
    wait_title("outer")
    app.click(left + width - 200, top + TITLE_BAR + 150)
    wait_for("the link in the frame did not open", lambda: seen("shop", "/framed"))
    time.sleep(1)
    check(app.title().startswith("outer"), "the link in the frame opened in front of the pinned page")
    # An address that somebody types may go anywhere.
    app.go(url("b", "typed", size=1))
    wait_title("typed")
    check(abs(width_of("typed") - full) < 3, "the page is in front of the pinned one")
    app.start_anew()


def test_archives_tabs():
    app.start_anew()
    app.press("new tab")
    wait_title("New tab")
    app.go(url("a", "old"))
    wait_title("old")
    app.press("new tab")
    wait_title("New tab")
    app.go(url("a", "recent"))
    wait_title("recent")
    app.press("first tab")
    wait_title("home")
    app.stop()
    file = app.profile / "session.json"
    session = json.loads(file.read_text(encoding="utf-8"))
    for tab in session["tabs"]:
        if "/old" in tab["url"] or "/home" in tab["url"]:
            tab["used"] = int(time.time()) - 13 * 60 * 60
    file.write_text(json.dumps(session), encoding="utf-8")
    (app.profile / "settings.json").write_text('{"archive_after": 12, "check_version": false}')
    app.start()
    # The tab on screen stays, however old it is.
    wait_title("home")
    wait_for("the tab was not archived", lambda: url("a", "old") in saved("archive.json"), 30)
    urls = lambda: [tab["url"] for tab in json.loads(saved("session.json"))["tabs"]]
    wait_for("the tabs are not the right ones", lambda: urls() == [url("a", "home"), url("a", "recent")])
    check(url("a", "recent") not in saved("archive.json"), "a tab was archived too early")
    app.start_anew()


def test_starts_with_a_link_in_its_space():
    app.start_anew()
    app.stop()
    file = app.profile / "session.json"
    session = json.loads(file.read_text(encoding="utf-8"))
    session["spaces"].append({"id": 5, "name": "Work"})
    file.write_text(json.dumps(session), encoding="utf-8")
    (app.profile / "routes.json").write_text(json.dumps({f"b.{DOMAIN}": 5}))
    (app.profile / "settings.json").write_text('{"sidebar": true, "check_version": false}')
    app.start(url("b", "work"))
    wait_title("work")
    spaces = lambda: {tab["url"]: tab["space"] for tab in json.loads(saved("session.json"))["tabs"]}
    expected = {url("a", "home"): 0, url("b", "work"): 5}
    wait_for("the link is in the wrong space", lambda: spaces() == expected)
    app.start_anew()


def test_undoes_a_move_behind_a_link():
    app.start_anew()
    app.press("sidebar")
    app.go(url("a", "list", size=1, link=url("a", "look", size=1)))
    wait_title("list")
    session = lambda: json.loads(saved("session.json"))
    choose = lambda text: app.open_with_command_bar(text, suggestion=True)
    choose("add tab to favorites")
    wait_for("the tab is no favorite", lambda: session()["tabs"][0].get("favorite"))
    choose("new space")
    wait_title("New tab")
    time.sleep(0.5)
    app.enter("Work")
    wait_for("there is no other space", lambda: [space["name"] for space in session()["spaces"]] == ["Main", "Work"])
    # This leaves the new space without a tab of its own.
    choose("list")
    wait_title("list")
    left, top, width, _ = app.bounds()
    app.click_to_peek(left + width - 200, top + TITLE_BAR + 150)
    wait_title("look")
    choose("undo moving")
    wait_title("list")
    wait_for("the tab is still a favorite", lambda: not session()["tabs"][0].get("favorite"))
    check(session()["space"] == 0, "the space without tabs is still there")
    app.press("last tab")
    time.sleep(1)
    wait_title("list")
    app.start_anew()


def click_in_editor(x, y):
    """Clicks in the form for a space, or on the name of the space above it, which opens and closes that."""
    left, top, *_ = app.bounds()
    app.click(left + x, top + TITLE_BAR + y)
    time.sleep(0.5)


def choose_profile(name, steps):
    """Chooses a profile in the open form for a space. It is that many steps below the one before."""
    click_in_editor(150, 231)
    time.sleep(0.5)
    app.screenshot("profiles")
    if MAC:
        app.script(f'keystroke "{name}"')
    else:
        for _ in range(steps):
            app.key("Down")
            time.sleep(0.1)
    time.sleep(0.3)
    app.script("key code 36") if MAC else app.key("Return")
    time.sleep(0.5)


def test_keeps_the_logins_of_spaces_apart():
    app.start_anew()
    app.press("sidebar")
    time.sleep(0.5)

    def visit(name, had):
        app.go(url("a", name, keep=1))
        wait_title(name)
        told = wait_for("the page told nothing", lambda: seen("a", f"/stored?by={name}&"))
        check(told[0][2].endswith(f"&had={had}"), f"{name} found something else than {had}")

    app.go(url("a", "first", keep=1))
    wait_title("first")
    left, top, _, height = app.bounds()
    app.click(left + 58, top + height - 24)
    wait_title("New tab")
    time.sleep(0.5)
    app.enter("Work")
    session = lambda: json.loads(saved("session.json"))
    wait_for("the space has no name", lambda: [space["name"] for space in session()["spaces"]] == ["Main", "Work"])
    app.go(url("a", "shared"))
    wait_title("shared")
    # The name of the space opens its settings.
    click_in_editor(60, 99)
    requests.clear()
    choose_profile("Own", 1)
    app.screenshot("own_logins")
    wait_for("the space shares its logins", lambda: session()["spaces"][1]["own_logins"])
    wait_for("the page did not load again", lambda: seen("a", "/shared"))
    time.sleep(1)
    wait_title("shared")
    check(len(session()["tabs"]) == 2, "a tab is gone")
    visit("second", "undefined")
    check(not seen("a", "/second")[0][4], "the space has the cookies of the other one")
    app.press("first space")
    wait_title("first")
    visit("third", "first")
    app.press("second space")
    wait_title("second")
    visit("fourth", "second")
    # A new tab for a link has them, too.
    app.go(url("a", "links", link=url("a", "linked", keep=1)))
    wait_title("links")
    left, top, width, _ = app.bounds()
    app.click_with_command(left + width - 200, top + TITLE_BAR + 150)
    wait_title("linked")
    told = wait_for("the page told nothing", lambda: seen("a", "/stored?by=linked&"))
    check(told[0][2].endswith("&had=fourth"), "the new tab has other logins")
    app.press("close tab")
    wait_title("links")
    # They are still there after a restart.
    time.sleep(2)
    app.stop()
    app.start()
    wait_title("links")
    # On macOS, the toolbar misses the first letters right after the start.
    time.sleep(1)
    visit("fifth", "linked")
    # Its data goes with the space.
    space = session()["spaces"][1]["id"]
    click_in_editor(60, 99)
    click_in_editor(73, 266)
    app.screenshot("delete_space")
    click_in_editor(73, 266)
    wait_title("third")
    wait_for("the space is still there", lambda: len(session()["spaces"]) == 1)
    if MAC:
        # WebKit empties the store at once, but only deletes it at the next start.
        time.sleep(2)
        app.stop()
        app.start()
        wait_title("third")
    wait_for("its logins are still there", lambda: session()["deleted_spaces"] == [], 30)
    if MAC:
        name = str(uuid.UUID(bytes=b"alp-space-id" + space.to_bytes(4, "big")))
        stores = Path.home() / "Library/WebKit/dev.pierruno.alp/WebsiteDataStore"
        left = [store.name for store in stores.iterdir() if store.name.lower() == name]
        check(not left, "the store of the space is still there")
    elif not WINDOWS:
        check(not (app.profile / "spaces" / str(space)).exists(), "the data of the space is still there")
    app.start_anew()


def test_shares_a_profile_between_spaces():
    app.start_anew()
    app.stop()
    # On macOS, what websites keep outlives the test, so these numbers must be new.
    work = int(time.time())
    trip = work + 1
    names = {0: "Main", work: "Work", trip: "Trip"}
    spaces = [{"id": number, "name": name} for number, name in names.items()]
    tabs = [{"url": url("a", name.lower()), "title": name, "space": number} for number, name in names.items()]
    (app.profile / "session.json").write_text(json.dumps({"tabs": tabs, "active": 1, "space": work, "spaces": spaces}))
    (app.profile / "settings.json").write_text('{"sidebar": true, "check_version": false}')
    app.start()
    wait_title("work")
    time.sleep(1)
    session = lambda: json.loads(saved("session.json"))
    space = lambda number: next(space for space in session()["spaces"] if space["id"] == number)
    own_history = f"history-{work}.jsonl"

    def visit(name):
        """Returns what an earlier page has kept, and the cookies."""
        app.go(url("a", name, keep=1))
        wait_title(name)
        told = wait_for("the page told nothing", lambda: seen("a", f"/stored?by={name}&"))
        return told[0][2].split("&had=")[1], seen("a", f"/{name}?")[0][4]

    def check_history(name, file, other):
        wait_for(f"{name} is not in {file}", lambda: url("a", name) in saved(file))
        check(url("a", name) not in saved(other), f"{name} is also in {other}")

    def delete_space(left):
        click_in_editor(60, 99)
        click_in_editor(73, 266)
        click_in_editor(73, 266)
        wait_for("the space is still there", lambda: [space["id"] for space in session()["spaces"]] == left)

    visit("usual")
    # This page keeps nothing when it loads again with the other profile.
    app.go(url("a", "plain"))
    wait_title("plain")
    click_in_editor(60, 99)
    requests.clear()
    choose_profile("Own", 1)
    wait_for("the space has no profile of its own", lambda: space(work)["own_logins"])
    wait_for("the page did not load again", lambda: seen("a", "/plain"))
    time.sleep(1)
    wait_title("plain")
    click_in_editor(60, 99)
    check((had := visit("owner")) == ("undefined", ""), f"the new profile has {had}")
    check_history("owner", own_history, "history.jsonl")
    check_history("usual", "history.jsonl", own_history)

    app.press("next space")
    wait_title("trip")
    click_in_editor(60, 99)
    requests.clear()
    # Below the default profile and its own one.
    choose_profile("Profile of Work", 2)
    wait_for("the space does not share the profile", lambda: space(trip).get("shared_profile") == work)
    check(not space(trip)["own_logins"], "the space also has a profile of its own")
    wait_for("the page did not load again", lambda: seen("a", "/trip"))
    time.sleep(1)
    wait_title("trip")
    click_in_editor(60, 99)
    check((had := visit("shared")) == ("owner", "kept=owner"), f"the shared profile has {had}")
    check_history("shared", own_history, "history.jsonl")
    check(not (app.profile / f"history-{trip}.jsonl").exists(), "the space has a history of its own")

    # The profile stays without the space that it comes from.
    app.press("second space")
    wait_title("owner")
    delete_space([0, trip])
    wait_title("main")
    check((had := visit("other")) == ("usual", "kept=usual"), f"the default profile has {had}")
    check_history("other", "history.jsonl", own_history)
    app.press("second space")
    wait_title("shared")
    check((had := visit("kept")) == ("shared", "kept=shared"), f"without its first space, the profile has {had}")
    check(work not in session()["deleted_spaces"], "the profile would go at the next start")
    time.sleep(2)
    app.stop()
    app.start()
    wait_title("kept")
    # On macOS, the toolbar misses the first letters right after the start.
    time.sleep(1)
    check((had := visit("later")) == ("kept", "kept=kept"), f"after a restart, the profile has {had}")
    # The address bar still knows what the deleted space has visited.
    app.go("owner", suggestion=True)
    wait_title("owner")
    click_in_editor(60, 99)
    app.screenshot("profile_of_deleted_space")
    click_in_editor(60, 99)

    # It goes with the last space that uses it.
    delete_space([0])
    wait_title("other")
    if MAC:
        # WebKit empties the store at once, but only deletes it at the next start.
        time.sleep(2)
        app.stop()
        app.start()
        wait_title("other")
    wait_for("the profile is still there", lambda: session()["deleted_spaces"] == [], 30)
    wait_for("its history is still there", lambda: not (app.profile / own_history).exists())
    if not MAC and not WINDOWS:
        check(not (app.profile / "spaces" / str(work)).exists(), "the data of the profile is still there")
    app.start_anew()


def test_turns_a_folder_into_a_space_and_back():
    app.start_anew()
    app.press("sidebar")
    app.open_with_command_bar(url("a", "news"))
    wait_title("news")
    session = lambda: json.loads(saved("session.json"))
    spaces = lambda: [space["name"] for space in session()["spaces"]]
    folders = lambda: {folder["name"]: folder for folder in session()["folders"]}
    home = lambda: next(tab for tab in session()["tabs"] if "/news" not in tab["url"])
    undo = lambda: app.open_with_command_bar("undo moving", suggestion=True)
    app.choose_in_menu_at(*app.in_sidebar(0), "New folder with this tab")
    app.enter("Reading")
    wait_for("the folder has no name", lambda: list(folders()) == ["Reading"])
    app.choose_in_menu_at(*app.in_sidebar(-2, 2), "New folder inside", menu=FOLDER_MENU)
    app.enter("Later")
    wait_for("there is no folder inside", lambda: list(folders()) == ["Reading", "Later"])

    app.choose_in_menu_at(*app.in_sidebar(-3, 3), "Turn into a space", menu=FOLDER_MENU)
    wait_for("there is no space", lambda: spaces() == ["Main", "Reading"])
    wait_title("home")
    app.screenshot("folder_as_space")
    first = session()["spaces"][1]["id"]
    check(home()["space"] == first and home()["pinned"] and "folder" not in home(), f"the tab is {home()}")
    check(list(folders()) == ["Later"] and folders()["Later"]["space"] == first, f"the folders are {folders()}")
    undo()
    wait_for("the space is still there", lambda: spaces() == ["Main"])
    check(home()["space"] == 0 and home()["folder"] == folders()["Reading"]["id"], f"the tab is {home()}")
    check(folders()["Later"]["parent"] == folders()["Reading"]["id"], f"the folders are {folders()}")

    app.choose_in_menu_at(*app.in_sidebar(-3, 3), "Turn into a space", menu=FOLDER_MENU)
    wait_for("there is no space again", lambda: spaces() == ["Main", "Reading"])
    second = session()["spaces"][1]["id"]
    check(second > first, "the new space has the number of the old one")
    wait_title("home")

    def turn_into_folder():
        click_in_editor(60, 99)
        app.screenshot("space_to_folder")
        click_in_editor(125, 304)
        time.sleep(0.5)
        app.screenshot("folder_places")
        app.script('keystroke "Folder in"') if MAC else app.key("Down")
        time.sleep(0.3)
        app.script("key code 36") if MAC else app.key("Return")
        wait_for("the space is still there", lambda: spaces() == ["Main"])

    def visit(name):
        """Returns what an earlier page has kept."""
        app.go(url("a", name, keep=1))
        wait_title(name)
        told = wait_for("the page told nothing", lambda: seen("a", f"/stored?by={name}&"))
        return told[0][2].split("&had=")[1]

    # With its own logins, which come back with the space.
    click_in_editor(60, 99)
    choose_profile("Own", 1)
    wait_for("the space shares its logins", lambda: session()["spaces"][1]["own_logins"])
    click_in_editor(60, 99)
    check(visit("own") == "undefined", "the space has the logins of the other one")
    # This page keeps nothing when it loads again in the other space.
    app.go(url("a", "plain"))
    wait_title("plain")
    turn_into_folder()
    check(session()["deleted_spaces"] == [second], "its logins would stay")
    names = sorted(folders())
    check(names == ["Later", "Reading"] and folders()["Later"]["parent"] == folders()["Reading"]["id"],
          f"the folders are {folders()}")
    check(home()["space"] == 0 and home()["folder"] == folders()["Reading"]["id"], f"the tab is {home()}")
    wait_title("plain")
    # On macOS, all tests share what websites keep.
    check(visit("shared") != "own", "the logins of the space came along")
    app.go(url("a", "last"))
    wait_title("last")
    undo()
    wait_for("the space did not come back", lambda: [space["id"] for space in session()["spaces"]] == [0, second])
    check(session()["deleted_spaces"] == [], "its logins would go")
    wait_title("last")
    # On macOS, the page may still be loading with the logins of the space.
    time.sleep(1)
    check((had := visit("again")) == "own", f"the space has lost its logins and has {had}")
    turn_into_folder()
    wait_title("again")
    app.stop()
    app.start()
    wait_title("again")
    wait_for("its logins are still there", lambda: session()["deleted_spaces"] == [], 30)
    app.start_anew()


def test_deletes_the_data_of_one_site():
    app.start_anew()
    app.press("sidebar")
    time.sleep(0.5)

    def visit(host, name):
        app.go(url(host, name, keep=1))
        wait_title(name)
        told = wait_for("the page told nothing", lambda: seen(host, f"/stored?by={name}&"))
        return told[0][2].split("&had=")[1], seen(host, f"/{name}")[0][4]

    visit("a", "one")
    visit("b", "two")
    check(visit("a", "three") == ("one", "kept=one"), "the site kept nothing")
    app.press("new tab")
    time.sleep(1)
    app.enter("delete cookies and data of this", suggestion=True)
    time.sleep(2)
    had, cookies = visit("a", "four")
    check(had == "undefined" and not cookies, f"the site still has {had!r} and {cookies!r}")
    check(visit("b", "five") == ("two", "kept=two"), "another site lost its data")
    app.start_anew()


def test_goes_on_after_a_popup_has_closed_itself():
    app.start_anew()
    app.go(url("a", "opener", link=url("a", "brief", close=2000), target="_blank"))
    wait_title("opener")
    app.click_page()
    wait_title("brief")
    wait_title("opener")
    tabs = lambda: len(json.loads(saved("session.json"))["tabs"])
    wait_for("the tab is still there", lambda: tabs() == 1)
    # With the sidebar, Alp asks a page that plays something to let its video float.
    app.press("sidebar")
    app.go(url("a", "opener", link=url("a", "song", close=8000, audio=1), target="_blank"))
    left, top, *_ = app.bounds()
    # The first click opens the popup, and the second one starts its sound.
    for title in ("opener", "song"):
        wait_title(title)
        time.sleep(0.5)
        app.click(left + 500, top + TITLE_BAR + 100)
    wait_for("the popup does not play", lambda: seen("a", "/audio?is=playing"))
    wait_title("opener")
    wait_for("the tab is still there", lambda: tabs() == 1)
    app.start_anew()


def test_changes_the_look_of_a_site():
    app.start_anew()
    app.press("sidebar")
    time.sleep(0.5)
    app.press("new tab")
    time.sleep(1)
    app.enter("change the look", suggestion=True)
    time.sleep(1)
    app.screenshot("boost")
    # The keyboard starts at the first choice, which turns light and dark around.
    app.script("key code 49") if MAC else app.key("space")
    time.sleep(0.3)
    app.script("key code 36") if MAC else app.key("Return")
    boosts = lambda: json.loads(saved("boosts.json") or "{}")
    wait_for("the look was not saved", lambda: boosts().get(f"a.{DOMAIN}", {}).get("invert"))
    time.sleep(1)
    app.screenshot("boosted")
    app.stop()
    boost = {"css": ".banner { display: none }", "js": "fetch('/boosted')"}
    (app.profile / "boosts.json").write_text(json.dumps({f"a.{DOMAIN}": boost}))
    # It does not depend on the ad blocker.
    (app.profile / "adblock.json").write_text('{"enabled": false, "allowed_sites": []}')
    app.start(url("a", "changed"))
    wait_title("changed probe=undefined plain=block ads=0 banner=none")
    wait_for("the script of the boost did not run", lambda: seen("a", "/boosted"))
    app.go(url("b", "original"))
    wait_title("original probe=undefined plain=block ads=0 banner=block")
    check_no("b", "/boosted")
    app.start_anew()
