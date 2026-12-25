import type { EChartsOption } from "echarts";
import type { DayValue } from "../lib/bindings/DayValue";
import type { LiftStrength } from "../lib/bindings/LiftStrength";
import type { MuscleVolume } from "../lib/bindings/MuscleVolume";
import type { RelativeStrength } from "../lib/bindings/RelativeStrength";
import type { StrengthUnit } from "../lib/bindings/StrengthUnit";
import { num, shortDay } from "../lib/format";
import { activePalette, base, tooltipBase, xAxisBase, yAxisBase, type Palette } from "./theme";

const r2 = (v: number) => Math.round(v * 100) / 100;

const OTHER = "Other";
const MAX_VOLUME_MUSCLES = 3;

/** Points that beat every earlier one: the progression of personal records. */
export function prPoints(points: DayValue[]): DayValue[] {
  let best = -Infinity;
  return points.filter((pt) => {
    if (pt.value <= best) return false;
    best = pt.value;
    return true;
  });
}

export function e1rmOption(
  lift: LiftStrength,
  unit: StrengthUnit,
  p: Palette = activePalette(),
): EChartsOption {
  const color = p.series[0];
  return {
    ...base(p),
    legend: { show: false },
    tooltip: {
      ...tooltipBase(p),
      trigger: "axis",
      valueFormatter: (v: any) => `${num(Number(v), 0, unit)}`,
    },
    xAxis: { ...xAxisBase(p), type: "time" },
    yAxis: { ...yAxisBase(p), type: "value", scale: true, name: unit },
    series: [
      {
        name: "e1RM",
        type: "line",
        smooth: false,
        symbolSize: 4,
        lineStyle: { color, width: 2 },
        itemStyle: { color },
        data: lift.e1rm.map((d) => [d.date, r2(d.value)]),
      },
      {
        name: "PR",
        type: "scatter",
        symbol: "diamond",
        symbolSize: 11,
        itemStyle: { color: p.series[1], borderColor: p.ink.surface, borderWidth: 2 },
        data: prPoints(lift.e1rm).map((d) => [d.date, r2(d.value)]),
      },
    ],
  };
}

export function relativeStrengthOption(
  lifts: RelativeStrength[],
  p: Palette = activePalette(),
): EChartsOption {
  return {
    ...base(p),
    tooltip: {
      ...tooltipBase(p),
      trigger: "axis",
      valueFormatter: (v: any) => `${Number(v).toFixed(2)}×`,
    },
    xAxis: { ...xAxisBase(p), type: "time" },
    yAxis: {
      ...yAxisBase(p),
      type: "value",
      scale: true,
      name: "× bodyweight",
      axisLabel: { color: p.ink.secondary, formatter: (v: number) => `${v.toFixed(1)}×` },
    },
    series: lifts.map((l, i) => ({
      name: l.exercise,
      type: "line" as const,
      symbolSize: 4,
      lineStyle: {
        color: p.series[i % p.series.length],
        width: 2,
        type: i < p.series.length ? ("solid" as const) : ("dashed" as const),
      },
      itemStyle: { color: p.series[i % p.series.length] },
      data: l.points.map((d) => [d.date, r2(d.value)]),
    })),
  };
}

export function weeklyVolumeOption(
  volume: MuscleVolume[],
  unit: StrengthUnit,
  weeks: string[],
  p: Palette = activePalette(),
): EChartsOption {
  const totals = new Map<string, number>();
  for (const v of volume) {
    if (v.muscle !== OTHER) totals.set(v.muscle, (totals.get(v.muscle) ?? 0) + v.load_reps);
  }
  const top = [...totals.entries()]
    .sort((a, b) => b[1] - a[1])
    .slice(0, MAX_VOLUME_MUSCLES)
    .map(([muscle]) => muscle);
  const groupOf = (muscle: string) => (top.includes(muscle) ? muscle : OTHER);
  const groups = volume.some((v) => groupOf(v.muscle) === OTHER) ? [...top, OTHER] : top;
  const sums = new Map<string, number>();
  for (const v of volume) {
    const key = `${v.week_start}|${groupOf(v.muscle)}`;
    sums.set(key, (sums.get(key) ?? 0) + v.load_reps);
  }
  return {
    ...base(p),
    tooltip: {
      ...tooltipBase(p),
      trigger: "axis",
      valueFormatter: (v: any) => `${Math.round(Number(v)).toLocaleString("en-US")} ${unit}·reps`,
    },
    xAxis: { ...xAxisBase(p), type: "category", data: weeks.map(shortDay) },
    yAxis: { ...yAxisBase(p), type: "value", name: `${unit}·reps` },
    series: groups.map((group, i) => ({
      name: group,
      type: "bar" as const,
      stack: "volume",
      barMaxWidth: 18,
      itemStyle: {
        color: group === OTHER ? p.neutral : p.series[i],
        borderColor: p.ink.surface,
        borderWidth: 1,
      },
      data: weeks.map((w) => Math.round(sums.get(`${w}|${group}`) ?? 0)),
    })),
  };
}
