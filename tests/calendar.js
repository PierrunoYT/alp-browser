// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

// Tests `src/calendar.js`. Run it with `node tests/calendar.js`.

const assert = require("node:assert");
const { readFileSync } = require("node:fs");
const { join } = require("node:path");

const source = readFileSync(join(__dirname, "../src/calendar.js"), "utf8");
const { eventsBetween } = new Function(`${source}\nreturn { eventsBetween };`)();

const calendar = (...events) =>
  `BEGIN:VCALENDAR\r\n${events.map(lines => `BEGIN:VEVENT\r\n${lines.join("\r\n")}\r\nEND:VEVENT\r\n`).join("")}END:VCALENDAR\r\n`;

function check(name, events, from, to, expected) {
  const found = eventsBetween(calendar(...events), Date.parse(from), Date.parse(to));
  assert.deepStrictEqual(found.map(({ start, title }) => `${new Date(start).toISOString().slice(0, 16)} ${title}`), expected, name);
}

check("text", [["UID:1", "DTSTART:20261226T100000Z", "DTEND:20261226T110000Z", "SUMMARY:Tea\\, then\\; cake"]],
  "2026-12-26T00:00Z", "2026-12-27T00:00Z", ["2026-12-26T10:00 Tea, then; cake"]);
check("a time zone in winter", [["UID:1", "DTSTART;TZID=Europe/Berlin:20261226T100000", "SUMMARY:A"]],
  "2026-12-26T00:00Z", "2026-12-27T00:00Z", ["2026-12-26T09:00 A"]);
check("a time zone in summer", [["UID:1", "DTSTART;TZID=Europe/Berlin:20260701T100000", "SUMMARY:A"]],
  "2026-07-01T00:00Z", "2026-07-02T00:00Z", ["2026-07-01T08:00 A"]);
check("the hour stays when the clocks change",
  [["UID:1", "DTSTART;TZID=Europe/Berlin:20260601T100000", "RRULE:FREQ=WEEKLY;BYDAY=MO,WE", "SUMMARY:A"]],
  "2026-12-21T00:00Z", "2026-12-24T00:00Z", ["2026-12-21T09:00 A", "2026-12-23T09:00 A"]);
check("every second week", [["UID:1", "DTSTART:20261201T100000Z", "RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=TU", "SUMMARY:A"]],
  "2026-12-01T00:00Z", "2026-12-31T00:00Z", ["2026-12-01T10:00 A", "2026-12-15T10:00 A", "2026-12-29T10:00 A"]);
check("a number of times", [["UID:1", "DTSTART:20261224T100000Z", "RRULE:FREQ=DAILY;COUNT=3", "SUMMARY:A"]],
  "2026-12-25T00:00Z", "2026-12-31T00:00Z", ["2026-12-25T10:00 A", "2026-12-26T10:00 A"]);
check("an end and an exception",
  [["UID:1", "DTSTART:20261220T100000Z", "RRULE:FREQ=DAILY;UNTIL=20261224T100000Z", "EXDATE:20261222T100000Z", "SUMMARY:A"]],
  "2026-12-21T00:00Z", "2026-12-31T00:00Z", ["2026-12-21T10:00 A", "2026-12-23T10:00 A", "2026-12-24T10:00 A"]);
check("one that was moved, and one that was cancelled", [
  ["UID:1", "DTSTART:20261220T100000Z", "RRULE:FREQ=DAILY", "SUMMARY:A"],
  ["UID:1", "RECURRENCE-ID:20261222T100000Z", "DTSTART:20261222T150000Z", "SUMMARY:A later"],
  ["UID:1", "RECURRENCE-ID:20261223T100000Z", "DTSTART:20261223T100000Z", "STATUS:CANCELLED", "SUMMARY:A"],
], "2026-12-22T00:00Z", "2026-12-24T23:00Z", ["2026-12-22T15:00 A later", "2026-12-24T10:00 A"]);
check("the second Tuesday and the last Friday", [
  ["UID:1", "DTSTART:20260113T100000Z", "RRULE:FREQ=MONTHLY;BYDAY=2TU", "SUMMARY:T"],
  ["UID:2", "DTSTART:20260130T100000Z", "RRULE:FREQ=MONTHLY;BYDAY=-1FR", "SUMMARY:F"],
], "2026-12-01T00:00Z", "2026-12-31T00:00Z", ["2026-12-08T10:00 T", "2026-12-25T10:00 F"]);
check("the last working day, and the first one", [
  ["UID:1", "DTSTART:20260130T100000Z", "RRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1", "SUMMARY:Last"],
  ["UID:2", "DTSTART:20260101T120000Z", "RRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=1", "SUMMARY:First"],
], "2026-10-15T00:00Z", "2026-12-15T00:00Z",
  ["2026-10-30T10:00 Last", "2026-11-02T12:00 First", "2026-11-30T10:00 Last", "2026-12-01T12:00 First"]);
check("the second Tuesday, told in another way",
  [["UID:1", "DTSTART:20260113T100000Z", "RRULE:FREQ=MONTHLY;BYDAY=TU;BYSETPOS=2", "SUMMARY:T"]],
  "2026-12-01T00:00Z", "2026-12-31T00:00Z", ["2026-12-08T10:00 T"]);
