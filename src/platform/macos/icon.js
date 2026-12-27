// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

// Loads the icon of the page and returns the address of a small PNG file with it, or nothing. This is the body of a
// function.
const side = 32, maxBytes = 1000000, maxTries = 4, patience = 10000;

// Icons that are a little too large look better than those that are too small.
const cost = link => {
  const sizes = (link.getAttribute("sizes") ?? "").split(/\s+/).map(size => parseInt(size)).filter(size => size > 0);
  const costs = sizes.map(size => size >= side ? size - side : 1000 - size);
  return costs.length ? Math.min(...costs) : /svg/i.test(link.type) ? 10 : 50;
};

async function load(address) {
  const stop = new AbortController();
  const timer = setTimeout(() => stop.abort(), patience);
  try {
    const response = await fetch(address, { signal: stop.signal, cache: "force-cache" });
    if (!response.ok) return null;
    const reader = response.body.getReader();
    const parts = [];
    let size = 0;
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      size += value.length;
      if (size > maxBytes) { stop.abort(); return null; }
      parts.push(value);
    }
    return await draw(new Blob(parts, { type: response.headers.get("Content-Type") ?? "" }));
  } catch {
    // Other servers may not let the page read their files.
    return null;
  } finally {
    clearTimeout(timer);
  }
}

async function draw(file) {
  let picture;
  try {
    picture = await createImageBitmap(file);
  } catch {
    // This is the only way for SVG files. Some pages do not allow it.
    const address = URL.createObjectURL(file);
    try {
      picture = new Image(side, side);
      picture.src = address;
      await picture.decode();
    } finally {
      URL.revokeObjectURL(address);
    }
  }
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = side;
  const [width, height] = [picture.naturalWidth || picture.width, picture.naturalHeight || picture.height];
  const scale = side / Math.max(width, height);
  const context = canvas.getContext("2d");
  context.imageSmoothingQuality = "high";
  context.drawImage(picture, (side - width * scale) / 2, (side - height * scale) / 2, width * scale, height * scale);
  return canvas.toDataURL("image/png");
}

const links = [...document.querySelectorAll('link[rel~="icon" i][href]')]
  .filter(link => /^(https?|data):/.test(link.href) && (!link.media || matchMedia(link.media).matches));
// This is how a page says that it has none.
if (links.some(link => link.href === "data:,")) return "";
const addresses = links.sort((a, b) => cost(a) - cost(b)).slice(0, maxTries).map(link => link.href);
for (const address of new Set([...addresses, new URL("/favicon.ico", location.href).href])) {
  const icon = await load(address);
  if (icon) return icon;
}
return "";
