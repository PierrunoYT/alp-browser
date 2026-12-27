# Copyright (C) 2026 PierrunoYT
# SPDX-License-Identifier: GPL-3.0-or-later
# Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

"""The ad blocker, and the history around it."""

from .driver import *


def test_blocks_ads_and_counts_them():
    app.go(url("a", "news", ads=3))
    wait_title("news probe=true plain=none ads=0")
    check_no("ads")
    if MAC:
        wait_for("the shield does not show 3", lambda: "3 blocked" in app.shield(), 30)
    app.go(url("a", "calm"))
    wait_title("calm")
    if MAC:
        wait_for("the shield still shows a number", lambda: app.shield() == "Block ads on this site", 30)


def test_hides_elements_from_the_first_page_on():
    app.start_anew()
    app.press("new tab")
    wait_title("New tab")
    app.go(url("a", "first"))
    wait_title("first probe=true plain=none")
    app.go(url("b", "trusted"))
    wait_title("trusted probe=true plain=none")
    app.click_shield()
    wait_title("trusted probe=undefined plain=block")
    # The page before has other rules.
    app.go(url("a", "second"))
    wait_title("second probe=true plain=none")
    app.go(url("b", "third"))
    wait_title("third probe=undefined plain=block")
    app.press("back")
    wait_title("second probe=true plain=none")
    app.press("forward")
    wait_title("third probe=undefined plain=block")
    # The other tests need the rules on this site.
    app.click_shield()
    wait_title("third probe=true plain=none")


def test_blocks_ads_on_the_first_page_after_the_start():
    app.start_anew()
    app.go(url("a", "kept", ads=3))
    wait_title("kept probe=true plain=none ads=0")
    app.stop()
    requests.clear()
    app.start()
    # Until the page loads, its title comes from the last time.
    wait_for("the page did not load again", lambda: seen("a", "/kept"))
    check_no("ads")
    wait_title("kept probe=true plain=none ads=0")


def test_blocks_ads_for_a_popup_and_its_opener_apart():
    app.start_anew()
    app.go(url("b", "allowed"))
    wait_title("allowed probe=true plain=none")
    app.click_shield()
    wait_title("allowed probe=undefined plain=block")
    # On Linux, WebKit has to compile the rules again.
    time.sleep(2)
    active, allowed = "probe=true plain=none", "probe=undefined plain=block"
    for opener, popup in (("a", "b"), ("b", "a")):
        with_ads, without_ads = ("popup", "opener") if popup == "b" else ("opener", "popup")
        app.go(url(opener, "opener", popup=url(popup, "popup", more=1), more=1))
        wait_title("opener " + (allowed if opener == "b" else active))
        app.click_page()
        wait_title("popup " + (allowed if popup == "b" else active))
        requests.clear()
        wait_for(f"the ads of the {with_ads} are blocked", lambda: seen("ads", with_ads))
        time.sleep(1)
        check_no("ads", without_ads)
        app.press("close tab")
        wait_title("opener")
        requests.clear()
        if with_ads == "opener":
            wait_for("the ads of the opener are blocked now", lambda: seen("ads", "opener"))
        else:
            time.sleep(1)
            check_no("ads", "opener")
    app.start_anew()


def test_hides_nothing_because_of_exceptions():
    # The exception for another site must not hide the banner on this one.
    app.go(url("a", "harmless"))
    wait_title("harmless probe=true plain=none ads=0 banner=block")


def test_shows_a_notice_and_goes_past_it():
    app.go(url("a", "one"))
    wait_title("one")
    app.go(url("bad", "x"))
    wait_title("Page blocked")
    if MAC:
        wait_for("the shield does not show 1", lambda: "1 blocked" in app.shield(), 30)
    app.press("back")
    wait_title("one")
    app.go(url("bad", "y"))
    wait_title("Page blocked")
    app.go(url("b", "two"))
    wait_title("two")
    for key, name in (("back", "one"), ("forward", "two"), ("back", "one")):
        app.press(key)
        if WINDOWS:
            # WebView2 keeps the notice between these pages.
            wait_title("Page blocked")
            app.press(key)
        wait_title(name)
    check_no("bad")


def test_shows_the_notice_for_links_and_redirects():
    app.go(url("a", "start", link=url("bad", "x")))
    wait_title("start")
    app.click_page()
    wait_title("Page blocked")
    app.press("back")
    wait_title("start")
    # The server of the first address decides where this goes, so it is too late to keep it from answering.
    app.go(url("b", "redirect", to=url("bad", "y")))
    wait_title("Page blocked")
    app.press("reload")
    time.sleep(1)
    wait_title("Page blocked")
    app.press("back")
    wait_title("start")


def test_shows_an_error_for_a_missing_server():
    app.go(url("a", "before"))
    wait_title("before")
    # Nobody listens at this port.
    app.go(f"http://b.{DOMAIN}:{PORT + 1}/missing")
    wait_title(f"b.{DOMAIN}")
    time.sleep(1)
    check("missing" not in saved("history.jsonl"), "the history has a page that did not open")
    app.press("back")
    wait_title("before")


def test_reloads_without_the_cache():
    # On macOS, the cache may still have the script from another run of this test.
    app.go(url("a", "one", cached=1))
    wait_title("one")
    requests.clear()
    app.go(url("a", "two", cached=1))
    wait_title("two")
    check_no("a", "/cached.js")
    app.press("reload without cache")
    wait_for("the script came from the cache", lambda: seen("a", "/cached.js"))
    check(len(seen("a", "/two")) == 2, "the page did not load again")
    wait_title("two")
    if not MAC:
        requests.clear()
        app.key("ctrl+F5")
        wait_for("the script came from the cache", lambda: seen("a", "/cached.js"))
        wait_title("two")