check("the last day of each month",
  [["UID:1", "DTSTART:20260131T100000Z", "RRULE:FREQ=MONTHLY;BYMONTHDAY=28,29,30,31;BYSETPOS=-1", "SUMMARY:M"]],
  "2026-11-01T00:00Z", "2026-12-31T23:00Z", ["2026-11-30T10:00 M", "2026-12-31T10:00 M"]);
check("only some days of the month", [
  ["UID:1", "DTSTART:20270101T100000Z", "RRULE:FREQ=DAILY;BYMONTHDAY=1;COUNT=3", "SUMMARY:First"],
  ["UID:2", "DTSTART:20270131T120000Z", "RRULE:FREQ=DAILY;BYMONTHDAY=-1", "SUMMARY:Last"],
], "2027-01-01T00:00Z", "2027-04-15T00:00Z", [
  "2027-01-01T10:00 First", "2027-01-31T12:00 Last", "2027-02-01T10:00 First", "2027-02-28T12:00 Last",
  "2027-03-01T10:00 First", "2027-03-31T12:00 Last",
]);
check("the 31st, and every year", [
  ["UID:1", "DTSTART:20260131T100000Z", "RRULE:FREQ=MONTHLY", "SUMMARY:M"],
  ["UID:2", "DTSTART:20201231T120000Z", "RRULE:FREQ=YEARLY", "SUMMARY:Y"],
], "2026-11-01T00:00Z", "2027-01-01T00:00Z", ["2026-12-31T10:00 M", "2026-12-31T12:00 Y"]);
check("several months of a year", [
  ["UID:1", "DTSTART:20250115T100000Z", "RRULE:FREQ=YEARLY;BYMONTH=7,1", "SUMMARY:Y"],
  ["UID:2", "DTSTART:20250120T100000Z", "RRULE:FREQ=YEARLY;INTERVAL=2;BYMONTH=1,7", "SUMMARY:Second"],
  ["UID:3", "DTSTART:20250106T100000Z", "RRULE:FREQ=YEARLY;BYMONTH=6,7;BYDAY=1MO", "SUMMARY:Monday"],
  ["UID:4", "DTSTART:20250110T100000Z", "RRULE:FREQ=YEARLY;BYMONTH=1,7;COUNT=3", "SUMMARY:Three"],
], "2026-01-01T00:00Z", "2027-07-31T00:00Z", [
  "2026-01-10T10:00 Three", "2026-01-15T10:00 Y", "2026-06-01T10:00 Monday", "2026-07-06T10:00 Monday",
  "2026-07-15T10:00 Y",
  "2027-01-15T10:00 Y", "2027-01-20T10:00 Second", "2027-06-07T10:00 Monday", "2027-07-05T10:00 Monday",
  "2027-07-15T10:00 Y", "2027-07-20T10:00 Second",
]);
check("the first and the last of these days in a year",
  [["UID:1", "DTSTART:20260105T100000Z", "RRULE:FREQ=YEARLY;BYMONTH=1,7;BYDAY=MO;BYSETPOS=1,-1", "SUMMARY:A"]],
  "2026-01-01T00:00Z", "2026-12-31T00:00Z", ["2026-01-05T10:00 A", "2026-07-27T10:00 A"]);
check("whole days", [["UID:1", "DTSTART;VALUE=DATE:20261226", "SUMMARY:Holiday"]],
  "2026-12-26T00:00Z", "2026-12-27T00:00Z", []);
check("another day in another time zone",
  [["UID:1", "DTSTART;TZID=America/Los_Angeles:20261201T200000", "RRULE:FREQ=DAILY", "SUMMARY:A"]],
  "2026-12-26T00:00Z", "2026-12-26T23:59Z", ["2026-12-26T04:00 A"]);
assert.deepStrictEqual(eventsBetween("<html>no calendar</html>", 0, 1), []);

// A damaged calendar must not keep Alp busy.
const started = Date.now();
check("no events in a damaged calendar", Array.from({ length: 200 }, (_, index) => [
  [`UID:${index}`, "DTSTART:00010101T000000Z", "RRULE:FREQ=DAILY;INTERVAL=0;COUNT=9999999", "SUMMARY:A"],
  [`UID:${index}`, "DTSTART:00010101T000000Z", "DURATION:P9999999D", "RRULE:FREQ=YEARLY;BYMONTH=13", "SUMMARY:B"],
][index % 2]), "2026-12-26T00:00Z", "2026-12-27T00:00Z", []);
assert(Date.now() - started < 3000, "this took too long");

const meeting = (...lines) => eventsBetween(calendar(["UID:1", "DTSTART:20261226T100000Z", ...lines]),
  Date.parse("2026-12-26T00:00Z"), Date.parse("2026-12-27T00:00Z"))[0].meeting;
assert.strictEqual(meeting("DESCRIPTION:Join: https://us02web.zoom.us/j/123\r\n 456?pwd=a.b\\nSee you"),
  "https://us02web.zoom.us/j/123456?pwd=a.b");
assert.strictEqual(meeting("LOCATION:https://meet.google.com/abc-defg-hij"), "https://meet.google.com/abc-defg-hij");
assert.strictEqual(meeting("LOCATION:https://evil.test/zoom.us/j/1"), null);
// The text of an alarm is not that of the event.
assert.strictEqual(meeting("BEGIN:VALARM", "DESCRIPTION:https://meet.google.com/abc-defg-hij", "END:VALARM"), null);

console.log("The calendar is read correctly");
