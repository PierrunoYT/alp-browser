(strict => {
  // Copyright (C) 2026 PierrunoYT
  // SPDX-License-Identifier: GPL-3.0-or-later
  // Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

  // Tells what speaks against letting the page sleep. Frames of other sites are out of reach.
  const fields = [], media = [];
  const search = root => {
    fields.push(...root.querySelectorAll("input, textarea, select, [contenteditable]"));
    media.push(...root.querySelectorAll("video, audio"));
    for (const element of root.querySelectorAll("*")) {
      if (element.shadowRoot) search(element.shadowRoot);
      try { if (element.contentDocument) search(element.contentDocument); } catch {}
    }
  };
  search(document);
  const isSearch = field => field.type === "search" || /^(q|query|s|search.*)$/i.test(field.name) || !!field.closest("[role=search]");
  // Some sites also change what counts as the original text of a field, so any text could be new.
  const holdsInput = field => {
    if (!field.getClientRects().length) return false;
    if (field.localName === "select") {
      const chosen = [...field.options].filter(option => option.defaultSelected);
      return field.multiple ? [...field.options].some(option => option.selected !== option.defaultSelected)
        : field.selectedIndex > 0 && field.options[field.selectedIndex] !== chosen.at(-1);
    }
    if (field.localName !== "input" && field.localName !== "textarea") return field.isContentEditable && field.textContent.trim() !== "";
    if (field.disabled || field.readOnly || isSearch(field)) return false;
    if (["checkbox", "radio"].includes(field.type)) return field.checked !== field.defaultChecked;
    if (field.type === "file") return field.files.length > 0;
    if (["text", "textarea", "email", "tel", "url", "password"].includes(field.type)) return field.value.trim() !== "";
    return !["button", "submit", "reset", "image", "hidden"].includes(field.type) && field.value !== field.defaultValue;
  };
  // A call, or what the user has not heard to its end.
  const isNeeded = element => element.srcObject?.getTracks?.().some(track => track.readyState === "live")
    || element === element.ownerDocument.pictureInPictureElement
    || strict && !element.muted && element.currentTime > 0 && !element.ended;
  let opener = false;
  try { opener = !!window.opener && !window.opener.closed; } catch { opener = true; }
  return { opener, busy: fields.some(holdsInput) || media.some(isNeeded) };
})
