// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushSync, mount, unmount } from "svelte";
import { dash } from "../lib/format";
import Strength from "./Strength.svelte";

vi.mock("echarts", () => ({
  init: () => ({ setOption() {}, resize() {}, dispose() {} }),
}));

const stub = vi.hoisted(() => ({
  change: undefined as undefined | ((d: any) => any),
  fail: false,
}));

vi.mock("../lib/api", async () => {
  const { mock } = await import("../lib/mock");
  return {
    strength: async (weeks: number) => {
      if (stub.fail) throw new Error("backend down");
      const data = await mock<any>("strength", { weeks });
      return stub.change ? stub.change(data) : data;
    },
    errText: (e: Error) => e.message,
  };
});

let target: HTMLElement;
let component: ReturnType<typeof mount>;

async function open(ready: () => void) {
  component = mount(Strength, { target, props: { tick: 0 } });
  await vi.waitFor(ready);
}

beforeEach(() => {
  stub.change = undefined;
  stub.fail = false;
  vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      disconnect() {}
    },
  );
  window.matchMedia = (() => ({ matches: false, addEventListener: () => {} })) as never;
  target = document.createElement("div");
  document.body.append(target);
});

afterEach(() => {
  unmount(component);
  target.remove();
  vi.unstubAllGlobals();
});

const rows = () => [...target.querySelectorAll("tbody tr")].map((r) => r.textContent ?? "");
const hasTable = () => expect(target.querySelector("table")).not.toBeNull();
const chartLabels = () =>
  [...target.querySelectorAll("[role=img]")].map((e) => e.getAttribute("aria-label"));

describe("Strength screen", () => {
  it("lists the main lifts with e1RM, PR, changes and relative strength", async () => {
    await open(hasTable);
    const text = rows();
    expect(text).toHaveLength(3);
    expect(text[0]).toContain("Bench Press");
    expect(text[0]).toMatch(/\d+ lb/);
    expect(text[0]).toMatch(/[+−]\d+\.\d%/);
    expect(text[0]).toMatch(/\d\.\d\d×/);
    expect(text.join("")).not.toContain("Squat");
  });

  it("offers every lift in the picker and switches the chart", async () => {
    await open(hasTable);
    expect(chartLabels()).toContain("Bench Press estimated 1RM");
    const picker = target.querySelector("select")!;
    expect([...picker.options].map((o) => o.value)).toEqual([
      "Bench Press",
      "Hack squat",
      "Deadlift",
      "Lat pulldown",
      "Squat",
    ]);
    picker.value = "Squat";
    picker.dispatchEvent(new Event("change", { bubbles: true }));
    flushSync();
    expect(chartLabels()).toContain("Squat estimated 1RM");
    expect(chartLabels()).not.toContain("Bench Press estimated 1RM");
  });

  it("finds main lifts from the backend flag, not from setting names", async () => {
    stub.change = (d) => ({
      ...d,
      lifts: d.lifts.map((l: any) => ({ ...l, is_main: l.exercise === "Hack squat" })),
      relative: [],
    });
    await open(hasTable);
    expect(rows()).toHaveLength(1);
    expect(rows()[0]).toContain("Hack squat");
    expect(target.textContent).toContain("Log bodyweight to see relative strength");
  });

  it("shows dashes for missing PR and changes", async () => {
    stub.change = (d) => ({
      ...d,
      lifts: d.lifts.map((l: any) => ({
        ...l,
        pr: null,
        change_28d_pct: null,
        change_84d_pct: null,
      })),
    });
    await open(hasTable);
    expect(rows()[0]).not.toMatch(/NaN|null/);
    expect(rows()[0]!.split(dash).length - 1).toBeGreaterThanOrEqual(3);
  });

  it("says so when no main lift has sets", async () => {
    stub.change = (d) => ({ ...d, lifts: d.lifts.map((l: any) => ({ ...l, is_main: false })) });
    await open(() => expect(target.textContent).toContain("No main-lift sets yet"));
  });

  it("shows the error when the data cannot load", async () => {
    stub.fail = true;
    await open(() =>
      expect(target.querySelector("[role=alert]")?.textContent).toBe("backend down"),
    );
    expect(target.querySelector("table")).toBeNull();
  });

  it("titles the four sections", async () => {
    await open(hasTable);
    const heads = [...target.querySelectorAll("h2")].map((h) => h.textContent);
    expect(heads).toEqual([
      "Estimated 1RM",
      "Main lifts",
      "Relative strength",
      "Weekly volume by muscle",
    ]);
  });
});
