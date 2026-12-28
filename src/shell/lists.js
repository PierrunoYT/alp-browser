  // Copyright (C) 2026 PierrunoYT
  // SPDX-License-Identifier: GPL-3.0-or-later
  // Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

  // The lists: bookmarks, history, downloads, captures and more, and the rules of the ad blocker.
  // Makes a button that only sends its command when it is clicked twice.
  function askTwice(id, text, question, command) {
    let timer;
    return function show(ask) {
      clearTimeout(timer);
      $(id).textContent = ask ? question : text;
      if (ask) timer = setTimeout(show, 4000, false);
      $(id).onclick = () => {
        show(!ask);
        if (ask) command();
      };
    };
  }
  // Offers what to clear in place of the search field, or shows that again.
  function askToClear(ask) {
    $("periods").hidden = !ask;
    $("clear").hidden = ask || shownPanel !== "history";
    $("search").hidden = ask || ["settings", "boost", "ask"].includes(shownPanel);
  }
  $("clear").onclick = () => { askToClear(true); $("periods").firstElementChild.focus(); };
  $("periods").onclick = event => {
    const choice = event.target.closest("button");
    if (!choice) return;
    send("clearHistory", { hours: Number(choice.dataset.hours) || null });
    $("search").value = "";
    askToClear(false);
    $("search").focus();
  };
  const askToForget = askTwice("forget", "Delete cookies and site data", "Click again to delete all", () => send("clearSiteData"));

  const dates = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });
  // Asks for one picture after the other, so that a long list stays quick.
  let wantedPreviews = [];
  function nextPreview() {
    if (shownPanel === "captures" && wantedPreviews.length) send("showPreview", wantedPreviews[0]);
  }
  window.showPreview = ({ path, picture }) => {
    if (wantedPreviews[0] !== path) return;
    wantedPreviews.shift();
    const image = [...$("items").querySelectorAll("img")].find(image => image.dataset.path === path);
    if (image && picture) image.src = picture;
    nextPreview();
  };

  function createItem({ title, url, time, note, first_name = null, waiting, tab = null }) {
    const item = document.createElement("li");
    const open = document.createElement("button");
    open.className = "open";
    open.title = url;
    const was = first_name && `Was ${first_name}`;
    const lines = [title || url, [note, was, time && dates.format(time * 1000), url].filter(Boolean).join(" · ")];
    for (const text of new Set(lines)) {
      const line = document.createElement("span");
      line.textContent = text;
      open.append(line);
    }
    if (waiting) {
      // There is no file to show yet.
      open.disabled = true;
    } else if (shownPanel === "downloads") {
      open.title = `Show in folder: ${url}`;
      open.onclick = () => send("showDownload", url);
    } else if (shownPanel === "archive") {
      open.onclick = () => send("openArchived", url);
    } else if (shownPanel === "captures") {
      open.onclick = () => send("openCapture", url);
    } else if (shownPanel === "notes") {
      open.title = title;
      open.lastChild.textContent = [dates.format(time * 1000), note].filter(Boolean).join(" · ");
      open.onclick = () => send("showNote", url);
    } else if (tab !== null) {
      open.onclick = () => send("selectTab", tab);
    } else {
      opensPage(open, url);
    }
    const remove = document.createElement("button");
    remove.title = remove.ariaLabel = waiting ? "Delete" : "Remove";
    remove.innerHTML = '<svg viewBox="0 0 16 16"><path d="m4 4 8 8M12 4l-8 8"/></svg>';
    if (tab !== null) remove.title = remove.ariaLabel = "Close tab";
    remove.onclick = () => {
      if (shownPanel === "notes" && !remove.classList.contains("text")) {
        // There is no way back.
        remove.className = "text";
        remove.title = remove.ariaLabel = remove.textContent = "Delete note?";
        remove.onblur = () => window.refreshPanel();
        return;
      }
      remove.onblur = null;
      if (shownPanel === "notes") return send("deleteNote", url);
      if (tab !== null) send("closeTab", tab); else send("removeItem", url);
      const next = (item.nextSibling ?? item.previousSibling)?.lastChild;
      item.remove();
      if (next) next.focus(); else { $("search").focus(); showEmpty(); }
    };
    item.append(open);
    if (shownPanel === "captures") {
      const image = document.createElement("img");
      image.alt = "";
      image.dataset.path = url;
      image.onclick = open.onclick;
      item.prepend(image);
      const folder = document.createElement("button");
      folder.title = folder.ariaLabel = "Show in folder";
      folder.innerHTML = '<svg viewBox="0 0 16 16"><path d="M2 4h4l1.500 2H14v7H2z"/></svg>';
      folder.onclick = () => send("showDownload", url);
      if (url.endsWith(".png")) {
        const add = document.createElement("button");
        add.title = add.ariaLabel = "New note with this picture";
        add.innerHTML = '<svg viewBox="0 0 16 16"><path d="M3 2.500h10v7L9.500 13.500H3zM13 9.500H9.500v4M8 5v4M6 7h4"/></svg>';
        add.onclick = () => send("addNoteWithCapture", url);
        item.append(add);
      }
      // Alp does not delete files of the user.
      item.append(folder);
      return item;
    }
    if (shownPanel === "bookmarks") {
      const rename = document.createElement("button");
      rename.title = rename.ariaLabel = "Rename";
      rename.innerHTML = '<svg viewBox="0 0 16 16"><path d="M3 13l.7-3L11 2.700l2.300 2.300L6 12.300z"/></svg>';
      // A second click saves the title. Without this, the field would lose the keyboard and close before.
      rename.onmousedown = event => { if (!open.isConnected) event.preventDefault(); };
      rename.onclick = () => { if (open.isConnected) renameItem(open, url); else item.firstChild.blur(); };
      item.append(rename);
    }
    if (waiting) {
      const keep = document.createElement("button");
      keep.className = "text";
      keep.textContent = "Keep";
      keep.onclick = () => send("keepDownload", url);
      item.append(keep);
    }
    if (first_name) {
      const undo = document.createElement("button");
      undo.className = "text";
      undo.textContent = "Undo";
      undo.title = undo.ariaLabel = `Undo the new name: call it ${first_name} again`;
      undo.onclick = () => send("undoName", url);
      item.append(undo);
    }
    item.append(remove);
    return item;
  }

  // Shows a field for the title in place of the bookmark.
  function renameItem(open, url) {
    const title = open.firstChild.textContent;
    const field = document.createElement("input");
    field.ariaLabel = "Title";
    field.value = title;
    field.spellcheck = false;
    let done = false;
    const finish = save => {
      if (done) return;
      done = true;
      field.replaceWith(open);
      if (save && field.value !== title) {
        // Alp sends the list again, but a moment later.
        open.firstChild.textContent = field.value || url;
        send("renameBookmark", { url, title: field.value });
      }
    };
    field.onblur = () => finish(true);
    field.onkeydown = event => {
      if (event.key !== "Enter" && event.key !== "Escape") return;
      // Escape would also close the bookmarks.
      event.stopPropagation();
      finish(event.key === "Enter");
      open.focus();
    };
    open.replaceWith(field);
    field.focus();
    field.select();
  }

  function showEmpty() {
    const empty = $("empty");
    empty.hidden = $("items").firstChild !== null;
    empty.textContent = $("search").value.trim() ? "Nothing found."
      : shownPanel === "adBlocking" && !state.blocking_enabled ? "Ad blocking is turned off." : panels[shownPanel];
  }

  window.showItems = items => {
    if (!shownPanel) return;
    $("items").replaceChildren(...items.map(createItem));
    $("items").scrollTop = 0;
    // An answer that is on its way still counts for the first one.
    wantedPreviews = shownPanel === "captures" ? items.map(({ url }) => url) : [];
    nextPreview();
    showEmpty();
  };

  // The rules from which the text in the field started.
  let savedRules = "";
  let sentRules = "";
  window.rulesSaved = () => { savedRules = sentRules; };
  window.showBlockerSettings = ({ rules, lists }) => {
    const field = $("rules");
    const isUnchanged = field.value === savedRules || field.value === rules;
    // Otherwise, another window has changed them. Alp adds what is new there when the user saves.
    if (isUnchanged || rules.startsWith(savedRules)) {
      // Keeps what the user has typed but not saved yet, next to what the element picker has added.
      field.value = isUnchanged ? rules
        : field.value + (field.value && !field.value.endsWith("\n") ? "\n" : "") + rules.slice(savedRules.length);
      savedRules = rules;
    }
    const added = URL.parse?.($("list").value.trim())?.href;
    if (lists.some(([url]) => url === added)) $("list").value = "";
    const removing = $("lists-added").contains(document.activeElement);
    $("lists-added").replaceChildren(...lists.map(([url, ready]) => {
      const item = document.createElement("li");
      const text = document.createElement("span");
      text.textContent = item.title = ready ? url : `${url} (not downloaded yet)`;
      const remove = document.createElement("button");
      remove.title = remove.ariaLabel = "Remove";
      remove.innerHTML = '<svg viewBox="0 0 16 16"><path d="m4 4 8 8M12 4l-8 8"/></svg>';
      remove.onclick = () => send("removeList", url);
      item.append(text, remove);
      return item;
    }));
    if (removing) $("list").focus();
  };

  window.refreshPanel = () => { if (shownPanel) send("searchPanel", $("search").value); };
