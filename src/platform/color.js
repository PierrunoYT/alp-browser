(() => {
  // Copyright (C) 2026 PierrunoYT
  // SPDX-License-Identifier: GPL-3.0-or-later
  // Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

  // The color that the page names for the toolbar, such as "#1f4fe0", or nothing.
  for (const { content, media } of document.querySelectorAll('meta[name="theme-color" i]')) {
    if ((media && !matchMedia(media).matches) || !CSS.supports("color", content)) continue;
    const context = document.createElement("canvas").getContext("2d");
    // Ignores what is no color of its own, such as "inherit".
    const read = before => { context.fillStyle = before; context.fillStyle = content; return context.fillStyle; };
    const color = read("#000000");
    return color === read("#ffffff") ? color : "";
  }
  return "";
})()
