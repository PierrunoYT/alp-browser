(() => {
  // Copyright (C) 2026 PierrunoYT
  // SPDX-License-Identifier: GPL-3.0-or-later
  // Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

  // On macOS, WebKit forgets the selected text when the user goes to the toolbar or the command bar. This remembers it
  // for `quote.js`, until the user goes on in the page.
  if (window.alpSelection) return;
  let last = null, cleared = -Infinity, kept = null;
  const selected = () => {
    const selection = getSelection();
    return selection?.rangeCount && !selection.isCollapsed ? selection.getRangeAt(0) : null;
  };
  document.addEventListener("selectionchange", () => {
    const range = selected();
    if (!range) return cleared = performance.now();
    last = range.cloneRange();
    kept = null;
  });
  // The text is forgotten a moment before the page hears that it has lost the keyboard.
  addEventListener("blur", event => {
    if (event.target === window) kept = selected() || performance.now() - cleared < 500 ? last : null;
  });
  for (const name of ["pointerdown", "keydown"]) addEventListener(name, () => { last = kept = null; }, true);
  window.alpSelection = () => kept;
})()
