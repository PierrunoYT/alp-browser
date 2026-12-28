# Copyright (C) 2026 PierrunoYT
# SPDX-License-Identifier: GPL-3.0-or-later
# Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

"""The calendar, notes and the language model."""

from .driver import *


def test_shows_the_next_event():
    app.start_anew()
    app.stop()
    requests.clear()
    (app.profile / "calendar.txt").write_text(f"{LOCAL}/calendar.ics")
    (app.profile / "settings.json").write_text('{"sidebar": true, "check_version": false}')
    app.start()
    wait_title("home")
    wait_for("Alp did not ask for the calendar", lambda: seen("127", "/calendar.ics"))
    time.sleep(2)
    app.screenshot("event")
    # The event is above the spaces, and its button to join is left of the one that hides it.
    left, top, _, height = app.bounds()
    app.click(left + 176, top + height - 71)
    # Alp saves the address before the site answers.
    wait_for("the call did not open", lambda: MEETING in saved("session.json"))
    app.start_anew()


def test_shows_the_next_events_of_a_tab():
    app.start_anew()
    app.stop()
    requests.clear()
    (app.profile / "calendar.txt").write_text(f"{LOCAL}/calendar.ics")
    # Its page does not load before the user goes there.
    calendar = "https://calendar.google.com/calendar/u/0/r"
    tabs = [{"url": calendar, "title": "Calendar", "pinned": True, "home": calendar, "used": int(time.time()) - 7200},
            {"url": url("a", "home", blur=1), "title": "home"}]
    (app.profile / "session.json").write_text(json.dumps({"tabs": tabs, "active": 1}))
    app.start()
    wait_title("home")
    app.focus()
    left, top, *_ = app.bounds()
    app.rest_on(left + 700, top + 500)
    time.sleep(3)
    check(not seen("127", "/calendar.ics"), "Alp asked for the calendar before the mouse was on the tab")
    # The lower edge of the card is on the page.
    look = lambda: app.pixels(left + 10, top + TITLE_BAR + TOOLBAR + 2, 40)[0]
    empty = look()
    requests[:] = [request for request in requests if "/blurred" not in request[2]]
    app.rest_on(left + 6 + 22, top + TITLE_BAR + 22)
    wait_for("Alp did not ask for the calendar", lambda: seen("127", "/calendar.ics"))
    wait_for("there is no card", lambda: look() != empty)
    time.sleep(1)
    app.screenshot("card_with_events")
    check(not seen("a", "/blurred"), "the page has lost the keyboard")
    app.rest_on(left + 700, top + 500)
    wait_for("the card is still there", lambda: look() == empty)
    app.start_anew()


def notes():
    """The notes by their title."""
    files = (app.profile / "notes").glob("*.json")
    return {note["title"]: note for note in (json.loads(saved(f"notes/{file.name}")) for file in files)}


def type_text(text):
    app.script(f'keystroke "{text}"') if MAC else app.type(text)


def test_keeps_notes():
    app.start_anew()
    app.press("sidebar")
    time.sleep(0.5)
    app.press("new tab")
    time.sleep(1)
    app.enter("new note", suggestion=True)
    wait_for("there is no new note", notes)
    time.sleep(1)
    type_text("Ferrets")
    wait_for("the title was not saved", lambda: "Ferrets" in notes())
    app.screenshot("note")
    app.press("new tab")
    time.sleep(1)
    app.enter("new note with this", suggestion=True)
    wait_for("there is no second note", lambda: len(notes()) == 2)
    [other] = [note for title, note in notes().items() if title != "Ferrets"]
    check([item.get("url") for item in other["items"]] == [url("a", "home")], f"the note has {other['items']}")
    # Closing the last tab closes the window, but not before the note is saved.
    app.start_anew()
    app.press("sidebar")
    app.open_with_command_bar("new note", suggestion=True)
    wait_for("there is no new note", notes)
    time.sleep(1)
    type_text("Last")
    app.press("close tab")
    wait_for("Alp is still running", lambda: app.process.poll() is not None)
    check("Last" in notes(), f"the end of the note is lost: {list(notes())}")
    check(json.loads(saved("session.json"))["tabs"] == [], "the closed tab would come back")
    app.start_anew()


def test_keeps_what_comes_late_for_a_note():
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
    type_text("Ferrets")
    wait_for("the title was not saved", lambda: "Ferrets" in notes())
    # Another window changes the note, and the user goes on with a new one right after the last letter.
    [file] = (app.profile / "notes").glob("*.json")
    file.write_text(json.dumps({**notes()["Ferrets"], "title": "Other"}))
    type_text("7")
    app.press("own")
    wait_for("a text is lost", lambda: sorted(notes()) == ["", "Ferrets7", "Other"])
    time.sleep(1)
    # Alp needs a moment for this picture.
    picture = app.home / "large.png"
    write_large_picture(picture, 6000, 4000)
    kinds = lambda title: [item["kind"] for item in notes().get(title, {"items": []})["items"]]
    type_text("First")
    app.add_picture_to_note(picture)
    app.press("own")
    wait_for("the picture is not in its note", lambda: kinds("First") == ["picture"])
    time.sleep(1)
    type_text("Last")
    app.add_picture_to_note(picture)
    app.press("close tab")
    wait_for("Alp is still running", lambda: app.process.poll() is not None)
    check(kinds("Last") == ["picture"], f"the picture is lost: {list(notes())}")
    check(len(notes()) == 4, f"there are other notes: {list(notes())}")
    app.start_anew()


