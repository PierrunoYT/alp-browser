  // Copyright (C) 2026 PierrunoYT
  // SPDX-License-Identifier: GPL-3.0-or-later
  // Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

  // Messages, and what the buttons, fields and keys of the toolbar do.
  window.noteFullscreen = site => {
    $("fullscreen").hidden = site === null;
    $("fullscreen").textContent = `${site} is in fullscreen. Press Esc to leave.`;
  };

  let noticeTimer;
  window.notify = text => {
    const notice = $("notice");
    notice.textContent = notice.title = text;
    notice.hidden = false;
    clearTimeout(noticeTimer);
    noticeTimer = setTimeout(() => { notice.hidden = true; }, 6000);
  };

  $("new").title = hint("New tab", "Ctrl+T", "⌘T");
  // In the sidebar, this opens the command bar, which closes when it loses the keyboard.
  $("new").onmousedown = event => { if (state.sidebar !== null) event.preventDefault(); };
  $("back").title = hint("Back", "Alt+Left", "⌘[");
  $("forward").title = hint("Forward", "Alt+Right", "⌘]");
  $("lists").title = "Bookmarks, history, ad blocking and settings";
  $("settings").title = hint("Settings", "Ctrl+,", "⌘,");
  $("bookmarks").title = hint("Bookmarks", "Ctrl+Shift+O", "⌥⌘B");
  $("history").title = hint("History", "Ctrl+H", "⌘Y");
  $("downloads").title = hint("Downloads", "Ctrl+J", "⌥⌘L");

  $("previous").title = hint("Previous match", "Shift+F3", "⇧⌘G");
  $("next").title = hint("Next match", "F3", "⌘G");
  $("needle").oninput = () => find(false, false);
  $("previous").onclick = () => find(true, true);
  $("next").onclick = () => find(false, true);
  $("stop").onclick = closeFind;
  $("find").onsubmit = event => event.preventDefault();
  $("find").onkeydown = event => {
    if (event.key === "Escape") closeFind();
    else if (event.key === "Enter" && event.target === $("needle")) find(event.shiftKey, true);
  };

  $("openWindow").title = hint("New window", "Ctrl+N", "⌘N");
  $("openWindow").onclick = () => send("newWindow");
  $("openPrivate").title = hint("New private window", "Ctrl+Shift+N", "⇧⌘N");
  $("openPrivate").onclick = () => send("newPrivateWindow");
  $("update").onclick = $("install").onclick = () => send("installNewVersion");
  $("checkNow").onclick = () => send("checkNow");
  $("watch-video").onclick = () => send("openInNewTab", "https://alpbrowser.com/#video");
  $("from-arc").onclick = () => send("openInNewTab", "https://alpbrowser.com/arc/");
  $("checkVersion").onchange = event => send("checkVersion", event.target.checked);
  $("restoreTabs").onchange = event => send("restoreTabs", event.target.checked);
  $("bookmarksBar").onchange = event => send("showBookmarksBar", event.target.checked);
  $("sidebar").onchange = event => send("showSidebar", event.target.checked);
  $("archiveAfter").onchange = event => send("archiveAfter", Number(event.target.value) || null);
  $("smallWindows").onchange = event => send("useSmallWindows", event.target.checked);
  $("smallWindowAnywhere").onchange = event => send("openSmallAnywhere", event.target.checked);
  $("openSmall").onclick = () => send("newSmallWindow");
  $("keep-peek").onclick = () => send("keepPeek");
  $("split-peek").onclick = () => send("splitPeek");
  $("close-peek").onclick = () => send("closeActiveTab");
  $("close-peek").title = hint("Close this preview", "Ctrl+W", "⌘W");
  $("main").onclick = () => send("moveToMain", null);
  // Alp adds what such an address contains, in place of loading it again.
  $("add-shared").onclick = () => send("navigate", state.url);
  $("sidebar").parentElement.title = hint("Show or hide the sidebar", "Ctrl+Shift+L", "⇧⌘L");
  const edge = $("edge");
  edge.onpointerdown = event => {
    if (event.button !== 0) return;
    edge.setPointerCapture(event.pointerId);
    edge.classList.add("dragged");
    grabbed = state.sidebar - event.clientX;
  };
  // How far the edge is from the mouse.
  let grabbed = 0;
  edge.onpointermove = event => {
    if (edge.hasPointerCapture(event.pointerId)) send("resizeSidebar", { width: Math.max(0, event.clientX + grabbed), done: false });
  };
  edge.onlostpointercapture = () => {
    edge.classList.remove("dragged");
    send("resizeSidebar", { width: state.sidebar, done: true });
  };
  $("becomeDefault").onclick = () => send("becomeDefaultBrowser");
  $("export").onclick = () => send("exportBookmarks");
  $("share-devices").onsubmit = event => {
    event.preventDefault();
    send("shareWithDevices", { folder: $("sync-folder").value, password: $("sync-password").value });
  };
  $("stop-sharing").onclick = () => send("stopSharing");
  window.showDevices = ({ folder, problem }) => {
    $("share-devices").hidden = folder !== null;
    $("stop-sharing").hidden = folder === null;
    if (folder !== null) $("sync-password").value = "";
    $("sync-state").textContent = problem ?? (folder === null ? "" : `Shares through ${folder}`);
  };
  window.showBrowsers = browsers => {
    $("other-browsers").hidden = !browsers.length;
    $("other-browsers").lastElementChild.replaceChildren(...browsers.map(({ id, name }) => {
      const button = document.createElement("button");
      button.className = "text";
      button.textContent = name;
      button.onclick = () => send("importFrom", id);
      return button;
    }));
  };
  $("show-welcome").onclick = () => send("togglePanel", "welcome");
  $("import").onclick = () => $("file").click();
  $("file").onchange = async event => {
    const [file] = event.target.files;
    if (!file) return;
    // Choosing the same file again has to count as a change.
    event.target.value = "";
    if (file.size > 20_000_000) return window.notify("This file is too large");
    const bytes = await file.arrayBuffer();
    let text;
    try {
      text = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
    } catch {
      // Very old browsers did not use Unicode.
      text = new TextDecoder("windows-1252").decode(bytes);
    }
    const page = new DOMParser().parseFromString(text, "text/html");
    const links = [...page.querySelectorAll("a[href]")];
    send("importBookmarks", links.map(link => ({ title: link.textContent, url: link.getAttribute("href") })));
  };
  $("new").onpointerdown = () => send("pressNewTab");
  $("new").onclick = () => send("clickNewTab");
  $("back").onclick = () => send("back");
  $("forward").onclick = () => send("forward");
  $("reload").onclick = event => send(event.currentTarget.dataset.command);
  $("star").onclick = () => send("toggleBookmark");
  $("shield").onclick = () => send("toggleBlocking");
  $("site").onclick = () => send("showSiteMenu");
  $("developer").title = hint("Developer tools", "F12", "⌥⌘I");
  $("developer").onclick = () => send("showDeveloperTools");
  $("zoom").onclick = () => send("zoomReset");
  $("save").onclick = () => {
    // The answer may have more rules, from another window. Without an answer, they are not saved.
    sentRules = $("rules").value;
    send("setRules", { known: savedRules, rules: sentRules });
  };
  $("add").onsubmit = event => {
    event.preventDefault();
    send("addList", $("list").value);
  };
  $("enable").onclick = () => { send("enableBlocking", !state.blocking_enabled); window.refreshPanel(); };
  $("lists").onclick = () => send("togglePanel", shownPanel ?? "bookmarks");
  for (const name in panels) $(name).onclick = () => { if (name !== shownPanel) send("togglePanel", name); };
  $("close").onclick = () => send("hidePanel");
  $("search").oninput = window.refreshPanel;
  // Text fields undo what was typed.
  document.addEventListener("keydown", event => {
    const undoes = event.key.toLowerCase() === "z" && (event.ctrlKey || event.metaKey) && !event.shiftKey && !event.altKey;
    if (!undoes || event.target.closest("input, textarea")) return;
    event.preventDefault();
    send("undo");
  });
  // Not only in the panel, as the keyboard is nowhere after a click on its text, or when its button is gone.
  document.addEventListener("keydown", event => {
    if (event.key !== "Escape" || $("panel").hidden || drag?.moving || endsSelection(event)) return;
    const unsaved = event.target === $("rules") && $("rules").value !== savedRules;
    // The others have their own use for this key.
    if (unsaved || event.target.closest("#field, #find, #space, #tab-form")) return;
    if ($("periods").hidden) return send("hidePanel");
    askToClear(false);
    $("clear").focus();
  });
  $("field").onsubmit = event => {
    event.preventDefault();
    const chosen = chosenSuggestion();
    // The user may have changed the address of the suggestion.
    const tab = chosen?.dataset.url === address.value ? chosen.dataset.tab : undefined;
    if (address.value.trim()) openAddress(address.value, tab);
  };
  function openAddress(text, tab) {
    if (tab == null) {
      address.value = text;
      send("navigate", text);
    } else {
      send("switchToTab", Number(tab));
    }
    address.blur();
  }
  address.oninput = () => { typed = address.value; offeredSearch = null; send("suggest", typed); };
  address.onfocus = () => {
    if (state && `https://${address.value}` === state.url) { showUrl(); address.select(); }
  };
  address.onblur = () => {
    // The page on screen must not keep the address of a suggestion that the user did not open.
    if (chosenSuggestion()) address.value = typed;
    showSuggestions([]);
    if (state && address.value === state.url) showUrl();
  };
  address.onkeydown = event => {
    if (event.key === "Escape") {
      showSuggestions([]);
      showUrl();
      address.select();
    } else if (!suggestions.hidden && (event.key === "ArrowDown" || event.key === "ArrowUp")) {
      event.preventDefault();
      moveSuggestion(event.key === "ArrowDown" ? 1 : -1);
    } else if (event.key === "Tab" && !event.shiftKey && offeredSearch && !chosenSuggestion()) {
      event.preventDefault();
      chooseSearch();
    }
  };
  // A first click selects the whole address, as in other browsers.
  address.onmousedown = event => {
    if (event.button === 0 && document.activeElement !== address) {
      event.preventDefault();
      window.focusAddress();
    }
  };
  $("tabs").onwheel = $("favorites").onwheel = event => { event.currentTarget.scrollLeft += event.deltaY; };
  $("tabs").onkeydown = event => {
    const all = [...$("tabs").querySelectorAll(".tab, .folder, .pull")].filter(item => !item.hidden && !item.disabled);
    const index = all.indexOf(event.target);
    if (index < 0) return;
    const next = {
      ArrowLeft: index - 1, ArrowUp: index - 1, ArrowRight: index + 1, ArrowDown: index + 1, Home: 0, End: -1,
    }[event.key];
    if (next !== undefined) all.at(next % all.length).focus();
    else if (event.key === "Enter" || event.key === " ") {
      // With Ctrl or Shift, this selects several tabs, as with the mouse.
      const { ctrlKey, metaKey, shiftKey } = event;
      event.target.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, ctrlKey, metaKey, shiftKey }));
    }
    else return;
    event.preventDefault();
  };
  // The menu is meant for web pages, but text fields need it for copy and paste.
  oncontextmenu = ondragover = ondrop = event => {
    const holdsText = "textarea, input:not([type=checkbox], [type=radio], [type=range], [type=file])";
    if (!event.target.matches?.(holdsText)) event.preventDefault();
  };
  // The command bar closes when the user goes on here.
  window.addEventListener("focus", () => send("toolbarFocused"));
