(strict => {
  // Copyright (C) 2026 PierrunoYT
  // SPDX-License-Identifier: GPL-3.0-or-later
  // Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

  // Tells what speaks against letting the page sleep. `used.js` knows what the user has used. Frames of other sites
  // are out of reach, so one that the user has been in could hold input.
  const used = window.alpUsed ?? new WeakMap();
  const fields = [], media = [], framed = new Set();
  let hidesInput = false;
  const search = (root, isUsed) => {
    const found = root.querySelectorAll("input, textarea, select, [contenteditable]");
    fields.push(...found);
    // `used.js` does not see what the user does there.
    if (isUsed) found.forEach(field => framed.add(field));
    media.push(...root.querySelectorAll("video, audio"));
    for (const element of root.querySelectorAll("*")) {
      if (element.shadowRoot) search(element.shadowRoot, isUsed);
      if (!("contentDocument" in element)) continue;
      const isUsedHere = isUsed || used.has(element) || element === root.activeElement;
      try {
        if (element.contentDocument) search(element.contentDocument, isUsedHere);
        else hidesInput ||= isUsedHere;
      } catch {}
    }
  };
  search(document, false);
  const isSearch = field => field.type === "search" || /^(q|query|s|search.*)$/i.test(field.name) || !!field.closest("[role=search]");
  // Some sites also change what counts as the original text of a field, so any text that the user can see could be new.
  // Searches and hidden fields often have one from the start.
  const isEdited = field => used.has(field) || field.value !== field.defaultValue
    || field.getClientRects().length > 0 && !isSearch(field);
  const holdsInput = field => {
    if (field.localName === "select") {
      const options = [...field.options];
      if (used.has(field)) return true;
      if (field.multiple) return options.some(option => option.selected !== option.defaultSelected);
      // Without a choice of the page, the first one that the user can choose is there from the start.
      const original = options.filter(option => option.defaultSelected).at(-1) ?? options.find(option => !option.disabled);
      return field.selectedIndex >= 0 && options[field.selectedIndex] !== original;
    }
    if (field.localName !== "input" && field.localName !== "textarea") {
      // For WebKit, nobody can edit what is hidden, so only the attribute tells.
      if (!["", "true", "plaintext-only"].includes(field.getAttribute("contenteditable").toLowerCase())) return false;
      // An empty one had something before if the user has emptied it. Chats do that after sending, but begin empty.
      return field.textContent.trim() !== "" || !!field.querySelector("img, video, audio, canvas, iframe")
        || used.get(field) || framed.has(field);
    }
    if (field.disabled || field.readOnly) return false;
    if (["checkbox", "radio"].includes(field.type)) return used.has(field) || field.checked !== field.defaultChecked;
    if (field.type === "file") return field.files.length > 0;
    if (["text", "textarea", "search", "email", "tel", "url", "password"].includes(field.type)) {
      // Chats empty their field after sending, but one that had a text from the start was emptied by the user.
      if (field.value.trim() !== "") return isEdited(field);
      return !!used.get(field) || field.defaultValue.trim() !== "" && (used.has(field) || !isSearch(field));
    }
    return !["button", "submit", "reset", "image", "hidden"].includes(field.type) && (used.has(field) || field.value !== field.defaultValue);
  };
  // A call, or what the user has not heard to its end.
  const isNeeded = element => element.srcObject?.getTracks?.().some(track => track.readyState === "live")
    || element === element.ownerDocument.pictureInPictureElement
    || strict && !element.muted && element.currentTime > 0 && !element.ended;
  let opener = false;
  try { opener = !!window.opener && !window.opener.closed; } catch { opener = true; }
  return { opener, busy: hidesInput || fields.some(holdsInput) || media.some(isNeeded) };
})
