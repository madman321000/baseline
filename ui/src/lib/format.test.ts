import { describe, expect, it } from "vitest";
import { clock, day, distance, duration, pace, signed, weight } from "./format";

describe("format", () => {
  it("formats distance and pace in both unit systems", () => {
    expect(distance(5000, "metric")).toBe("5.0 km");
    expect(distance(1609.344, "imperial", 2)).toBe("1.00 mi");
    expect(distance(null, "metric")).toBe("–");
    expect(pace(300, "metric")).toBe("5:00 /km");
    // 300 s/km × 1.609344 = 482.8 s → 8:03 /mi
    expect(pace(300, "imperial")).toBe("8:03 /mi");
    expect(pace(0, "metric")).toBe("–");
  });

  it("formats durations and clocks", () => {
    expect(clock(65)).toBe("1:05");
    expect(clock(3725)).toBe("1:02:05");
    expect(duration(25_500)).toBe("7h 05m");
    expect(duration(2520)).toBe("42m");
  });

  it("formats weight, signs and calendar days without shifting the date", () => {
    expect(weight(80, "imperial")).toBe("176.4 lb");
    expect(signed(-0.34, 1, "kg")).toBe("−0.3 kg");
    expect(signed(0)).toBe("±0");
    expect(day("2026-12-03")).toBe("Thu 3 Dec");
  });
});
