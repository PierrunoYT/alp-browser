// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

// Finds the classes and ids of a page, also those that it adds later, and hides what Alp knows about.
(() => {
  // Alp looks each name up on the thread that also draws its window, and a page can make up any number of them.
  const maxLength = 200, maxAtOnce = 2000, maxNames = 100000;
  const seen = new Set;
  let classes = [], ids = [], answer = null, waiting = false;
  const note = (prefix, name, names) => {
    if (!name || name.length > maxLength || seen.size >= maxNames || seen.has(prefix + name)) return;
    seen.add(prefix + name);
    names.push(name);
  };
  const scan = element => {
    element.classList.forEach(name => note(".", name, classes));
    // A form can have a field of this name.
    if (typeof element.id === "string") note("#", element.id, ids);
  };
  const scanAll = root => {
    if (root.nodeType === 1) scan(root);
    root.querySelectorAll("[class], [id]").forEach(scan);
  };
  // Collects for a moment, as pages add many elements at once.
  const report = () => {
    if (waiting || !answer || !(classes.length || ids.length)) return;
    waiting = true;
    // Some scriptlets replace `setTimeout`.
    AbortSignal.timeout(50).onabort = () => {
      waiting = false;
      // The next answer has the rest.
      answer([classes.splice(0, maxAtOnce), ids.splice(0, maxAtOnce)]);
      answer = null;
    };
  };
  new MutationObserver(changes => {
    for (const { type, target, addedNodes } of changes) {
      if (type === "attributes") scan(target);
      else for (const node of addedNodes) if (node.nodeType === 1) scanAll(node);
    }
    report();
  }).observe(document, { childList: true, subtree: true, attributes: true, attributeFilter: ["class", "id"] });
  scanAll(document);

  const sheet = new CSSStyleSheet;
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
  return {
    next(selectors) {
      for (const selector of selectors) {
        try {
          sheet.insertRule(`${selector} { display: none !important; }`);
        } catch {
          // An invalid selector.
        }
      }
      return new Promise(resolve => { answer = resolve; report(); });
    },
  };
})()
