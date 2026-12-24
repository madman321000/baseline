import { beforeEach, describe, expect, it, vi } from "vitest";
import { COLOR_SCHEMES, SCHEME_KEY, loadScheme, saveScheme } from "../lib/appearance";
import type { LoadPoint } from "../lib/bindings/LoadPoint";
import type { WeekCell } from "../lib/bindings/WeekCell";
import type { WeeklyZones } from "../lib/bindings/WeeklyZones";
import { formOption, loadOption, maxLoad, weekBars3dOption, weekHeatOption } from "./load.options";
import { paceHrOption, weeklyDistanceOption, zonesStackedOption } from "./running.options";
import { energyOption, weightOption } from "./recovery.options";
import { activePalette, palette } from "./theme";

const storage = new Map<string, string>();
beforeEach(() => {
  storage.clear();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => storage.get(key) ?? null,
    setItem: (key: string, value: string) => void storage.set(key, value),
  });
  vi.stubGlobal("window", { matchMedia: () => ({ matches: true }) });
});

const { series, zones } = palette("dark", "classic");

const MODES = ["light", "dark"] as const;
const hex = /^#[0-9a-f]{6}$/;

function colorsOf(p: ReturnType<typeof palette>): string[] {
  return [
    ...Object.values(p.ink),
    p.tooltip.background,
    p.tooltip.border,
    p.neutral,
    p.negative,
    ...p.series,
    ...p.zones,
    ...p.sequential,
  ];
}

describe("palettes", () => {
  it("defines every color for each mode and scheme", () => {
    for (const mode of MODES)
      for (const scheme of COLOR_SCHEMES)
        for (const color of colorsOf(palette(mode, scheme))) expect(color).toMatch(hex);
  });

  it("differs between dark and light in every scheme", () => {
    for (const scheme of COLOR_SCHEMES) {
      const dark = palette("dark", scheme);
      const light = palette("light", scheme);
      expect(light.ink).not.toEqual(dark.ink);
      expect(light.sequential).not.toEqual(dark.sequential);
      expect(light.sequential[0]).not.toBe(dark.sequential[0]);
    }
  });

  it("differs between schemes", () => {
    const [a, b, c] = COLOR_SCHEMES.map((s) => palette("dark", s).sequential);
    expect(new Set([a?.join(), b?.join(), c?.join()]).size).toBe(3);
  });

  it("makes the lowest sequential step recede into each surface", () => {
    const lightness = (c: string) =>
      parseInt(c.slice(1, 3), 16) + parseInt(c.slice(3, 5), 16) + parseInt(c.slice(5, 7), 16);
    for (const scheme of COLOR_SCHEMES) {
      const dark = palette("dark", scheme);
      const light = palette("light", scheme);
      expect(lightness(dark.sequential[0])).toBeLessThan(lightness(dark.sequential[1]));
      expect(lightness(light.sequential[0])).toBeGreaterThan(lightness(light.sequential[1]));
    }
  });

  it("builds chart options from the given mode and scheme", () => {
    const o = (m: "light" | "dark") =>
      loadOption([pt("2026-12-01", 1, 0)], palette(m, "ember")) as any;
    expect(o("light").series[1].lineStyle.color).toBe(palette("light", "ember").series[0]);
    expect(o("light").series[1].lineStyle.color).not.toBe(o("dark").series[1].lineStyle.color);
    const stacked = zonesStackedOption([], palette("light", "ocean")) as any;
    expect(stacked.series.map((s: any) => s.itemStyle.color)).toEqual([
      ...palette("light", "ocean").zones,
    ]);
    expect(weekHeatOption([], palette("light", "ocean")) as any).toMatchObject({
      visualMap: { inRange: { color: palette("light", "ocean").sequential } },
    });
  });

  it("stores the scheme and uses it for the active palette", () => {
    expect(loadScheme()).toBe("classic");
    saveScheme("ember");
    expect(storage.get(SCHEME_KEY)).toBe("ember");
    expect(activePalette()).toEqual(palette("dark", "ember"));
    storage.set(SCHEME_KEY, "nope");
    expect(loadScheme()).toBe("classic");
  });
});

const pt = (date: string, load: number, tsb: number): LoadPoint => ({
  date,
  load,
  atl: load / 2,
  ctl: load / 4,
  tsb,
  acwr: null,
});