def test_adds_only_the_shown_version_of_an_extension():
    if not WINDOWS:
        return
    app.start_anew()
    app.stop()
    ferret, folder = "abcdefgh" * 4, app.profile / "extensions"
    new = folder / f"{ferret}.new"
    new.mkdir(parents=True)

    def offer(version):
        """Puts a version there as if Alp had just downloaded it."""
        script = {"matches": [f"http://a.{DOMAIN}/*"], "js": ["ferret.js"]}
        manifest = {"manifest_version": 3, "name": "Ferret", "version": version, "content_scripts": [script]}
        (new / "ferret.js").write_text(f"fetch('/ferret?{version}')")
        (new / "manifest.json").write_text(json.dumps(manifest))

    offer("1")
    known = {"id": ferret, "store": "chrome", "accepted": False, "enabled": False, "running": None}
    # As if Alp had just looked for new versions.
    kept = {"extensions": [known], "gone": [], "checked": int(time.time())}
    (folder / "list.json").write_text(json.dumps(kept))
    app.start()
    wait_title("home")
    app.focus()
    app.press("settings")
    time.sleep(2)
    app.screenshot("extension")
    offer("2")
    left, top, width, _ = app.bounds()
    # The list of extensions is at the top now. The button is left of the one that cancels.
    add = (left + width - 208, top + 231)
    app.click(*add)
    time.sleep(1)
    app.screenshot("extension_offer")
    known = json.loads(saved("extensions/list.json"))["extensions"]
    check([one["accepted"] for one in known] == [False], "Alp has added a version that the user has not seen")
    app.click(*add)
    wait_for("the extension does not run", lambda: json.loads(saved("extensions/list.json"))["extensions"][0]["running"])
    app.screenshot("extension_added")
    requests.clear()
    app.go(url("a", "visited"))
    wait_title("visited")
    wait_for("the script of the extension did not run", lambda: seen("a", "/ferret?2"))
    app.start_anew()


def test_names_a_tab_with_a_language_model():
    app.start_anew()
    app.stop()
    sent.clear()
    model = {"address": f"{LOCAL}/v1", "name": "ferret-1", "key": MODEL_KEY}
    (app.profile / "ai.json").write_text(json.dumps(model))
    (app.profile / "settings.json").write_text('{"sidebar": true, "check_version": false}')
    app.start()
    wait_title("home")
    app.focus()
    time.sleep(1)
    check(not sent, "Alp asked the model by itself")
    app.press("new tab")
    time.sleep(1)
    app.enter("find a short name", suggestion=True)
    names = lambda: [tab.get("name") for tab in json.loads(saved("session.json"))["tabs"]]
    wait_for("the tab has no name", lambda: names() == ["Red ferret"])
    [question] = sent
    check(json.loads(question)["model"] == "ferret-1", "another model was asked")
    # The rest of the address could contain secrets.
    check(b"/home" not in question, f"the model learned the address: {question}")
    sent.clear()
    app.go(url("a", "asked", token="ferret-secret"))
    wait_title("asked")
    app.press("new tab")
    time.sleep(1)
    app.enter("ask about this page", suggestion=True)
    time.sleep(1)
    app.enter("What is this?")
    wait_for("the model got no question", lambda: sent)
    app.screenshot("question")
    [question] = sent
    check(b"What is this?" in question and b"Site: a." in question, f"the model got {question}")
    check(b"ferret-secret" not in question, f"the model learned the address: {question}")
    # A question that has nothing to do with the page goes there alone.
    sent.clear()
    app.press("new tab")
    time.sleep(1)
    app.enter("why is snow white?", suggestion=True)
    wait_for("the model got no question from the command bar", lambda: sent)
    [question] = sent
    check(b"why is snow white?" in question and b"Site:" not in question, f"the model got {question}")
    time.sleep(1)
    app.screenshot("question_without_page")
    # WebView2 makes a title from the address for a page without one.
    app.go(url("a", "untitled", untitled=1, token="ferret-secret"))
    wait_for("the page did not open", lambda: seen("a", "/untitled"))
    time.sleep(1)
    sent.clear()
    delays.append(10)
    app.press("new tab")
    time.sleep(1)
    app.enter("find a short name", suggestion=True)
    wait_for("the model got no question", lambda: sent)
    # Meanwhile, a question has to wait, and stays in its field.
    app.press("new tab")
    time.sleep(1)
    app.enter("ask about this page", suggestion=True)
    time.sleep(1)
    app.enter("Why red?")
    time.sleep(1)
    app.screenshot("busy")
    check(delays and len(sent) == 1, f"the model got {sent}")
    wait_for("the model does not answer", lambda: not delays)
    time.sleep(1)
    app.script("key code 36") if MAC else app.key("Return")
    wait_for("the question is lost", lambda: len(sent) == 2)
    check(b"Why red?" in sent[1], f"the model got {sent}")
    check(not any(b"ferret-secret" in question for question in sent), f"the model learned the address: {sent}")
    for name in ("one", "two"):
        app.open_with_command_bar(url("a", name))
        wait_title(name)
    app.stop()
    sent.clear()
    app.start()
    wait_title("two")
    app.focus()
    time.sleep(1)
    # The pages of the other tabs have not loaded since the start.
    app.press("new tab")
    time.sleep(1)
    app.enter("sort open tabs", suggestion=True)
    wait_for("the model does not sort the tabs", lambda: sent)
    check(b"3. " in sent[0], f"the model does not know all tabs: {sent}")
    app.start_anew()
