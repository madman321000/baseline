// Option builders for the Running screen. Pure; values arrive in SI units and are converted for display.
import type { EChartsOption } from "echarts";
import type { RunPoint } from "../lib/bindings/RunPoint";
import type { Units } from "../lib/bindings/Units";
import type { WeeklyRunning } from "../lib/bindings/WeeklyRunning";
import type { WeeklyZones } from "../lib/bindings/WeeklyZones";
import { clock, distanceValue, paceValue, shortDay } from "../lib/format";
import {
  activePalette,
  axis3d,
  base,
  tooltipBase,
  xAxisBase,
  yAxisBase,
  type Palette,
} from "./theme";

const r2 = (v: number) => Math.round(v * 100) / 100;
const unitLabel = (u: Units) => (u === "imperial" ? "mi" : "km");

/** Weekly running distance. */
export function weeklyDistanceOption(
  weeks: WeeklyRunning[],
  u: Units,
  p: Palette = activePalette(),
): EChartsOption {
  const { series } = p;
  return {
    ...base(p),
    legend: { show: false },
    xAxis: { ...xAxisBase(p), type: "category", data: weeks.map((w) => shortDay(w.week_start)) },
    yAxis: { ...yAxisBase(p), type: "value", name: unitLabel(u) },
    series: [
      {
        name: `Distance (${unitLabel(u)})`,
        type: "bar",
        barMaxWidth: 18,
        itemStyle: { color: series[0], borderRadius: [4, 4, 0, 0] },
        data: weeks.map((w) => r2(distanceValue(w.distance_m, u))),
      },
    ],
  };
}

/** Share of weekly time in each HR zone, stacked to 100%. */
export function zonesStackedOption(
  weeks: WeeklyZones[],
  p: Palette = activePalette(),
): EChartsOption {
  const { ink, zones } = p;
  return {
    ...base(p),
    tooltip: {
      ...tooltipBase(p),
      trigger: "axis",
      valueFormatter: (v: any) => `${Math.round(Number(v))}%`,
    },
    xAxis: { ...xAxisBase(p), type: "category", data: weeks.map((w) => shortDay(w.week_start)) },
    yAxis: {
      ...yAxisBase(p),
      type: "value",
      max: 100,
      axisLabel: { color: ink.secondary, formatter: "{value}%" },
    },
    series: [0, 1, 2, 3, 4].map((z) => ({
      name: `Z${z + 1}`,
      type: "bar" as const,
      stack: "zones",
      barMaxWidth: 18,
      itemStyle: {
        color: zones[z],
        borderColor: ink.surface,
        borderWidth: 1,
        borderRadius: z === 4 ? [4, 4, 0, 0] : 0,
      },
      data: weeks.map((w) => r2(w.percent[z] ?? 0)),
    })),
  };
}

/** Pace axis: seconds per km/mi shown as m:ss, faster at the top. */
function paceAxis(u: Units, p: Palette) {
  return {
    ...yAxisBase(p),
    type: "value" as const,
    name: `Pace /${unitLabel(u)}`,
    inverse: true,
    scale: true,
    axisLabel: { color: p.ink.secondary, formatter: (v: number) => clock(v) },
  };
}

/** 2D equivalent of the 3D hero: pace vs average HR; newer runs are lighter. */
export function paceHrOption(
  runs: RunPoint[],
  u: Units,
  p: Palette = activePalette(),
): EChartsOption {
  const { ink, sequential } = p;
  const pts = runs.filter((r) => r.avg_hr != null && r.pace_s_per_km > 0);
  return {
    ...base(p),
    legend: { show: false },
    tooltip: {
      ...tooltipBase(p),
      trigger: "item",
      formatter: (p: any) =>
        `${shortDay(p.data[2])}<br/>${clock(p.data[1])} /${unitLabel(u)} · ${p.data[0]} bpm`,
    },
    xAxis: {
      ...xAxisBase(p),
      type: "value",
      name: "Avg HR (bpm)",
      scale: true,
      nameLocation: "middle",
      nameGap: 24,
    },
    yAxis: paceAxis(u, p),
    grid: { left: 56, right: 16, top: 36, bottom: 40 },
    visualMap: {
      show: false,
      dimension: 3,
      min: 0,
      max: Math.max(1, pts.length - 1),
      inRange: { color: [sequential[1], sequential[5]] },
    },
    series: [
      {
        type: "scatter",
        symbolSize: 9,
        itemStyle: { borderColor: ink.surface, borderWidth: 2 },
        data: pts.map((r, i) => [
          Math.round(r.avg_hr ?? 0),
          Math.round(paceValue(r.pace_s_per_km, u)),
          r.date,
          i,
        ]),
      },
    ],
  };
}

/** 3D hero: date × HR × pace, slowly rotating. */
export function paceHr3dOption(
  runs: RunPoint[],
  u: Units,
  p: Palette = activePalette(),
): EChartsOption {
  const pts = runs.filter((r) => r.avg_hr != null && r.pace_s_per_km > 0);
  const axis = axis3d(p);
  return {
    backgroundColor: "transparent",
    tooltip: { ...tooltipBase(p) },
    visualMap: {
      show: false,
      dimension: 0,
      min: 0,
      max: Math.max(1, pts.length - 1),
      inRange: { color: [p.sequential[1], p.sequential[5]] },
    },
    xAxis3D: {
      ...axis,
      type: "value",
      name: "Run",
      axisLabel: {
        ...axis.axisLabel,
        formatter: (v: number) => (pts[v] ? shortDay(pts[v].date) : ""),
      },
    },
    yAxis3D: { ...axis, type: "value", name: "HR", scale: true },
    zAxis3D: {
      ...axis,
      type: "value",
      name: "Pace",
      scale: true,
      axisLabel: { ...axis.axisLabel, formatter: (v: number) => clock(v) },
    },
    grid3D: {
      viewControl: { autoRotate: true, autoRotateSpeed: 4, distance: 270 },
      environment: "none",
    },
    series: [
      {
        type: "scatter3D",
        symbolSize: 8,
        data: pts.map((r, i) => [
          i,
          Math.round(r.avg_hr ?? 0),
          Math.round(paceValue(r.pace_s_per_km, u)),
        ]),
      },
    ],
  } as EChartsOption;
}
