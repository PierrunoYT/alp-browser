  // Copyright (C) 2026 PierrunoYT
  // SPDX-License-Identifier: GPL-3.0-or-later
  // Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

  // The tabs, with folders and what is in live ones.

  // The icons of websites by their number, as addresses of PNG files.
  const siteIcons = new Map();
  window.addIcons = ({ icons, anew }) => {
    if (anew) siteIcons.clear();
    for (const [id, content] of icons) siteIcons.set(id, `data:image/png;base64,${content}`);
  };
  // Shows an icon, or none. The title next to it says the same to screen readers.
  function showSiteIcon(image, id) {
    if (image.shownIcon === id) return;
    image.shownIcon = id;
    const address = siteIcons.get(id);
    image.hidden = !address;
    if (address) image.src = address; else image.removeAttribute("src");
  }
  function createSiteIcon() {
    const image = document.createElement("img");
    image.className = "site-icon";
    image.alt = "";
    image.draggable = false;
    image.hidden = true;
    return image;
  }

  const recordingIcons = {
    camera: '<path d="M2 4.500h8v7H2zM10 7.500l4-2.500v6l-4-2.500"/>',
    microphone: '<path d="M8 2a2 2 0 0 1 2 2v3a2 2 0 0 1-4 0V4a2 2 0 0 1 2-2zM4 7.500a4 4 0 0 0 8 0M8 11.500V14"/>',
    paused: '<path d="M2.500 2.500l11 11"/>',
  };
  // Shows the sign of a tab that uses the camera or microphone. Not every web engine tells.
  function showRecording(sign, recording) {
    sign.hidden = !recording;
    const shown = JSON.stringify(recording);
    if (!recording || sign.dataset.shown === shown) return;
    sign.dataset.shown = shown;
    const { camera, microphone, paused } = recording;
    const both = camera && microphone;
    const used = both ? "camera and microphone" : camera ? "camera" : "microphone";
    sign.title = paused ? `Your ${used} ${both ? "are" : "is"} paused in this tab. Click to go on.`
      : `This tab uses your ${used}. Click to pause.`;
    sign.ariaLabel = sign.title;
    sign.innerHTML = `<svg viewBox="0 0 16 16">${recordingIcons[camera ? "camera" : "microphone"]}${paused ? recordingIcons.paused : ""}</svg>`;
  }

  function createTab(id) {
    const tab = document.createElement("div");
    tab.className = "tab";
    tab.role = "tab";
    const title = document.createElement("span");
    const close = document.createElement("button");
    close.className = "close";
    close.title = hint("Close tab", "Ctrl+W", "⌘W");
    close.ariaLabel = "Close tab";
    close.innerHTML = '<svg viewBox="0 0 16 16"><path d="m3 3 10 10M13 3 3 13"/></svg>';
    close.onclick = () => send("closeTab", id);
    const sound = document.createElement("button");
    sound.className = "sound";
    sound.innerHTML = '<svg viewBox="0 0 16 16"><path d="M2 6v4h2.500L8.500 13V3l-4 3z"/><path/></svg>';
    sound.onclick = () => send("toggleMute", id);
    const recording = document.createElement("button");
    recording.className = "recording";
    recording.hidden = true;
    recording.onclick = () => send("toggleRecording", id);
    const isButton = event => event.target.closest("button") !== null;
    tab.onmousedown = event => {
      if (event.button === 0 && !isButton(event)) send("selectTab", id);
      if (event.button === 1) event.preventDefault();
    };
    tab.onmouseup = event => {
      // Pinned tabs stay when somebody clicks them by mistake.
      if (event.button === 1 && !tab.classList.contains("pinned")) send("closeTab", id);
    };
    tab.oncontextmenu = () => send("showTabMenu", id);
    tab.onpointerdown = event => {
      if (event.button === 0 && !isButton(event)) {
        const { clientX: x, clientY: y } = event;
        drag = { id, x, y, index: shownTabs().indexOf(tab), moving: false };
      }
    };
    // Screen readers and the keyboard click without pressing the mouse button first.
    tab.onclick = event => {
      if (!isButton(event) && id !== state.active) send("selectTab", id);
    };
    tab.append(createSiteIcon(), title, recording, sound, close);
    tabs.set(id, tab);
    return tab;
  }

  // Those in closed folders count, too, as Alp knows them by their place.
  const shownTabs = () => [...$("tabs").querySelectorAll(".tab")];

  // The tab under the pressed mouse button, and the place it was sent to last.
  let drag = null;
  $("tabs").onpointermove = event => {
    if (!drag) return;
    if (!(event.buttons & 1)) return endDrag();
    if (!drag.moving) {
      // A hand that shakes while clicking moves nothing.
      if (Math.hypot(event.clientX - drag.x, state.sidebar ? event.clientY - drag.y : 0) < 8) return;
      drag.moving = true;
      // Follows the mouse outside of the tabs, too. Before this, it would keep clicks from the close button.
      $("tabs").setPointerCapture(event.pointerId);
      tabs.get(drag.id)?.classList.add("dragged");
    }
    const all = shownTabs();
    const under = all.findIndex(tab => {
      if (tab.hidden) return false;
      const { right, bottom } = tab.getBoundingClientRect();
      // In the sidebar, favorites share a line.
      return state.sidebar ? event.clientY < bottom && (event.clientX < right || !tab.classList.contains("small"))
        : event.clientX < right;
    });
    const index = under < 0 ? all.length - 1 : under;
    if (index !== drag.index) {
      drag.index = index;
      send("moveTab", { id: drag.id, index });
    }
  };
  function endDrag() {
    tabs.get(drag?.id)?.classList.remove("dragged");
    drag = null;
  }
  $("tabs").onpointerup = $("tabs").onpointercancel = endDrag;

  const folders = new Map();
  function createFolder(id) {
    const folder = document.createElement("button");
    folder.className = "folder";
    folder.innerHTML = '<svg viewBox="0 0 16 16"><path d="M2 12.500v-9h4l1.500 2H14v7z"/></svg><span></span>';
    folder.onclick = event => { if (event.target.localName !== "input") send("toggleFolder", id); };
    folder.oncontextmenu = () => send("showFolderMenu", id);
    folders.set(id, folder);
    return folder;
  }
  window.renameFolder = id => {
    const name = folders.get(id)?.querySelector("span");
    if (!name) return;
    const field = document.createElement("input");
    field.ariaLabel = "Name of the folder";
    field.value = name.textContent;
    field.spellcheck = false;
    let done = false;
    const finish = (save, stays) => {
      if (done) return;
      done = true;
      field.replaceWith(name);
      if (stays) folders.get(id)?.focus();
      if (save && field.value.trim()) send("renameFolder", { id, name: field.value.trim() });
    };
    field.onblur = () => finish(true);
    field.onkeydown = event => {
      event.stopPropagation();
      if (event.key === "Enter" || event.key === "Escape") { event.preventDefault(); finish(event.key === "Enter", true); }
    };
    // A space would otherwise click the folder around this.
    field.onkeyup = event => { if (event.key === " ") event.preventDefault(); };
    name.replaceWith(field);
    field.focus();
    field.select();
  };

  // The tab whose name the user changes.
  let renamed = null;
  window.editTab = ({ id, name, icon, title }) => {
    renamed = id;
    $("tab-icon").value = icon;
    $("tab-name").value = name;
    // An empty name gives the tab its title back.
    $("tab-name").placeholder = title || "New tab";
    $("tab-form").hidden = false;
    $("tab-name").focus();
    $("tab-name").select();
  };
  function closeTabForm(save) {
    if (renamed === null) return;
    const id = renamed;
    renamed = null;
    if ($("tab-form").contains(document.activeElement)) tabs.get(id)?.focus();
    $("tab-form").hidden = true;
    if (save) send("renameTab", { id, name: $("tab-name").value.trim(), icon: $("tab-icon").value.trim() });
  }
  $("tab-form").onsubmit = event => { event.preventDefault(); closeTabForm(true); };
  $("tab-form").onkeydown = event => { if (event.key === "Escape") closeTabForm(false); };

  const divider = document.createElement("div");
  divider.className = "divider";
  divider.innerHTML = "<span>Today</span><button>Clear</button>";
  divider.lastChild.title = "Close all tabs that are not pinned";
  divider.lastChild.onclick = () => send("closeUnpinned");

  // The pull requests in live folders, by folder and address.
  const pulls = new Map();
  function pullIn(folder, { title, url, note }) {
    const key = `${folder} ${url}`;
    if (!pulls.has(key)) {
      const pull = document.createElement("button");
      pull.className = "pull";
      pull.append(document.createElement("span"), document.createElement("span"));
      if (url) pull.onclick = () => send("openLive", url); else pull.disabled = true;
      pulls.set(key, pull);
    }
    const pull = pulls.get(key);
    [pull.firstChild.textContent, pull.lastChild.textContent] = [title, note];
    pull.title = note ? `${title}\n${note}` : title;
    return pull;
  }

  // Puts the tabs in their order, with folders and the line above those that are not pinned.
  function arrangeTabs(next) {
    const wanted = [];
    const sidebar = next.sidebar !== null;
    const inside = id => next.tabs.filter(tab => tab.folder === id);
    const element = ({ id }) => tabs.get(id);
    wanted.push(...next.tabs.filter(tab => tab.pinned && tab.letter !== null).map(element));
    if (sidebar) {
      // Each folder comes after the one that it is in.
      const known = new Map();
      for (const { id, name, open, parent, github } of next.folders) {
        const outer = known.get(parent) ?? { depth: -1, shown: true };
        const depth = outer.depth + 1;
        const shown = outer.shown && open;
        known.set(id, { depth, shown });
        const folder = folders.get(id) ?? createFolder(id);
        const text = folder.querySelector("span");
        if (text) text.textContent = name;
        folder.ariaExpanded = String(open);
        folder.ariaLevel = String(depth + 1);
        folder.hidden = !outer.shown;
        folder.style.setProperty("--depth", depth);
        wanted.push(folder);
        for (const tab of inside(id)) {
          element(tab).hidden = !shown && tab.id !== next.active && !tab.recording;
          element(tab).style.setProperty("--depth", depth + 1);
          wanted.push(element(tab));
        }
        if (github) {
          const found = next.live[id];
          const empty = found?.problem ?? (found ? "No open pull requests" : "Asking GitHub…");
          const listed = [...found?.pulls ?? []];
          if (!listed.length || found.problem) listed.push({ title: empty, url: "", note: "" });
          for (const pull of listed.map(pull => pullIn(id, pull))) {
            pull.hidden = !shown;
            pull.style.setProperty("--depth", depth + 1);
            wanted.push(pull);
          }
        }
      }
    }
    wanted.push(...next.tabs.filter(tab => tab.pinned && tab.letter === null && tab.folder === null).map(element));
    if (sidebar) wanted.push(divider);
    wanted.push(...next.tabs.filter(tab => !tab.pinned).map(element));
    const list = $("tabs");
    for (const [index, item] of wanted.entries()) {
      if (list.children[index] !== item) list.insertBefore(item, list.children[index]);
    }
    while (list.children.length > wanted.length) list.lastChild.remove();
    for (const [key, pull] of pulls) { if (!pull.isConnected) pulls.delete(key); }
    for (const id of folders.keys()) { if (!next.folders.some(folder => folder.id === id)) folders.delete(id); }
  }
