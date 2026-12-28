// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

// Reads calendars in the iCalendar format. This is JavaScript, as the web engine knows all time zones.

const MINUTE = 60_000, HOUR = 60 * MINUTE, DAY = 24 * HOUR;
const WEEKDAYS = ["SU", "MO", "TU", "WE", "TH", "FR", "SA"];
// What a damaged calendar may ask for at most. Alp would stand still while it counts the days.
const LONGEST = 366 * DAY, OLDEST = 100 * 366 * DAY;
const MEETINGS = [
  /https:\/\/meet\.google\.com\/[a-z]{3}-[a-z]{4}-[a-z]{3}[^\s"<>\\]*/i,
  /https:\/\/(?:[\w-]+\.)*zoom\.(?:us|com)\/(?:j|my|w|s)\/[^\s"<>\\]+/i,
  /https:\/\/teams\.(?:microsoft\.com\/(?:l\/meetup-join|meet)|live\.com\/meet)\/[^\s"<>\\]+/i,
  /https:\/\/(?:[\w-]+\.)*webex\.com\/[^\s"<>\\]+/i,
  /https:\/\/(?:meet\.jit\.si|whereby\.com|app\.slack\.com\/huddle)\/[^\s"<>\\]+/i,
];

const formats = new Map();
// How far the time zone is ahead of UTC at this moment.
function offsetOf(zone, time) {
  if (!formats.has(zone)) {
    // A calendar should not name more than a few.
    if (formats.size > 200) formats.clear();
    const fields = { year: "numeric", month: "numeric", day: "numeric", hour: "numeric", minute: "numeric", second: "numeric" };
    let format;
    try {
      format = new Intl.DateTimeFormat("en-US", { timeZone: zone, hourCycle: "h23", ...fields });
    } catch {
      // Some programs have names of their own for time zones. Most events are in the one of the user.
      format = new Intl.DateTimeFormat("en-US", { hourCycle: "h23", ...fields });
    }
    formats.set(zone, format);
  }
  const part = Object.fromEntries(formats.get(zone).formatToParts(time).map(({ type, value }) => [type, Number(value)]));
  return Date.UTC(part.year, part.month - 1, part.day, part.hour, part.minute, part.second) - Math.floor(time / 1000) * 1000;
}

// The moment at which clocks in the time zone show this. `wall` counts as if it was UTC.
function momentOf(wall, zone) {
  if (zone === "UTC") return wall;
  const guess = wall - offsetOf(zone, wall);
  // The first guess is wrong around a change of the clocks.
  return wall - offsetOf(zone, guess);
}

// Reads `20261224T180000Z` and the like. Whole days have no time, and nobody has to join them.
function readTime(value, parameters) {
  const match = value.match(/^(\d{4})(\d\d)(\d\d)T(\d\d)(\d\d)(\d\d)(Z?)$/);
  if (!match) return null;
  const [year, month, day, hour, minute, second] = match.slice(1, 7).map(Number);
  const wall = Date.UTC(year, month - 1, day, hour, minute, second);
  const zone = match[7] ? "UTC" : parameters.TZID ?? "";
  return { wall, zone: zone || undefined, time: momentOf(wall, zone || undefined) };
}

function readDuration(value) {
  const match = value.match(/^P(?:(\d+)W)?(?:(\d+)D)?(?:T(?:(\d+)H)?(?:(\d+)M)?(?:(\d+)S)?)?$/);
  if (!match) return 0;
  const [weeks, days, hours, minutes, seconds] = match.slice(1).map(part => Number(part ?? 0));
  return (weeks * 7 + days) * DAY + hours * HOUR + minutes * MINUTE + seconds * 1000;
}

const unescapeText = text => text.replace(/\\([\\;,nN])/g, (_, char) => /n/i.test(char) ? "\n" : char);

function readEvents(text) {
  const events = [];
  let event = null, depth = 0;
  // Long lines go on in the next one, behind a space.
  for (const line of text.replace(/\r?\n[ \t]/g, "").split(/\r?\n/)) {
    const match = line.match(/^([\w-]+)((?:;[\w-]+=(?:"[^"]*"|[^";:]*))*):(.*)$/);
    if (!match) continue;
    const [, name, rest, value] = match;
    if (name === "BEGIN" && value === "VEVENT") { event = { exceptions: [], texts: [] }; depth = 0; continue; }
    if (!event) continue;
    // An alarm inside an event has a description, too.
    if (name === "BEGIN") { depth++; continue; }
    if (name === "END" && depth) { depth--; continue; }
    if (name === "END") { if (event.start) events.push(event); event = null; continue; }
    if (depth) continue;
    const parameters = Object.fromEntries([...rest.matchAll(/;([\w-]+)=("[^"]*"|[^";:]*)/g)].map(([, key, value]) => [key.toUpperCase(), value.replaceAll('"', "")]));
    if (name === "DTSTART") event.start = readTime(value, parameters);
    else if (name === "DTEND") event.end = readTime(value, parameters);
    else if (name === "DURATION") event.duration = readDuration(value);
    else if (name === "UID") event.id = value;
    else if (name === "SUMMARY") event.title = unescapeText(value);
    else if (name === "STATUS") event.cancelled = value === "CANCELLED";
    else if (name === "RRULE") event.rule = Object.fromEntries(value.split(";").map(part => part.split("=")));
    else if (name === "EXDATE") event.exceptions.push(...value.split(",").map(value => readTime(value, parameters)?.time));
    else if (name === "RECURRENCE-ID") event.replaces = readTime(value, parameters)?.time;
    if (["LOCATION", "URL", "DESCRIPTION", "X-GOOGLE-CONFERENCE"].includes(name)) event.texts.push(unescapeText(value));
  }
  return events;
}

// Whether an event that repeats takes place on this day. Days are the midnights of the clocks at the event.
function isOnDay(rule, first, day) {
  const interval = Math.max(1, Math.trunc(Number(rule.INTERVAL)) || 1);
  const [a, b] = [new Date(first), new Date(day)];
  const days = Math.round((day - first) / DAY);
  if (days < 0) return false;
  const byDay = rule.BYDAY?.split(",");
  const [year, month] = [b.getUTCFullYear(), b.getUTCMonth()];
  const years = year - a.getUTCFullYear();
  const months = years * 12 + month - a.getUTCMonth();
  const byMonth = rule.BYMONTH?.split(",").map(number => Number(number) - 1);
  if (byMonth && !byMonth.includes(month)) return false;
  const isWeekday = () => !byDay || byDay.some(name => name.slice(-2) === WEEKDAYS[b.getUTCDay()]);
  const listed = rule.BYMONTHDAY?.split(",").map(Number);
  const lastOf = month => new Date(Date.UTC(year, month + 1, 0)).getUTCDate();
  // `-1` is the last day of a month.
  const isListed = (date, last) => !listed || listed.some(number => number === date || number + last + 1 === date);
  // Whether the rule names this day of the months that belong together. `2TU` is the second Tuesday of a month, and
  // `-1FR` the last Friday.
  const isIn = together => {
    const datesOf = month => {
      const last = lastOf(month);
      const fits = date => {
        if (!isListed(date, last)) return false;
        if (!byDay) return listed ? true : date === a.getUTCDate();
        const weekday = WEEKDAYS[new Date(Date.UTC(year, month, date)).getUTCDay()];
        const [fromStart, fromEnd] = [Math.ceil(date / 7), -Math.ceil((last - date + 1) / 7)];
        return byDay.some(name => {
          const number = Number(name.slice(0, -2)) || null;
          return name.slice(-2) === weekday && (!number || number === fromStart || number === fromEnd);
        });
      };
      return { last, fits };
    };
    if (!together.includes(month) || !datesOf(month).fits(b.getUTCDate())) return false;
    if (!rule.BYSETPOS) return true;
    // Only some of all these days, such as the last one that is no weekend.
    const dates = together.flatMap(month => {
      const { last, fits } = datesOf(month);
      return Array.from({ length: last }, (_, index) => index + 1).filter(fits).map(date => Date.UTC(year, month, date));
    });
    const place = dates.indexOf(Date.UTC(year, month, b.getUTCDate()));
    return rule.BYSETPOS.split(",").map(Number).some(number => number === place + 1 || number === place - dates.length);
  };
  switch (rule.FREQ) {
    case "DAILY": return days % interval === 0 && isWeekday() && isListed(b.getUTCDate(), lastOf(month));
    case "WEEKLY": {
      const starts = WEEKDAYS.indexOf(rule.WKST ?? "MO");
      const weekOf = date => (date - ((new Date(date).getUTCDay() - starts + 7) % 7) * DAY) / DAY / 7;
      const isRight = byDay ? isWeekday() : a.getUTCDay() === b.getUTCDay();
      return isRight && Math.round(weekOf(day) - weekOf(first)) % interval === 0;
    }
    case "MONTHLY": return months % interval === 0 && isIn([month]);
    case "YEARLY": return years % interval === 0 && isIn(byMonth?.sort((a, b) => a - b) ?? [a.getUTCMonth()]);
    default: return false;
  }
}

// The events between two moments, the first one first.
function eventsBetween(text, from, to) {
  const events = readEvents(text);
  const replaced = new Set(events.filter(event => event.replaces).map(event => `${event.id} ${event.replaces}`));
  const found = [];
  for (const event of events) {
    if (event.cancelled) continue;
    const { start, rule } = event;
    const length = Math.min(LONGEST, Math.max(0, event.end ? event.end.time - start.time : event.duration ?? 0));
    const add = time => {
      if (time + length < from || time > to) return;
      const meeting = MEETINGS.map(kind => event.texts.map(text => text.match(kind)?.[0]).find(Boolean)).find(Boolean);
      found.push({ key: `${event.id} ${time}`, title: event.title || "Event", start: time, end: time + length, meeting: meeting ?? null });
    };
    if (!rule || event.replaces) { add(start.time); continue; }
    const midnight = Math.floor(start.wall / DAY) * DAY;
    const until = rule.UNTIL ? readTime(rule.UNTIL, {})?.time ?? Date.parse(rule.UNTIL.replace(/^(\d{4})(\d\d)(\d\d)$/, "$1-$2-$3T23:59:59")) : Infinity;
    const count = Number(rule.COUNT ?? Infinity);
    if (Number.isFinite(count) && to - midnight > OLDEST) continue;
    // Counting needs all days since the first one. Otherwise, those around the wanted time are enough.
    const near = Math.floor((from + offsetOf(start.zone, from)) / DAY) * DAY - DAY - length;
    let taken = 0;
    const firstDay = Number.isFinite(count) ? midnight : Math.max(midnight, Math.floor(near / DAY) * DAY);
    for (let day = firstDay; day <= to + 2 * DAY; day += DAY) {
      if (!isOnDay(rule, midnight, day)) continue;
      if (++taken > count) break;
      const time = momentOf(day + start.wall - midnight, start.zone);
      if (time > until) break;
      if (!event.exceptions.includes(time) && !replaced.has(`${event.id} ${time}`)) add(time);
    }
  }
  return found.sort((a, b) => a.start - b.start || a.title.localeCompare(b.title));
}
