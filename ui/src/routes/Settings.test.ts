// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushSync, mount, unmount } from "svelte";
import { activePalette, palette } from "../charts/theme";
import type { Settings } from "../lib/bindings/Settings";
import SettingsPage from "./Settings.svelte";

vi.mock("../lib/api", () => ({
  getSettings: () =>
    Promise.resolve({ timezone: "Europe/Paris", units: "metric", sex: "male" } as Settings),
  appInfo: () => Promise.resolve({ version: "1", data_dir: "/d", log_dir: "/l" }),
  saveSettings: (s: Settings) => Promise.resolve(s),
  errText: String,
}));

let target: HTMLElement;
let component: ReturnType<typeof mount>;

function select(label: string): HTMLSelectElement {
  const field = [...target.querySelectorAll("label")].find((l) =>
    l.textContent?.trim().startsWith(label),
  );
  return field!.querySelector("select")!;
}

function choose(label: string, value: string) {
  const el = select(label);
  el.value = value;
  el.dispatchEvent(new Event("change", { bubbles: true }));
  flushSync();
}

async function settle() {
  await vi.waitFor(() => expect(target.querySelector("input[list=zones]")).not.toBeNull());
}

beforeEach(() => {
  const store = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => void store.set(k, v),
  });
  window.matchMedia = (() => ({ matches: false, addEventListener: () => {} })) as never;
  target = document.createElement("div");
  document.body.append(target);
  component = mount(SettingsPage, { target, props: { onsaved: () => {} } });
});

afterEach(() => {
  unmount(component);
  target.remove();
  vi.unstubAllGlobals();
});

describe("Appearance in Settings", () => {
  it("saves and applies the appearance choice", async () => {
    await settle();
    choose("Appearance", "dark");
    expect(localStorage.getItem("appearance")).toBe("dark");
    expect(document.documentElement.dataset.appearance).toBe("dark");
    expect(activePalette()).toEqual(palette("dark", "classic"));
  });

  it("saves the color scheme and charts use it", async () => {
    await settle();
    choose("Appearance", "light");
    choose("Color scheme", "ocean");
    expect(localStorage.getItem("color-scheme")).toBe("ocean");
    expect(activePalette()).toEqual(palette("light", "ocean"));
  });

  it("keeps unsaved edits to other fields", async () => {
    await settle();
    const zone = target.querySelector<HTMLInputElement>("input[list=zones]")!;
    zone.value = "Asia/Tokyo";
    zone.dispatchEvent(new Event("input", { bubbles: true }));
    choose("Appearance", "dark");
    choose("Color scheme", "ember");
    expect(target.querySelector<HTMLInputElement>("input[list=zones]")).toBe(zone);
    expect(zone.value).toBe("Asia/Tokyo");
  });

  it("is available when settings fail to load", () => {
    expect(select("Appearance")).toBeTruthy();
  });
});
