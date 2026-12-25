import { describe, expect, it } from "vitest";
import type { Strength } from "../lib/bindings/Strength";
import { mock } from "../lib/mock";
import { palette } from "./theme";
import {
  e1rmOption,
  prPoints,
  relativeStrengthOption,
  weeklyVolumeOption,
} from "./strength.options";

const data = await mock<Strength>("strength", { weeks: 8 });
const bench = data.lifts[0]!;
const dark = palette("dark", "classic");
const light = palette("light", "classic");

describe("prPoints", () => {
  it("keeps only points that beat every earlier one", () => {
    const pts = [10, 8, 12, 12, 11, 15].map((value, i) => ({ date: `2026-01-0${i + 1}`, value }));
    expect(prPoints(pts).map((p) => p.value)).toEqual([10, 12, 15]);
  });

  it("is empty for no points", () => {
    expect(prPoints([])).toEqual([]);
  });
});

describe("e1rmOption", () => {
  it("draws the line and a PR marker series in the strength unit", () => {
    const o = e1rmOption(bench, "lb", dark) as any;
    expect(o.series[0].type).toBe("line");
    expect(o.series[0].data).toHaveLength(bench.e1rm.length);
    expect(o.series[1].name).toBe("PR");
    expect(o.series[1].data.length).toBeGreaterThan(0);
    expect(o.yAxis.name).toBe("lb");
    const top = Math.max(...o.series[1].data.map((d: any) => d[1]));
    expect(top).toBe(bench.pr);
  });

  it("uses theme colors that differ between light and dark", () => {
    const d = e1rmOption(bench, "kg", dark) as any;
    const l = e1rmOption(bench, "kg", light) as any;
    expect(d.series[0].lineStyle.color).toBe(dark.series[0]);
    expect(l.series[0].lineStyle.color).toBe(light.series[0]);
    expect(d.yAxis.axisLabel.color).not.toBe(l.yAxis.axisLabel.color);
  });
});

describe("relativeStrengthOption", () => {
  it("has one palette-colored line per lift", () => {
    const o = relativeStrengthOption(data.relative, dark) as any;
    expect(o.series.map((s: any) => s.name)).toEqual(data.relative.map((r) => r.exercise));
    expect(o.series[1].lineStyle.color).toBe(dark.series[1]);
  });

  it("keeps every lift, cycling colors with dashed lines past the palette", () => {
    const n = dark.series.length + 2;
    const many = Array.from({ length: n }, (_, i) => ({ ...data.relative[0]!, exercise: `L${i}` }));
    const o = relativeStrengthOption(many, dark) as any;
    expect(o.series).toHaveLength(n);
    expect(o.series[0].lineStyle.type).toBe("solid");
    const extra = o.series[dark.series.length];
    expect(extra.lineStyle.color).toBe(dark.series[0]);
    expect(extra.lineStyle.type).toBe("dashed");
  });
});

describe("weeklyVolumeOption", () => {
  const row = (week_start: string, muscle: string, load_reps: number) => ({
    week_start,
    muscle,
    sets: 1,
    load_reps,
  });

  it("stacks the top three muscles plus Other over the weeks", () => {
    const o = weeklyVolumeOption(data.weekly_volume, "lb", data.volume_weeks, light) as any;
    expect(o.series).toHaveLength(4);
    expect(o.series.at(-1).name).toBe("Other");
    expect(o.series.every((s: any) => s.stack === "volume")).toBe(true);
    expect(o.xAxis.data).toHaveLength(8);
    expect(o.series[0].itemStyle.color).toBe(light.series[0]);
  });

  it("gives every group a distinct color, with Other neutral", () => {
    const rows = ["A", "B", "C", "D", "E", "F", "G"].map((m, i) => row("2026-11-30", m, 100 - i));
    for (const p of [light, dark, palette("dark", "ocean")]) {
      const o = weeklyVolumeOption(rows, "lb", ["2026-11-30"], p) as any;
      const colors = o.series.map((s: any) => s.itemStyle.color);
      expect(new Set(colors).size).toBe(colors.length);
      expect(colors.at(-1)).toBe(p.neutral);
    }
  });

  it("sums the muscles folded into Other", () => {
    const rows = ["A", "B", "C", "D", "E"].map((m, i) => row("2026-11-30", m, 50 - i));
    const o = weeklyVolumeOption(rows, "lb", ["2026-11-30"], light) as any;
    expect(o.series.map((s: any) => s.name)).toEqual(["A", "B", "C", "Other"]);
    expect(o.series[3].data).toEqual([47 + 46]);
  });

  it("fills weeks without workouts with zero", () => {
    const rows = [row("2026-11-02", "Chest", 10), row("2026-11-23", "Chest", 30)];
    const weeks = ["2026-11-02", "2026-11-09", "2026-11-16", "2026-11-23"];
    const o = weeklyVolumeOption(rows, "lb", weeks, light) as any;
    expect(o.xAxis.data).toHaveLength(4);
    expect(o.series[0].data).toEqual([10, 0, 0, 30]);
  });

  it("keeps trailing empty weeks when the last workout is older than the window end", () => {
    const rows = [row("2026-11-02", "Chest", 10)];
    const weeks = ["2026-11-02", "2026-11-09", "2026-11-16", "2026-11-23"];
    const o = weeklyVolumeOption(rows, "lb", weeks, light) as any;
    expect(o.xAxis.data).toHaveLength(4);
    expect(o.series[0].data).toEqual([10, 0, 0, 0]);
  });

  it("is empty without data", () => {
    const o = weeklyVolumeOption([], "lb", [], light) as any;
    expect(o.series).toEqual([]);
  });
});
