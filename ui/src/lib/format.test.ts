import { describe, expect, it } from "vitest";
import {
  clock,
  day,
  dayWithYear,
  distance,
  parseWeightGoal,
  duration,
  pace,
  shiftDay,
  signed,
  stepDay,
  weight,
  convertWeightInput,
  weightToKg,
  weightValue,
} from "./format";

describe("format", () => {
  it("converts weights between display units and kg", () => {
    expect(weightToKg(80, "metric")).toBe(80);
    expect(weightToKg(weightValue(80, "imperial"), "imperial")).toBeCloseTo(80, 9);
  });

  it("converts a typed weight when the units change", () => {
    expect(convertWeightInput("75.0", "metric", "imperial")).toBe("165.3");
    expect(convertWeightInput("165.3", "imperial", "metric")).toBe("75.0");
    expect(convertWeightInput("", "metric", "imperial")).toBe("");
    expect(convertWeightInput("abc", "metric", "imperial")).toBe("abc");
  });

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

  it("shifts calendar days across month and year boundaries", () => {
    expect(shiftDay("2026-12-03", -1)).toBe("2026-12-02");
    expect(shiftDay("2026-01-01", -1)).toBe("2025-12-31");
    expect(shiftDay("2026-02-28", 1)).toBe("2026-03-01");
  });

  it("steps back from today and returns to following today", () => {
    expect(stepDay("2026-12-22", -1, "2026-12-22")).toBe("2026-12-21");
    expect(stepDay("2026-12-21", 1, "2026-12-22")).toBeNull();
    expect(stepDay("2026-12-23", -1, "2026-12-23")).toBe("2026-12-22");
    expect(stepDay("2026-12-20", -1, "2026-12-23")).toBe("2026-12-19");
    expect(stepDay("2026-12-20", -1, "")).toBe("2026-12-19");
  });
});

describe("goal helpers", () => {
  it("parses a goal in display units to kg", () => {
    expect(parseWeightGoal(" ", "metric")).toBeNull();
    expect(parseWeightGoal("75", "metric")).toBe(75);
    expect(parseWeightGoal("165", "imperial")).toBeCloseTo(74.84, 1);
    expect(() => parseWeightGoal("abc", "metric")).toThrow();
    expect(() => parseWeightGoal("19", "metric")).toThrow();
    expect(() => parseWeightGoal("501", "metric")).toThrow();
  });

  it("shows the year only when it differs", () => {
    expect(dayWithYear("2027-12-20", "2026-12-24")).toContain("2027");
    expect(dayWithYear("2026-12-28", "2026-12-24")).not.toContain("2026");
  });
});
