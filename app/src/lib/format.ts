/**
 * Times and durations, worded for people. Everything takes the moment and the zone as
 * arguments, so nothing here reads the clock.
 */

export interface Zone {
  /** A BCP 47 tag; the system's when absent. */
  locale?: string;
  /** An IANA zone; the system's when absent. */
  timeZone?: string;
}

const MINUTE = 60;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

const plural = (count: number, unit: string) => `${count} ${unit}${count === 1 ? "" : "s"}`;

/** Whole units, largest first, at most two: `2 hours 5 minutes`, `3 days`. */
function spell(minutes: number): string {
  const days = Math.floor(minutes / (DAY / MINUTE));
  const hours = Math.floor(minutes / 60) % 24;
  const rest = minutes % 60;
  if (days > 0)
    return hours > 0 ? `${plural(days, "day")} ${plural(hours, "hour")}` : plural(days, "day");
  if (hours > 0) {
    return rest > 0 ? `${plural(hours, "hour")} ${plural(rest, "minute")}` : plural(hours, "hour");
  }
  return plural(rest, "minute");
}

/** How long something has lasted: `less than a minute`, `12 minutes`, `1 hour 5 minutes`. */
export function elapsed(seconds: number): string {
  if (seconds < MINUTE) return "less than a minute";
  return spell(Math.floor(seconds / MINUTE));
}

/** How long is left, rounded up so that it never reads as over early. */
export function remaining(seconds: number): string {
  if (seconds <= 0) return "ending now";
  if (seconds < MINUTE) return "less than a minute left";
  return `${spell(Math.ceil(seconds / MINUTE))} left`;
}

/** What a duration picked in the window is called: `30 minutes`, `4 hours`. */
export function span(seconds: number): string {
  return spell(Math.round(seconds / MINUTE));
}

function parts(epoch: number, zone: Zone, options: Intl.DateTimeFormatOptions) {
  const format = new Intl.DateTimeFormat(zone.locale, {
    ...options,
    ...(zone.timeZone ? { timeZone: zone.timeZone } : {}),
  });
  return Object.fromEntries(format.formatToParts(epoch * 1000).map((p) => [p.type, p.value]));
}

/** `19:30`, on the 24-hour clock the daemon's own messages use. */
export function hhmm(epoch: number, zone: Zone): string {
  const p = parts(epoch, zone, { hour: "2-digit", minute: "2-digit", hourCycle: "h23" });
  return `${p.hour}:${p.minute}`;
}

/** The calendar day `epoch` falls on in the zone, as a number of days. */
function dayNumber(epoch: number, zone: Zone): number {
  const p = parts(epoch, zone, { year: "numeric", month: "numeric", day: "numeric" });
  return Math.round(Date.UTC(Number(p.year), Number(p.month) - 1, Number(p.day)) / (DAY * 1000));
}

/**
 * A moment as someone would say it at `now`: `19:30` today, `tomorrow 09:30`,
 * `yesterday 22:10`, `Mon 09:12` within a week, and `21 Dec 09:12` beyond.
 */
export function moment(epoch: number, now: number, zone: Zone): string {
  const time = hhmm(epoch, zone);
  const days = dayNumber(epoch, zone) - dayNumber(now, zone);
  if (days === 0) return time;
  if (days === 1) return `tomorrow ${time}`;
  if (days === -1) return `yesterday ${time}`;
  if (Math.abs(days) < 7) return `${parts(epoch, zone, { weekday: "short" }).weekday} ${time}`;
  const p = parts(epoch, zone, { day: "numeric", month: "short" });
  return `${p.day} ${p.month} ${time}`;
}

/**
 * The next time the clock in the zone reads `clock` (`19:30`), at or after `now`. For a daemon
 * that gives an override's end only as a time of day. Null when `clock` is not a time.
 */
export function nextTimeOfDay(clock: string, now: number, zone: Zone): number | null {
  const match = /^(\d{2}):(\d{2})$/.exec(clock);
  if (!match) return null;
  const target = Number(match[1]) * 60 + Number(match[2]);
  if (target >= DAY / MINUTE) return null;
  const [hour, minute] = hhmm(now, zone).split(":").map(Number);
  const current = (hour ?? 0) * 60 + (minute ?? 0);
  const ahead = (target - current + DAY / MINUTE) % (DAY / MINUTE);
  return (Math.floor(now / MINUTE) + ahead) * MINUTE;
}

/** The longest override the window offers to type in. The CLI takes longer ones. */
export const LONGEST_CUSTOM = 7 * DAY;

/** A typed length in seconds, or what is wrong with it. An empty field is nothing. */
export function customSeconds(
  hours: string,
  minutes: string,
): { seconds: number } | { error: string } {
  const fields = [hours.trim() || "0", minutes.trim() || "0"];
  if (!fields.every((field) => /^\d+$/.test(field))) return { error: "Enter whole numbers." };
  const seconds = Number(fields[0]) * HOUR + Number(fields[1]) * MINUTE;
  if (seconds === 0) return { error: "Enter at least 1 minute." };
  if (seconds > LONGEST_CUSTOM) return { error: "At most 7 days. Use “Until I say” for longer." };
  return { seconds };
}
