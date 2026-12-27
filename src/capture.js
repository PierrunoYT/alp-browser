// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

// Lets the user drag over a part of the page. `window[name].result` becomes `{ area }` with its place and size, which
// is `null` if the user cancels. Until then, it is `null` itself.
name => {
  const add = (parent, style) => {
    const element = document.createElement("div");
    // The security policy of a page can forbid `style` elements, but not this.
    element.style.cssText = style;
    parent.append(element);
    return element;
  };
  const host = document.createElement("div");
  host.style.cssText = "all: initial !important; position: fixed !important; inset: 0 !important; overflow: hidden !important; "
    + "z-index: 2147483647 !important; cursor: crosshair !important; touch-action: none !important;";
  // Closed, so that the page cannot reach it.
  const root = host.attachShadow({ mode: "closed" });
  const shade = add(root, "position: absolute; inset: 0; background: rgb(0 0 0 / .3)");
  const box = add(root, "position: absolute; display: none; outline: 2px solid #8aa4ff; box-shadow: 0 0 0 100vmax rgb(0 0 0 / .3)");
  const hint = add(root, "position: absolute; top: 16px; left: 50%; transform: translateX(-50%); padding: 8px 14px; "
    + "border-radius: 8px; background: #1c2236; color: #edf0fb; font: 14px system-ui, sans-serif; white-space: nowrap");
  hint.setAttribute("role", "status");
  hint.textContent = "Drag over what you want to capture. Esc cancels.";

  const state = { result: null, close: () => finish(null) };
  let start = null, done = false;
  const areaTo = ({ clientX, clientY }) => {
    const clamp = (value, max) => Math.min(Math.max(value, 0), max);
    const [x, y] = [clamp(clientX, innerWidth), clamp(clientY, innerHeight)];
    return [Math.min(start[0], x), Math.min(start[1], y), Math.abs(x - start[0]), Math.abs(y - start[1])];
  };
  const finish = area => {
    if (done) return;
    done = true;
    for (const [type, listener] of Object.entries(listeners)) removeEventListener(type, listener, options);
    host.remove();
    // The page has to paint without this first.
    setTimeout(() => { state.result = { area }; }, area ? 100 : 0);
  };
  // `isTrusted` tells the user from the page.
  const own = action => event => {
    if (!event.isTrusted) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    action(event);
  };
  const listeners = {
    pointerdown: own(event => {
      if (event.button !== 0) return;
      start = [event.clientX, event.clientY];
      hint.style.display = "none";
    }),
    pointermove: own(event => {
      if (!start) return;
      const [x, y, width, height] = areaTo(event);
      shade.style.display = "none";
      Object.assign(box.style, { display: "block", left: `${x}px`, top: `${y}px`, width: `${width}px`, height: `${height}px` });
    }),
    pointerup: own(event => {
      if (!start) return;
      const area = areaTo(event);
      start = null;
      // A click is no area.
      if (area[2] >= 5 && area[3] >= 5) return finish(area);
      box.style.display = "none";
      shade.style.display = hint.style.display = "block";
    }),
    keydown: own(event => { if (event.key === "Escape") finish(null); }),
    mousedown: own(() => {}),
    mouseup: own(() => {}),
    click: own(() => {}),
    contextmenu: own(() => {}),
  };
  const options = { capture: true };
  for (const [type, listener] of Object.entries(listeners)) addEventListener(type, listener, options);
  document.documentElement.append(host);
  Object.defineProperty(window, name, { value: state, configurable: true });
}
