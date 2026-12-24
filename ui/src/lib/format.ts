// Display formatting and unit conversion only. Metrics are computed in Rust, never here.
import type { Units } from "./bindings/Units";

const M_PER_MI = 1609.344;
const LB_PER_KG = 2.2046226218;

export const dash = "–";

export function distance(m: number | null | undefined, u: Units, digits = 1): string {
  if (m == null) return dash;
  return u === "imperial"
    ? `${(m / M_PER_MI).toFixed(digits)} mi`
    : `${(m / 1000).toFixed(digits)} km`;
}

/** Distance as a number in the display unit (km or mi), for chart axes. */
export const distanceValue = (m: number, u: Units): number =>
  u === "imperial" ? m / M_PER_MI : m / 1000;

/** Pace from seconds per km to "m:ss /km" or "/mi". */
export function pace(sPerKm: number | null | undefined, u: Units): string {
  if (sPerKm == null || !isFinite(sPerKm) || sPerKm <= 0) return dash;
  const s = u === "imperial" ? sPerKm * (M_PER_MI / 1000) : sPerKm;
  return `${clock(s)} ${u === "imperial" ? "/mi" : "/km"}`;
}

/** Pace in display units as seconds (for chart axes). */
export const paceValue = (sPerKm: number, u: Units): number =>
  u === "imperial" ? sPerKm * (M_PER_MI / 1000) : sPerKm;

/** Seconds → "m:ss" (or "h:mm:ss" past an hour). */
export function clock(totalS: number): string {
  const s = Math.round(totalS);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const ss = String(s % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${ss}` : `${m}:${ss}`;
}

/** Seconds → "7h 05m" / "42m". */
export function duration(s: number | null | undefined): string {
  if (s == null) return dash;
  const m = Math.round(s / 60);
  const h = Math.floor(m / 60);
  return h > 0 ? `${h}h ${String(m % 60).padStart(2, "0")}m` : `${m}m`;
}

export function weight(kg: number | null | undefined, u: Units, digits = 1): string {
  if (kg == null) return dash;
  return u === "imperial" ? `${(kg * LB_PER_KG).toFixed(digits)} lb` : `${kg.toFixed(digits)} kg`;
}

export const weightValue = (kg: number, u: Units): number =>
  u === "imperial" ? kg * LB_PER_KG : kg;

export const weightToKg = (v: number, u: Units): number => (u === "imperial" ? v / LB_PER_KG : v);

export function convertWeightInput(text: string, from: Units, to: Units): string {
  const v = Number(text);
  if (text.trim() === "" || !Number.isFinite(v)) return text;
  return weightValue(weightToKg(v, from), to).toFixed(1);
}

const MIN_GOAL_KG = 20;
const MAX_GOAL_KG = 500;

export function parseWeightGoal(text: string, u: Units): number | null {
  if (text.trim() === "") return null;
  const value = Number(text);
  const lo = Math.ceil(weightValue(MIN_GOAL_KG, u));
  const hi = Math.floor(weightValue(MAX_GOAL_KG, u));
  if (!Number.isFinite(value) || value < lo || value > hi)
    throw `Weight goal must be a number from ${lo} to ${hi}, or empty.`;
  return weightToKg(value, u);
}

export function num(v: number | null | undefined, digits = 0, unit = ""): string {
  if (v == null || !isFinite(v)) return dash;
  return `${v.toFixed(digits)}${unit ? ` ${unit}` : ""}`;
}

export function signed(v: number | null | undefined, digits = 0, unit = ""): string {
  if (v == null || !isFinite(v)) return dash;
  const s = v > 0 ? "+" : v < 0 ? "−" : "±";
  return `${s}${Math.abs(v).toFixed(digits)}${unit ? ` ${unit}` : ""}`;
}

/** A local calendar date "YYYY-MM-DD" as a Date at UTC midnight (formatted with timeZone UTC). */
function utcDate(iso: string): Date {
  const [y = 1970, m = 1, d = 1] = iso.split("-").map(Number);
  return new Date(Date.UTC(y, m - 1, d));
}

export function dayWithYear(iso: string, today: string): string {
  const sameYear = iso.slice(0, 4) === today.slice(0, 4);
  return sameYear ? day(iso) : `${day(iso)} ${iso.slice(0, 4)}`;
}

/** "2026-12-03" → "Thu 3 Dec". Dates are local calendar dates from the backend: no time zone math. */
export function day(iso: string): string {
  const dt = utcDate(iso);
  return dt.toLocaleDateString("en-GB", {
    weekday: "short",
    day: "numeric",
    month: "short",
    timeZone: "UTC",
  });
}

/** "2026-12-03" plus `n` calendar days. */
export function shiftDay(iso: string, n: number): string {
  const dt = utcDate(iso);
  dt.setUTCDate(dt.getUTCDate() + n);
  return dt.toISOString().slice(0, 10);
}

/** The day `by` days from `from`, or null (follow today) once it reaches `today`. */
export function stepDay(from: string, by: number, today: string): string | null {
  const next = shiftDay(from, by);
  return today !== "" && next >= today ? null : next;
}

/** Short axis label: "3 Dec". */
export function shortDay(iso: string): string {
  return utcDate(iso).toLocaleDateString("en-GB", {
    day: "numeric",
    month: "short",
    timeZone: "UTC",
  });
}

/** UTC timestamp → local time of day in the viewer's zone, "07:30". */
export function timeOfDay(utc: string): string {
  return new Date(utc).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
}

/** UTC timestamp → "3 Dec, 07:30" (viewer's zone), or "never". */
export function when(utc: string | null | undefined): string {
  if (!utc) return "never";
  const d = new Date(utc);
  return d.toLocaleString("en-GB", {
    day: "numeric",
    month: "short",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export const sourceName = (s: string): string =>
  ({ strava: "Strava", whoop: "WHOOP", apple_health: "Apple Health" })[s] ?? s;
