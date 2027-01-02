  // Copyright (C) 2026 PierrunoYT
  // SPDX-License-Identifier: GPL-3.0-or-later
  // Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

  // The spaces at the bottom of the sidebar, their colors, and the players above them.
  const hues = [null, 5, 30, 50, 130, 190, 220, 270, 325];
  for (const list of ["colors", "second-colors"]) {
    $(list).append(...hues.map(hue => {
      const color = document.createElement("input");
      color.type = "radio";
      color.name = list;
      color.value = hue ?? "";
      color.ariaLabel = hue === null ? list === "colors" ? "No color" : "Only one color" : `Color ${hues.indexOf(hue)}`;
      if (hue !== null) color.style.background = `hsl(${hue} 60% 60%)`;
      return color;
    }));
  }
  const chosenHue = list => { const hue = $(list).querySelector(":checked")?.value; return hue ? Number(hue) : null; };
  const chooseHue = (list, hue) => { for (const color of $(list).children) color.checked = color.value === String(hue ?? ""); };
  // Only a color has a strength, and another one to go with it.
  const showColorChoices = () => { $("second-colors").hidden = $("strength").hidden = chosenHue("colors") === null; };
  const system = matchMedia("(prefers-color-scheme: dark)");
  const updateScheme = () => {
    const wanted = state?.sidebar != null ? shownSpace()?.dark : null;
    document.documentElement.classList.toggle("dark", wanted ?? system.matches);
  };
  system.addEventListener("change", updateScheme);
  const spaceButton = (text, title) => {
    const button = document.createElement("button");
    button.textContent = text;
    button.title = button.ariaLabel = title;
    return button;
  };
  const archived = spaceButton("", "Archived tabs");
  archived.id = "archived";
  archived.innerHTML = '<svg viewBox="0 0 16 16"><path d="M2 3h12v3H2zM3 6v7h10V6M6.500 9h3"/></svg>';
  archived.onclick = $("open-archive").onclick = () => send("togglePanel", "archive");
  $("open-boost").onclick = () => send("togglePanel", "boost");
  let edited = null;
  const shownSpace = () => state.spaces.find(space => space.id === state.space);
  // The number of the profile that a space uses, or nothing for the default one. Its own one has the number of the space.
  const profileOf = ({ id, own_logins, shared_profile }) => own_logins ? id : shared_profile ?? null;
  let listedProfiles = "";
  function showProfiles(space, chosen) {
    const { spaces } = state;
    const numbers = new Set([
      ...spaces.filter(({ own_logins, had_logins }) => own_logins || had_logins).map(({ id }) => id),
      // The space that a profile comes from may be gone.
      ...spaces.map(({ shared_profile }) => shared_profile).filter(number => number != null),
    ]);
    numbers.delete(space.id);
    const profiles = new Map([["Default", ""], ["Own", String(space.id)]]);
    for (const number of numbers) {
      const owner = spaces.find(({ id }) => id === number);
      const others = spaces.filter(({ id, shared_profile }) => shared_profile === number && id !== space.id);
      const users = others.length ? others : [space];
      const text = owner ? `Profile of ${owner.name}` : `Used by ${users.map(({ name }) => name).join(", ")}`;
      let label = text;
      // Spaces can have the same name.
      for (let count = 2; profiles.has(label); count++) label = `${text} (${count})`;
      profiles.set(label, String(number));
    }
    const select = $("profile").firstElementChild;
    const listed = JSON.stringify([...profiles]);
    // New options would close the list while the user chooses.
    if (listed !== listedProfiles) {
      listedProfiles = listed;
      select.replaceChildren(...[...profiles].map(([label, number]) => new Option(label, number)));
    }
    if (select.value !== chosen) select.value = chosen;
    // Another space had the last use of it.
    if (select.selectedIndex < 0) select.value = String(profileOf(space) ?? "");
  }
  // A trackpad keeps sending wheel events while the swipe coasts.
  let lastWheel = -Infinity;
  let travel = 0;
  let switched = false;
  let slideTo = null;
  let direction = 0;
  document.addEventListener("wheel", event => {
    if (state?.sidebar == null || state.spaces.length < 2 || event.ctrlKey || event.shiftKey ||
        event.altKey || event.metaKey || !event.target.closest("#strip, #bar, #favorites")) return;
    if (event.timeStamp - lastWheel > 180) {
      travel = 0;
      switched = false;
    }
    lastWheel = event.timeStamp;
    if (Math.abs(event.deltaX) <= Math.abs(event.deltaY)) {
      travel = 0;
      return;
    }
    event.preventDefault();
    if (switched) return;
    travel += event.deltaX * (event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? state.sidebar : 1);
    if (Math.abs(travel) < 60) return;
    switched = true;
    direction = Math.sign(travel);
    const spaces = state.spaces;
    const index = spaces.findIndex(space => space.id === state.space);
    slideTo = spaces[(index + direction + spaces.length) % spaces.length].id;
    send("selectSpace", slideTo);
  }, { passive: false });
  let listedSpaces = "";
  function showSpaces(next) {
    if (slideTo === next.space) {
      slideTo = null;
      if (next.sidebar !== null && !matchMedia("(prefers-reduced-motion: reduce)").matches) {
        $("tabs").animate([{ transform: `translateX(${direction * 100}%)` }, { transform: "none" }],
          { duration: 180, easing: "ease-out" });
      }
    }
    const space = next.spaces.find(space => space.id === next.space);
    document.documentElement.classList.toggle("colored", space.color !== null);
    document.documentElement.style.setProperty("--hue", space.color ?? 0);
    document.documentElement.style.setProperty("--second-hue", space.second_color ?? space.color ?? 0);
    document.documentElement.style.setProperty("--strength", space.strength / 50);
    updateScheme();
    $("title").textContent = space.name;
    if (edited !== null && edited !== next.space) closeSpaceEditor();
    // New buttons would take the keyboard away from the old ones.
    const recording = next.recording_spaces ?? [];
    const listed = JSON.stringify([next.spaces, next.space, recording]);
    if (listed === listedSpaces) return;
    listedSpaces = listed;
    if (edited !== null) showProfiles(space, $("profile").firstElementChild.value);
    const focused = [...$("spaces").children].indexOf(document.activeElement);
    $("spaces").replaceChildren(...next.spaces.map(({ id, name, icon }, index) => {
      const button = spaceButton(icon || [...name][0]?.toUpperCase() || "•", index < 8 ? hint(name, `Alt+${index + 1}`, `⌃${index + 1}`) : name);
      button.ariaPressed = String(id === next.space);
      if (recording.includes(id)) {
        button.classList.add("records");
        button.title += "\nA tab in it uses your camera or microphone";
        button.ariaLabel = button.title;
      }
      button.onclick = () => send("selectSpace", id);
      button.oncontextmenu = () => send("askForSpace", id);
      return button;
    }), Object.assign(spaceButton("+", "New space"), { onclick: () => send("addSpace") }), archived);
    if (focused >= 0) $("spaces").children[focused]?.focus();
  }
  const askToRemove = askTwice("remove-space", "Delete space", "Close its tabs, too?", () => send("removeSpace", edited));
  $("space-to-folder").onclick = () => send("askForFolderPlace", edited);
  window.editSpace = id => {
    const space = state.spaces.find(space => space.id === id);
    if (!space) return;
    edited = id;
    $("icon").value = space.icon;
    $("name").value = space.name;
    chooseHue("colors", space.color);
    chooseHue("second-colors", space.second_color);
    $("strength").firstElementChild.value = space.strength;
    $("scheme").value = String(space.dark ?? "");
    showColorChoices();
    showProfiles(space, String(profileOf(space) ?? ""));
    $("switch-profile").hidden = true;
    $("profile").hidden = !state.has_own_logins;
    askToRemove(false);
    $("remove-space").hidden = $("space-to-folder").hidden = state.spaces.length === 1;
    $("space").hidden = false;
    $("title").ariaExpanded = "true";
    $("name").focus();
    $("name").select();
  };
  function closeSpaceEditor() {
    if ($("space").contains(document.activeElement)) $("title").focus();
    edited = null;
    $("space").hidden = true;
    $("title").ariaExpanded = "false";
  }
  $("title").onclick = () => { if (edited === null) window.editSpace(state.space); else closeSpaceEditor(); };
  function saveSpace(profile) {
    const scheme = $("scheme").value;
    send("editSpace", {
      id: edited, icon: $("icon").value.trim(), name: $("name").value.trim() || shownSpace().name,
      color: chosenHue("colors"), second_color: chosenHue("second-colors"),
      strength: Number($("strength").firstElementChild.value), dark: scheme ? scheme === "true" : null,
      own_logins: profile === edited, shared_profile: profile === edited ? null : profile,
    });
  }
  const chosenProfile = () => {
    const { value } = $("profile").firstElementChild;
    return value === "" ? null : Number(value);
  };
  $("space").oninput = event => {
    showColorChoices();
    const previous = shownSpace().shared_profile;
    const chosen = chosenProfile();
    // Switching away from the last user of a profile would delete its history and logins.
    const last = previous != null && previous !== chosen
      && !state.spaces.some(space => space.id === previous || (space.id !== edited && space.shared_profile === previous));
    $("switch-profile").hidden = !last;
    if (!last || !event.target.closest("#profile")) saveSpace(last ? previous : chosen);
  };
  $("switch-profile").onclick = () => {
    $("switch-profile").hidden = true;
    saveSpace(chosenProfile());
  };
  $("space").onsubmit = event => { event.preventDefault(); closeSpaceEditor(); };
  $("space").onkeydown = event => { if (event.key === "Escape") closeSpaceEditor(); };

  const playerIcons = {
    float: '<path d="M7 12H2V3h12v4"/><path d="M9 9.500h5V13H9z"/>',
    play: '<path d="M5 3v10l8-5z"/>', pause: '<path d="M5.500 3v10M10.500 3v10"/>', close: '<path d="m4 4 8 8M12 4l-8 8"/>',
    back: '<path d="M8 4 3.500 8 8 12zM13 4 8.500 8l4.500 4z"/>', forward: '<path d="m8 4 4.500 4L8 12zM3 4l4.500 4L3 12z"/>',
    sound: '<path d="M2 6v4h2.500L8 13V3L4.500 6zM10.500 6a3 3 0 0 1 0 4M12.500 4a6 6 0 0 1 0 8"/>', muted: '<path d="M2 6v4h2.500L8 13V3L4.500 6zM10.500 6l4 4M14.500 6l-4 4"/>',
  };
  let shownPlayers = "[]";
  function renderPlayers(players) {
    const content = JSON.stringify(players);
    // The keyboard stays on a button while nothing changes.
    if (content === shownPlayers) return;
    shownPlayers = content;
    const { id: focusedId, control } = document.activeElement?.closest("#players button")?.dataset ?? {};
    $("players").replaceChildren(...players.map(({ id, title, playing, muted, can_float }) => {
      const player = document.createElement("section");
      player.className = "player";
      player.ariaLabel = `Player for ${title}`;
      const button = (control, icon, label, onclick) => {
        const button = document.createElement("button");
        Object.assign(button.dataset, { id, control });
        button.title = button.ariaLabel = label;
        button.innerHTML = `<svg viewBox="0 0 16 16">${playerIcons[icon]}</svg>`;
        button.onclick = onclick;
        return button;
      };
      const media = action => () => send("controlMedia", { id, action });
      const top = document.createElement("div");
      const name = document.createElement("button");
      name.className = "name";
      name.textContent = title;
      name.title = `Go to ${title}`;
      Object.assign(name.dataset, { id, control: "name" });
      name.onclick = () => send("selectTab", id);
      top.append(name);
      // One that plays would come back.
      if (!playing) top.append(button("close", "close", "Hide this player", () => send("closePlayer", id)));
      const controls = document.createElement("div");
      controls.append(
        button("back", "back", "10 seconds back", media("back")),
        button("toggle", playing ? "pause" : "play", playing ? "Pause" : "Play", media("toggle")),
        button("forward", "forward", "10 seconds forward", media("forward")),
        button("mute", muted ? "muted" : "sound", muted ? "Unmute tab" : "Mute tab", () => send("toggleMute", id)),
      );
      if (can_float) controls.append(button("float", "float", "Show the video in a small window", media("float")));
      player.append(top, controls);
      return player;
    }));
    if (control) $("players").querySelector(`[data-id="${focusedId}"][data-control="${control}"]`)?.focus();
  }
