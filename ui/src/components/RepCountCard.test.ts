// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushSync, mount, unmount } from "svelte";
import type { RepCountStatus } from "../lib/bindings/RepCountStatus";
import RepCountCard from "./RepCountCard.svelte";

let status: RepCountStatus;
let imported: [string, string][];
let saved: Record<string, unknown> | null;
let synced: number;
let importError: string | null;
let syncError: string | null;

vi.mock("../lib/api", () => ({
  repcountStatus: () => Promise.resolve(status),
  importRepcountCsv: (name: string, text: string) => {
    imported.push([name, text]);
    if (importError) return Promise.reject(importError);
    return Promise.resolve({ new: 4, existing: 2, bad: 1 });
  },
  getSettings: () => Promise.resolve({ units: "metric", repcount_folder: "" }),
  saveSettings: (s: Record<string, unknown>) => {
    saved = s;
    return Promise.resolve(s);
  },
  syncNow: () => {
    synced += 1;
    return syncError ? Promise.reject(syncError) : Promise.resolve();
  },
  errText: String,
}));

let target: HTMLElement;
let component: ReturnType<typeof mount>;

function mountCard(tick = 0) {
  component = mount(RepCountCard, { target, props: { tick } });
}

beforeEach(() => {
  status = { folder: "", last_import: null, error: null };
  syncError = null;
  imported = [];
  saved = null;
  synced = 0;
  importError = null;
  target = document.createElement("div");
  document.body.append(target);
});

afterEach(() => {
  unmount(component);
  target.remove();
});

describe("RepCount card", () => {
  it("shows that nothing was imported yet", async () => {
    mountCard();
    await vi.waitFor(() => expect(target.textContent).toContain("No import yet"));
  });

  it("shows the last import time and its counts", async () => {
    status = {
      folder: "/Users/me/iCloud/RepCount",
      last_import: {
        at: "2026-12-02T08:00:00Z",
        counts: { new: 12, existing: 30, bad: 3 },
      },
      error: null,
    };
    mountCard();
    await vi.waitFor(() => expect(target.textContent).toContain("12 new"));
    expect(target.textContent).toContain("30 existing");
    expect(target.textContent).toContain("3 bad");
    expect(target.textContent).not.toContain("No import yet");
    const folder = target.querySelector<HTMLInputElement>("input[type=text], input:not([type])");
    expect(folder!.value).toBe("/Users/me/iCloud/RepCount");
  });

  it("imports a picked file and shows its counts", async () => {
    mountCard();
    await vi.waitFor(() => expect(target.querySelector("input[type=file]")).not.toBeNull());
    const input = target.querySelector<HTMLInputElement>("input[type=file]")!;
    const file = new File(["a,b\n1,2\n"], "export.csv", { type: "text/csv" });
    Object.defineProperty(input, "files", { value: [file] });
    input.dispatchEvent(new Event("change", { bubbles: true }));
    await vi.waitFor(() => expect(target.textContent).toContain("4 new"));
    expect(imported).toEqual([["export.csv", "a,b\n1,2\n"]]);
    expect(target.textContent).toContain("2 existing");
    expect(target.textContent).toContain("1 bad");
  });

  it("shows the error of a file that is not a RepCount export", async () => {
    importError = "RepCount export has an unexpected header row";
    mountCard();
    await vi.waitFor(() => expect(target.querySelector("input[type=file]")).not.toBeNull());
    const input = target.querySelector<HTMLInputElement>("input[type=file]")!;
    Object.defineProperty(input, "files", { value: [new File(["x"], "x.csv")] });
    input.dispatchEvent(new Event("change", { bubbles: true }));
    await vi.waitFor(() => expect(target.querySelector("[role=alert]")).not.toBeNull());
    expect(target.querySelector("[role=alert]")!.textContent).toContain("unexpected header");
  });

  it("saves the watched folder and syncs so it is scanned", async () => {
    mountCard();
    await vi.waitFor(() => expect(target.textContent).toContain("No import yet"));
    const input = target.querySelector<HTMLInputElement>("input:not([type=file])")!;
    input.value = " /Users/me/iCloud/RepCount ";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    flushSync();
    const save = [...target.querySelectorAll("button")].find(
      (b) => b.textContent === "Save folder",
    );
    save!.click();
    await vi.waitFor(() => expect(saved).not.toBeNull());
    expect(saved!.repcount_folder).toBe(" /Users/me/iCloud/RepCount ");
    await vi.waitFor(() => expect(synced).toBe(1));
  });

  it("does not report an error when the folder is saved but a sync is already queued", async () => {
    syncError = "a sync is already queued";
    mountCard();
    await vi.waitFor(() => expect(target.textContent).toContain("No import yet"));
    const save = [...target.querySelectorAll("button")].find(
      (b) => b.textContent === "Save folder",
    );
    save!.click();
    await vi.waitFor(() => expect(synced).toBe(1));
    await vi.waitFor(() => expect(target.textContent).toContain("Folder"));
    expect(target.querySelector("[role=alert]")).toBeNull();
  });

  it("shows why the watched folder could not be scanned", async () => {
    status = { folder: "/gone", last_import: null, error: "cannot read the RepCount folder /gone" };
    mountCard();
    await vi.waitFor(() => expect(target.querySelector("[role=alert]")).not.toBeNull());
    expect(target.querySelector("[role=alert]")!.textContent).toContain("/gone");
  });
});
