export type Appearance = "light" | "dark" | "system";
export type ResolvedAppearance = "light" | "dark";

export type ColorScheme = "classic" | "ocean" | "ember";

export const COLOR_SCHEMES: readonly ColorScheme[] = ["classic", "ocean", "ember"];
export const APPEARANCE_KEY = "appearance";
export const SCHEME_KEY = "color-scheme";
const DARK_QUERY = "(prefers-color-scheme: dark)";

function isAppearance(value: unknown): value is Appearance {
  return value === "light" || value === "dark" || value === "system";
}

export function loadAppearance(): Appearance {
  const saved = localStorage.getItem(APPEARANCE_KEY);
  return isAppearance(saved) ? saved : "system";
}

function isColorScheme(value: unknown): value is ColorScheme {
  return COLOR_SCHEMES.some((scheme) => scheme === value);
}

export function loadScheme(): ColorScheme {
  const saved = localStorage.getItem(SCHEME_KEY);
  return isColorScheme(saved) ? saved : "classic";
}

export function saveScheme(scheme: ColorScheme): void {
  localStorage.setItem(SCHEME_KEY, scheme);
}

export const APPEARANCES: readonly Appearance[] = ["light", "dark", "system"];

export function saveAppearance(appearance: Appearance): void {
  localStorage.setItem(APPEARANCE_KEY, appearance);
}

export function resolveAppearance(appearance: Appearance): ResolvedAppearance {
  if (appearance !== "system") return appearance;
  return window.matchMedia(DARK_QUERY).matches ? "dark" : "light";
}

export function applyAppearance(appearance: Appearance): void {
  document.documentElement.dataset.appearance = resolveAppearance(appearance);
}

export function setAppearance(appearance: Appearance): void {
  saveAppearance(appearance);
  applyAppearance(appearance);
}

export function initAppearance(): void {
  applyAppearance(loadAppearance());
  window.matchMedia(DARK_QUERY).addEventListener("change", () => {
    applyAppearance(loadAppearance());
  });
}
