(() => {
  // Copyright (C) 2026 PierrunoYT
  // SPDX-License-Identifier: GPL-3.0-or-later
  // Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

  // Remembers for `sleep.js` in which fields the user has typed, as some sites also change what counts as their
  // original text, and which frames the user has been in. For fields, also whether they had a text before.
  if (window.alpUsed) return;
  const used = window.alpUsed = new WeakMap();
  const note = (element, hadText) => { if (!used.has(element)) used.set(element, hadText); };
  addEventListener("beforeinput", event => {
    const field = event.composedPath()[0];
    // Some editors stop this event and change their text by themselves.
    if (event.isTrusted) note(field, (field.value ?? field.textContent).trim() !== "");
  }, true);
  addEventListener("input", event => { if (event.isTrusted) note(event.composedPath()[0], false); }, true);
  // The window also loses the keyboard when the user goes into a frame. The document may only know that a moment later.
  addEventListener("blur", event => {
    if (event.target === window) setTimeout(() => {
      let element = document.activeElement;
      while (element?.shadowRoot?.activeElement) element = element.shadowRoot.activeElement;
      if (element && "contentDocument" in element) note(element, false);
    });
  });
})()