describe("load options", () => {
  it("plots load, fitness and fatigue on one axis", () => {
    const o = loadOption([pt("2026-12-01", 54.04768, 0), pt("2026-12-02", 0, -3)]) as any;
    expect(Array.isArray(o.yAxis)).toBe(false);
    expect(o.series.map((s: any) => s.name)).toEqual([
      "Daily load",
      "Fitness (CTL)",
      "Fatigue (ATL)",
    ]);
    expect(o.series[0].data).toEqual([54, 0]);
    expect(o.series[1].lineStyle.color).toBe(series[0]);
  });

  it("colors form by sign", () => {
    const o = formOption([pt("2026-12-01", 0, 2.26), pt("2026-12-02", 0, -1)]) as any;
    expect(o.series[0].data[0].value).toBe(2.3);
    expect(o.series[0].data[0].itemStyle.color).toBe(series[0]);
    expect(o.series[0].data[1].itemStyle.color).not.toBe(series[0]);
  });

  it("maps week cells to weekday × week indices for both heroes", () => {
    const w: WeekCell[] = [
      { week_start: "2026-11-30", weekday: 2, load: 40 },
      { week_start: "2026-11-23", weekday: 0, load: 10 },
    ];
    expect(maxLoad(w)).toBe(40);
    expect(maxLoad([])).toBe(1);
    const heat = weekHeatOption(w) as any;
    expect(heat.series[0].data).toEqual([
      [2, 1, 40],
      [0, 0, 10],
    ]);
    const bars = weekBars3dOption(w) as any;
    expect(bars.grid3D.viewControl.autoRotate).toBe(true);
    expect(bars.grid3D.viewControl.autoRotateSpeed).toBeLessThanOrEqual(6);
  });
});

describe("running options", () => {
  it("converts distance to the display unit", () => {
    const wk = {
      week_start: "2026-11-30",
      run_count: 1,
      distance_m: 16093.44,
      moving_s: 3600,
      avg_pace_s_per_km: null,
      longest_run_m: 0,
      longest_run_pace_s_per_km: null,
      pace_by_zone_s_per_km: [null, null, null, null, null] as [null, null, null, null, null],
      best_km_s: null,
    };
    expect((weeklyDistanceOption([wk], "metric") as any).series[0].data).toEqual([16.09]);
    expect((weeklyDistanceOption([wk], "imperial") as any).series[0].data).toEqual([10]);
  });

  it("stacks five zones in the ordinal ramp", () => {
    const w: WeeklyZones = {
      week_start: "2026-11-30",
      minutes: [1, 2, 3, 4, 0],
      percent: [10, 20, 30, 40, 0],
    };
    const o = zonesStackedOption([w]) as any;
    expect(o.series).toHaveLength(5);
    expect(o.series.map((s: any) => s.itemStyle.color)).toEqual([...zones]);
    expect(o.series[3].data).toEqual([40]);
  });

  it("drops runs without HR and converts pace per mile", () => {
    const o = paceHrOption(
      [
        { date: "2026-12-01", distance_m: 5000, pace_s_per_km: 300, avg_hr: 150.4 },
        { date: "2026-12-02", distance_m: 5000, pace_s_per_km: 300, avg_hr: null },
      ],
      "imperial",
    ) as any;
    // 300 s/km × 1.609344 = 482.8 s/mi
    expect(o.series[0].data).toEqual([[150, 483, "2026-12-01", 0]]);
  });
});

describe("fuel options", () => {
  const fp = (kin: number | null, w: number | null) => ({
    date: "2026-12-01",
    fuel: {
      energy_in_kcal: kin,
      energy_out_kcal: 2300,
      balance_kcal: null,
      protein_g: null,
      protein_g_per_kg: null,
      protein_target_g: null,
    },
    weight_kg: w,
    weight_trend_kg: w,
  });

  it("keeps in and out as separate series", () => {
    const o = energyOption([fp(2500, null)]) as any;
    expect(o.series.map((s: any) => s.data[0])).toEqual([2500, 2300]);
  });

  it("converts weight and leaves gaps", () => {
    const o = weightOption([fp(null, 80), fp(null, null)], "imperial") as any;
    expect(o.series[0].data).toEqual([176.4, null]);
  });

  it("draws the goal as a line in display units", () => {
    const o = weightOption([fp(null, 80)], "imperial", 75) as any;
    expect(o.series[1].markLine.data[0].yAxis).toBe(165.3);
    expect((weightOption([fp(null, 80)], "metric") as any).series[1].markLine).toBeUndefined();
  });

  it("widens the y axis to include a goal outside the data", () => {
    const o = weightOption([fp(null, 80)], "metric", 75) as any;
    expect(o.yAxis.min({ min: 78, max: 82 })).toBe(75);
    expect(o.yAxis.max({ min: 78, max: 82 })).toBe(82);
    expect(o.yAxis.max({ min: 60, max: 70 })).toBe(75);
    expect((weightOption([fp(null, 80)], "metric") as any).yAxis.min).toBeUndefined();
  });
});
