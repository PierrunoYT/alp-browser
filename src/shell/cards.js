  // Copyright (C) 2026 PierrunoYT
  // SPDX-License-Identifier: GPL-3.0-or-later
  // Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

  // The cards about tabs and pull requests. Alp shows them in front of the page, next to what the mouse or the keyboard
  // rests on.
  const CARD_DELAY = 500;
  // What the mouse is on, and what has a card.
  let under = null, carded = null;
  let cardTimer, cardNumber = 0, byKeyboard = false;
  // The buttons in a tab tell themselves what they do.
  const itemWithCard = target => state?.previews && !target.closest(".tab button") ? target.closest(".tab, .pull:not(:disabled)") : null;

  function showCard(item) {
    if (!item.isConnected || item.hidden) return;
    const id = [...tabs].find(([, tab]) => tab === item)?.[0];
    const { left, top, bottom } = item.getBoundingClientRect();
    carded = item;
    send("showCard", {
      number: ++cardNumber, target: id === undefined ? { pull: item.dataset.url } : { tab: id }, left, top, bottom,
      keyboard: byKeyboard, events: item.classList.contains("calendar") ? window.comingEvents() : null,
    });
  }
  function restOn(item, keyboard) {
    clearTimeout(cardTimer);
    // The mouse may come back from the card.
    if (item && item === carded) return send("mouseOnTarget", true);
    if (carded) send("mouseOnTarget", false);
    if (!item) return;
    byKeyboard = keyboard;
    cardTimer = setTimeout(showCard, CARD_DELAY, item);
  }
  function closeCard() {
    clearTimeout(cardTimer);
    if (!carded) return;
    carded = null;
    send("hideCard");
  }
  // After the tabs or the settings have changed.
  function checkCard() {
    if (carded && (!carded.isConnected || carded.hidden || !state.previews)) closeCard();
  }
  // After a click or a key, the card only comes back once the mouse has been elsewhere.
  for (const kind of ["pointerdown", "keydown", "wheel"]) document.addEventListener(kind, closeCard, { capture: true, passive: true });
  $("tabs").addEventListener("scroll", closeCard);
  $("tabs").addEventListener("pointerover", event => {
    const item = event.buttons || event.pointerType === "touch" ? null : itemWithCard(event.target);
    if (item === under) return;
    under = item;
    restOn(item, false);
  });
  $("tabs").addEventListener("pointerleave", () => { under = null; restOn(null, false); });
  $("tabs").addEventListener("focusin", event => {
    if (event.target.matches(":focus-visible")) restOn(itemWithCard(event.target), true);
  });
  $("tabs").addEventListener("focusout", () => { if (byKeyboard) closeCard(); });
  window.cardClosed = number => {
    // The next one may be on its way already.
    if (number === cardNumber) carded = null;
    $("card-text").textContent = "";
  };
  // Screen readers only look at the page with the keyboard.
  window.tellCard = text => { $("card-text").textContent = text; };
  // The calendar has arrived.
  window.renewCard = () => { if (carded?.classList.contains("calendar")) showCard(carded); };
