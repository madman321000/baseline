import { describe, expect, it } from "vitest";
import { inTauri } from "./api";

describe("api", () => {
  it("detects non-Tauri environment", () => {
    expect(inTauri()).toBe(false);
  });
});