def test_keeps_its_scripts_for_a_page_that_is_loading():
    app.start_anew()
    app.press("new tab")
    wait_title("New tab")
    app.go(url("shop", "other"))
    wait_title("other probe=undefined plain=none")
    slow = url("b", "slow", late=8)
    for opener, place in ({"link": slow}, "first tab"), ({"popup": slow}, "last tab"):
        app.press("first tab")
        app.go(url("a", "opener", **opener))
        wait_title("opener")
        requests.clear()
        app.click_page()
        wait_for("the page does not load", lambda: seen("b", "/slow"))
        time.sleep(0.5)
        # Changes the scripts of all tabs.
        app.press("second tab")
        wait_title("other")
        app.click_shield()
        wait_title("other probe=undefined plain=" + ("block" if "link" in opener else "none"))
        app.press(place)
        wait_title("slow probe=true plain=none")
    app.start_anew()


def test_opens_a_blocked_page_with_the_shield():
    app.go(url("bad", "trusted"))
    wait_title("Page blocked")
    app.click_shield()
    wait_title("trusted probe=undefined plain=block")
    wait_for("the page is not in the history", lambda: url("bad", "trusted") in saved("history.jsonl"))
    app.click_shield()
    wait_title("Page blocked")


def test_cleans_a_typed_address():
    app.go(url("a", "before"))
    wait_title("before")
    app.go(url("shop", "item", a=1, utm=2))
    wait_title("item")
    check(seen("shop", "/item?a=1"), "the rest of the address is missing")
    check_no("shop", "utm")
    app.press("back")
    wait_title("before")
    app.press("forward")
    wait_title("item")


def test_cleans_the_address_of_a_link():
    app.go(url("a", "links", link=url("shop", "deal", utm=1, a=2)))
    wait_title("links")
    app.click_page()
    wait_title("deal")
    check_no("shop", "utm")
    check(f"a.{DOMAIN}" in seen("shop", "/deal")[0][3], "the site did not learn where the visit comes from")
    app.press("back")
    wait_title("links")


def test_cleans_the_address_of_a_new_tab():
    offer = url("shop", "offer", utm=1)
    for opener in ({"link": offer, "target": "_blank"}, {"popup": offer}):
        app.go(url("a", "opener", **opener))
        wait_title("opener")
        app.click_page()
        wait_title("offer")
        check_no("shop", "utm")
        app.press("close tab")
        wait_title("opener")


def test_cleans_the_address_of_a_background_tab():
    link = url("shop", "behind", utm=1)
    for click in (app.click_with_command, app.click_with_middle):
        # In a frame, too, the link gets a tab.
        for name, content in (("opener", {"link": link}), ("outer", {"frame": url("b", "inner", link=link)})):
            app.go(url("a", name, **content))
            wait_title(name)
            app.click_page(click)
            wait_title("behind")
            check_no("shop", "utm")
            app.press("close tab")
            wait_title(name)


def test_keeps_popups_connected():
    if not WINDOWS:
        # Only on Windows, Alp has to load the first page of some popups again.
        return
    for host, name in (("b", "friend"), ("shop", "cleaned")):
        app.go(url("a", "host", popup=url(host, name, talk=1, utm=1)))
        wait_title("host")
        app.click_page()
        wait_title(name)
        wait_for("the popup could not reach its opener", lambda: seen("a", f"/heard?{name}"))
        wait_for("the opener could not reach the popup", lambda: seen(host, "/heard?answer"))
        app.press("close tab")
        wait_title("host")
    check_no("shop", "utm")
    for host in ("b", "shop"):
        sent.clear()
        app.go(url("a", "form", form=url(host, "sent", utm=1), target="_blank"))
        wait_title("form")
        app.click_page()
        wait_title("sent")
        check([request[1] for request in seen(host, "/sent")] == ["POST"], "the form was not sent once")
        check(sent == [b"field=kept"], f"the form sent {sent}")
        app.press("close tab")
        wait_title("form")
    # WebView2 would load the first page without asking.
    for trap in ({"popup": url("bad", "popup")}, {"link": url("bad", "link"), "target": "_blank"}):
        app.go(url("a", "trap", **trap))
        wait_title("trap")
        app.click_page()
        wait_title("Page blocked")
        check_no("bad")
        app.press("close tab")
        wait_title("trap")


def test_leaves_frames_and_forms_alone():
    inner = url("b", "inner", link=url("shop", "framed", utm=1))
    app.go(url("a", "outer", frame=inner))
    wait_title("outer")
    app.click_page()
    wait_for("the link in the frame did not open", lambda: seen("shop", "/framed"))
    time.sleep(1)
    check(app.title().startswith("outer"), "the link in the frame replaced the page")
    app.go(url("a", "form", form=url("shop", "sent", utm=1)))
    wait_title("form")
    app.click_page()
    wait_title("sent")
    check(seen("shop", "/sent")[0][1] == "POST", "the form was not sent")


def test_runs_scripts_on_the_page_of_a_link():
    app.go(url("a", "from", link=url("b", "to")))
    wait_title("from probe=true")
    app.click_page()
    wait_title("to probe=true plain=none")
    app.press("back")
    wait_title("from")
