(max => {
  // Copyright (C) 2026 PierrunoYT
  // SPDX-License-Identifier: GPL-3.0-or-later
  // Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

  // Reads the selected text and what is before and after it. Each block of the page is on a line of its own, as a
  // link to a quote cannot find a text that goes from one into the next.
  const selection = getSelection();
  const range = selection?.rangeCount && !selection.isCollapsed ? selection.getRangeAt(0) : window.alpSelection?.();
  if (!range) return null;
  const skipped = "script, style, noscript, template, textarea, select, option, iframe, object, svg";
  const styles = new Map();
  const styleOf = element => {
    if (!styles.has(element)) {
      const { display, visibility } = getComputedStyle(element);
      styles.set(element, { inline: display === "inline" || display === "contents", hidden: display === "none", visibility });
    }
    return styles.get(element);
  };
  const blockOf = node => {
    let element = node.parentElement;
    while (element && styleOf(element).inline) element = element.parentElement;
    return element;
  };
  const parts = { before: [], text: [], after: [] };
  const walker = document.createTreeWalker(document.body ?? document.documentElement, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT, node => {
    if (node.nodeType === Node.TEXT_NODE) return NodeFilter.FILTER_ACCEPT;
    if (node.matches(skipped) || styleOf(node).hidden) return NodeFilter.FILTER_REJECT;
    return node.localName === "br" ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_SKIP;
  });
  let line = "";
  let last = null;
  // What follows only has to tell this quote from others.
  for (let left = 1000; left > 0 && walker.nextNode();) {
    const node = walker.currentNode;
    if (node.nodeType !== Node.TEXT_NODE) {
      line = "\n";
      continue;
    }
    if (styleOf(node.parentElement).visibility !== "visible") continue;
    const block = blockOf(node);
    if (block !== last) line = "\n";
    last = block;
    const { data } = node;
    // A node that does not hold an end of the selection is completely before, in or after it.
    const place = range.comparePoint(node, 0);
    const start = node === range.startContainer ? range.startOffset : place < 0 ? data.length : 0;
    const end = node === range.endContainer ? range.endOffset : place > 0 ? 0 : data.length;
    for (const [part, text] of [["before", data.slice(0, start)], ["text", data.slice(start, end)], ["after", data.slice(Math.max(start, end))]]) {
      if (!text) continue;
      parts[part].push(line + text.replace(/\s+/g, " "));
      line = "";
      if (part === "after") left -= text.length;
    }
  }
  const text = parts.text.join("");
  return {
    before: parts.before.join("").slice(-max),
    text: text.length > max ? `${text.slice(0, max / 2)}\n${text.slice(-max / 2)}` : text,
    after: parts.after.join("").slice(0, 1000),
  };
})
