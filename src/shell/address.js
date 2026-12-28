  // Copyright (C) 2026 PierrunoYT
  // SPDX-License-Identifier: GPL-3.0-or-later
  // Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

  // The suggestions below the address bar, and finding text in the page.
  const suggestions = $("suggestions");
  // Leaves the focus in the address bar, which hides this list when it loses it.
  suggestions.onmousedown = event => event.preventDefault();
  const chosenSuggestion = () => [...suggestions.children].find(item => item.ariaSelected === "true");
  // The name of the search that Tab chooses.
  let offeredSearch = null;
  function chooseSearch() {
    address.value = `@${offeredSearch} `;
    address.oninput();
  }
  // Lets screen readers tell a suggestion while the keyboard stays in the field.
  function tellSuggestion(item) {
    if (item) address.setAttribute("aria-activedescendant", item.id); else address.removeAttribute("aria-activedescendant");
  }
  // What the user typed, which choosing a suggestion with the arrow keys replaces for the time being.
  let typed = "";
  function showSuggestions(pages, search = null, result = null) {
    offeredSearch = search;
    if (!pages.length && !search && result === null && suggestions.hidden) return;
    suggestions.replaceChildren(...pages.map(({ title, url, tab, icon }, index) => {
      const item = document.createElement("li");
      item.id = `suggestion-${index}`;
      item.role = "option";
      item.dataset.url = url;
      const image = createSiteIcon();
      showSiteIcon(image, icon);
      item.append(image);
      for (const text of [title || url, url]) {
        const part = document.createElement("span");
        part.textContent = text;
        item.append(part);
      }
      if (tab !== null) {
        item.dataset.tab = tab;
        const part = document.createElement("strong");
        part.textContent = "Switch to tab";
        item.append(part);
      }
      item.onclick = () => openAddress(url, tab);
      return item;
    }));
    if (search) {
      const hint = document.createElement("li");
      hint.className = "hint";
      hint.role = "option";
      hint.ariaDisabled = "true";
      hint.textContent = `Tab to search with ${search}`;
      hint.onclick = chooseSearch;
      suggestions.append(hint);
    }
    if (result !== null) {
      const [number, searchUrl] = result;
      const line = (texts, press) => {
        const item = document.createElement("li");
        item.role = "option";
        for (const text of texts) {
          const part = document.createElement("span");
          part.textContent = text;
          item.append(part);
        }
        item.onclick = press;
        return item;
      };
      // Enter copies this, too, as long as the user has chosen nothing else.
      const copy = line([`= ${number}`, "Enter copies the result"], () => openAddress(typed));
      copy.id = "suggestion-result";
      copy.title = "Copy the result";
      // The user may have meant something else.
      const searchItem = line([typed.trim(), "Search the web"], () => openAddress(searchUrl));
      searchItem.id = "suggestion-search";
      searchItem.dataset.url = searchUrl;
      suggestions.prepend(copy, searchItem);
    }
    suggestions.hidden = !pages.length && !search && result === null;
    address.ariaExpanded = String(!suggestions.hidden);
    tellSuggestion($("suggestion-result"));
    // The list itself only gets as high as the window allows.
    send("resizeSuggestions", suggestions.scrollHeight);
  }

  function moveSuggestion(step) {
    const items = [...suggestions.children].filter(item => item.dataset.url);
    if (!items.length) return;
    const current = items.findIndex(item => item.ariaSelected === "true");
    // One more place than there are suggestions, for the text the user typed.
    const next = (current + 1 + step + items.length + 1) % (items.length + 1) - 1;
    items.forEach((item, index) => { item.ariaSelected = String(index === next); });
    address.value = items[next]?.dataset.url ?? typed;
    tellSuggestion(items[next] ?? $("suggestion-result"));
    items[next]?.scrollIntoView({ block: "nearest" });
  }

  window.suggest = ({ input, pages, search, result }) => {
    // The answer may arrive after the user has moved on.
    if (document.activeElement === address && document.hasFocus() && address.value === input) showSuggestions(pages, search, result);
  };

  window.showFind = () => {
    $("find").hidden = false;
    $("needle").focus();
    $("needle").select();
    find(false, false);
  };
  let stepping = false;
  function find(backwards, again) {
    const text = $("needle").value;
    stepping = again && searched;
    searched = true;
    if (!stepping) $("matches").textContent = "";
    send("find", { text, backwards, again: stepping });
  }
  window.findAgain = backwards => {
    if ($("find").hidden) send("showFind"); else find(backwards, true);
  };
  window.showMatches = ([count, text]) => {
    const { value } = $("needle");
    // The answer may be for what the user had typed before. WebKitGTK does not tell, but answers in order.
    if (!value || (text !== null && text !== value)) return;
    // WebKitGTK only counts the matches of a new search.
    if (stepping && count !== 0) return;
    $("matches").textContent = count === null ? "" : count === 0 ? "No matches"
      : count === 1 ? "1 match" : count > 1000 ? "Over 1000" : `${count} matches`;
  };
  function closeFind() {
    $("find").hidden = true;
    send("stopFind");
  }

  window.focusAddress = () => { address.focus(); address.select(); };
  // Selecting what a quick user has typed already would make the next key replace it.
  window.startTyping = () => { if (address.value === shownUrl()) window.focusAddress(); };
