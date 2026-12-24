import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  applyAppearance,
  initAppearance,
  loadAppearance,
  resolveAppearance,
  saveAppearance,
  setAppearance,
} from "./appearance";

function stubStorage() {
  const data = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => void data.set(key, value),
  });
}

function stubMedia(initiallyDark: boolean) {
  let dark = initiallyDark;
  const listeners: Array<() => void> = [];
  vi.stubGlobal("window", {
    matchMedia: () => ({
      get matches() {
        return dark;
      },
      addEventListener: (_: string, listener: () => void) => listeners.push(listener),
    }),
  });
  return (next: boolean) => {
    dark = next;
    listeners.forEach((listener) => listener());
  };
}

function stubDocument() {
  const root = { dataset: {} as Record<string, string> };
  vi.stubGlobal("document", { documentElement: root });
  return root;
}

beforeEach(stubStorage);
afterEach(() => vi.unstubAllGlobals());

describe("appearance storage", () => {
  it("defaults to system", () => {
    expect(loadAppearance()).toBe("system");
  });

  it("round-trips a saved value", () => {
    saveAppearance("dark");
    expect(loadAppearance()).toBe("dark");
    saveAppearance("light");
    expect(loadAppearance()).toBe("light");
  });

  it("ignores an invalid saved value", () => {
    localStorage.setItem("appearance", "purple");
    expect(loadAppearance()).toBe("system");
  });
});

describe("appearance resolution", () => {
  it("resolves system from the media query", () => {
    const setDark = stubMedia(true);
    expect(resolveAppearance("system")).toBe("dark");
    setDark(false);
    expect(resolveAppearance("system")).toBe("light");
  });

  it("keeps an explicit choice regardless of the media query", () => {
    stubMedia(true);
    expect(resolveAppearance("light")).toBe("light");
    stubMedia(false);
    expect(resolveAppearance("dark")).toBe("dark");
  });
});

describe("appearance on the root element", () => {
  it("sets the data attribute", () => {
    stubMedia(false);
    const root = stubDocument();
    applyAppearance("dark");
    expect(root.dataset.appearance).toBe("dark");
    setAppearance("light");
    expect(root.dataset.appearance).toBe("light");
    expect(loadAppearance()).toBe("light");
  });

  it("follows the system when it changes", () => {
    const setDark = stubMedia(false);
    const root = stubDocument();
    initAppearance();
    expect(root.dataset.appearance).toBe("light");
    setDark(true);
    expect(root.dataset.appearance).toBe("dark");
  });
});
