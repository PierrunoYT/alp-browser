(action => {
  // Copyright (C) 2026 PierrunoYT
  // SPDX-License-Identifier: GPL-3.0-or-later
  // Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

  // Some sites keep their player in a shadow tree. Frames of other sites are out of reach.
  const found = [];
  const search = root => {
    found.push(...root.querySelectorAll("video, audio"));
    for (const element of root.querySelectorAll("*")) if (element.shadowRoot) search(element.shadowRoot);
  };
  search(document);
  const plays = media => !media.paused && !media.ended;
  // Silent videos are decoration, unless there is nothing else.
  const playing = found.filter(plays);
  const loud = playing.filter(media => !media.muted && media.volume > 0);
  const size = media => media.clientWidth * media.clientHeight;
  const stopped = found.filter(media => media.paused && media.currentTime > 0 && !media.ended);
  // What the user has controlled last, wherever they have left it.
  const last = found.filter(media => media === window.alpMedia);
  // Decoration may still play while that is paused.
  const isPaused = last.length > 0 && !last[0].ended;
  const quiet = isPaused ? last : playing.length ? playing : last.length ? last : stopped;
  const [main] = [...(loud.length ? loud : quiet)].sort((a, b) => size(b) - size(a));
  if (action === "land") {
    if (document.pictureInPictureElement) document.exitPictureInPicture().catch(() => {});
    for (const media of found) {
      if (media.webkitPresentationMode === "picture-in-picture") media.webkitSetPresentationMode("inline");
    }
    return "none";
  }
  if (["float", "leave", "follow"].includes(action)) {
    // When the user leaves the page, only what they watch comes along.
    const [video] = (action === "float" ? [...loud, ...playing, ...stopped] : loud)
      .filter(media => media instanceof HTMLVideoElement && media.videoWidth > 0 && !media.disablePictureInPicture)
      .sort((a, b) => size(b) - size(a));
    if (!video) return "none";
    const isStandard = document.pictureInPictureEnabled && video.requestPictureInPicture;
    if (!isStandard && !video.webkitSupportsPresentationMode?.("picture-in-picture")) return "none";
    if (action !== "leave") {
      if (isStandard) video.requestPictureInPicture().catch(() => {});
      else video.webkitSetPresentationMode("picture-in-picture");
    }
    return "floating";
  }
  if (!main) return "none";
  window.alpMedia = main;
  if (action === "toggle") {
    if (!plays(main)) {
      main.play().catch(() => {});
      return "playing";
    }
    for (const media of loud.length ? loud : [main]) media.pause();
    return "paused";
  }
  const time = main.currentTime + (action === "back" ? -10 : 10);
  main.currentTime = Math.max(0, Number.isFinite(main.duration) ? Math.min(time, main.duration) : time);
  return plays(main) ? "playing" : "paused";
})
