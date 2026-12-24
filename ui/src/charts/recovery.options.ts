// Option builders for the Recovery and Fuel screens. Pure. One measure per chart (no dual axes).
import type { EChartsOption } from "echarts";
import type { FuelPoint } from "../lib/bindings/FuelPoint";
import type { RecoveryDay } from "../lib/bindings/RecoveryDay";
import type { Units } from "../lib/bindings/Units";
import { shortDay, weightValue } from "../lib/format";
import { base, ink, series, tooltipBase, xAxisBase, yAxisBase } from "./theme";

const r1 = (v: number | null | undefined) => (v == null ? null : Math.round(v * 10) / 10);

/** One daily measure as a line (gaps where missing). */
export function trendOption(
  days: { date: string }[],
  values: (number | null)[],
  name: string,
  color: string,
): EChartsOption {
  return {
    ...base(),
    legend: { show: false },
    grid: { left: 48, right: 16, top: 28, bottom: 28 },
    xAxis: { ...xAxisBase, type: "category", data: days.map((d) => shortDay(d.date)) },
    yAxis: { ...yAxisBase, type: "value", name, scale: true },
    series: [
      {
        name,
        type: "line",
        connectNulls: false,
        showSymbol: false,
        lineStyle: { width: 2, color },
        itemStyle: { color },
        data: values.map(r1),
      },
    ],
  };
}

export const hrvOption = (d: RecoveryDay[]) =>
  trendOption(
    d,
    d.map((x) => x.hrv_ms),
    "HRV (ms)",
    series[0],
  );
export const rhrOption = (d: RecoveryDay[]) =>
  trendOption(
    d,
    d.map((x) => x.rhr),
    "Resting HR (bpm)",
    series[1],
  );
export const sleepOption = (d: RecoveryDay[]) =>
  trendOption(
    d,
    d.map((x) => (x.sleep_s == null ? null : x.sleep_s / 3600)),
    "Sleep (h)",
    series[2],
  );

/** 2D equivalent of the 3D hero: previous day's load vs that morning's HRV. */
export function loadHrvOption(days: RecoveryDay[]): EChartsOption {
  const pts = days.filter((d) => d.hrv_ms != null);
  return {
    ...base(),
    legend: { show: false },
    tooltip: {
      ...tooltipBase,
      trigger: "item",
      formatter: (p: any) =>
        `${shortDay(p.data[2])}<br/>Load day before ${p.data[0]} · HRV ${p.data[1]} ms`,
    },
    grid: { left: 48, right: 16, top: 28, bottom: 40 },
    xAxis: {
      ...xAxisBase,
      type: "value",
      name: "Load the day before (TRIMP)",
      nameLocation: "middle",
      nameGap: 24,
    },
    yAxis: { ...yAxisBase, type: "value", name: "HRV (ms)", scale: true },
    series: [
      {
        type: "scatter",
        symbolSize: 9,
        itemStyle: { color: series[0], borderColor: ink.surface, borderWidth: 2 },
        data: pts.map((d) => [r1(d.prev_load), r1(d.hrv_ms), d.date]),
      },
    ],
  };
}

/** 3D hero: load the day before × sleep × HRV, slowly rotating. */
export function loadHrv3dOption(days: RecoveryDay[]): EChartsOption {
  const pts = days.filter((d) => d.hrv_ms != null && d.sleep_s != null);
  const axis3d = {
    axisLine: { lineStyle: { color: ink.axis } },
    axisLabel: { textStyle: { color: ink.secondary, fontSize: 10 } },
    splitLine: { lineStyle: { color: ink.grid } },
    nameTextStyle: { color: ink.secondary },
  };
  return {
    backgroundColor: "transparent",
    tooltip: { ...tooltipBase },
    visualMap: {
      show: false,
      dimension: 2,
      min: Math.min(...pts.map((d) => d.hrv_ms ?? 0)),
      max: Math.max(1, ...pts.map((d) => d.hrv_ms ?? 0)),
      inRange: { color: ["#1757ac", "#9dc8f7"] },
    },
    xAxis3D: { ...axis3d, type: "value", name: "Load before" },
    yAxis3D: { ...axis3d, type: "value", name: "Sleep h", scale: true },
    zAxis3D: { ...axis3d, type: "value", name: "HRV", scale: true },
    grid3D: {
      viewControl: { autoRotate: true, autoRotateSpeed: 4, distance: 270 },
      environment: "none",
    },
    series: [
      {
        type: "scatter3D",
        symbolSize: 8,
        data: pts.map((d) => [r1(d.prev_load), r1((d.sleep_s ?? 0) / 3600), r1(d.hrv_ms)]),
      },
    ],
  } as EChartsOption;
}

/** Energy in vs out per day (kcal), grouped bars on one axis. */
export function energyOption(points: FuelPoint[]): EChartsOption {
  return {
    ...base(),
    xAxis: { ...xAxisBase, type: "category", data: points.map((p) => shortDay(p.date)) },
    yAxis: { ...yAxisBase, type: "value", name: "kcal" },
    series: [
      {
        name: "In",
        type: "bar",
        barMaxWidth: 8,
        barGap: "20%",
        itemStyle: { color: series[0], borderRadius: [3, 3, 0, 0] },
        data: points.map((p) => r1(p.fuel.energy_in_kcal)),
      },
      {
        name: "Out",
        type: "bar",
        barMaxWidth: 8,
        itemStyle: { color: series[1], borderRadius: [3, 3, 0, 0] },
        data: points.map((p) => r1(p.fuel.energy_out_kcal)),
      },
    ],
  };
}

/** Protein eaten vs the target (grams). */
export function proteinOption(points: FuelPoint[]): EChartsOption {
  return {
    ...base(),
    xAxis: { ...xAxisBase, type: "category", data: points.map((p) => shortDay(p.date)) },
    yAxis: { ...yAxisBase, type: "value", name: "Protein (g)" },
    series: [
      {
        name: "Protein",
        type: "bar",
        barMaxWidth: 8,
        itemStyle: { color: series[2], borderRadius: [3, 3, 0, 0] },
        data: points.map((p) => r1(p.fuel.protein_g)),
      },
      {
        name: "Target",
        type: "line",
        step: "middle",
        showSymbol: false,
        lineStyle: { width: 2, color: ink.secondary, type: "dashed" },
        itemStyle: { color: ink.secondary },
        data: points.map((p) => r1(p.fuel.protein_target_g)),
      },
    ],
  };
}

/** Weigh-ins (dots) and the smoothed trend (line). */
export function weightOption(
  points: FuelPoint[],
  u: Units,
  goalKg: number | null = null,
): EChartsOption {
  const unit = u === "imperial" ? "lb" : "kg";
  const conv = (v: number | null) => (v == null ? null : r1(weightValue(v, u)));
  const goal = goalKg == null ? null : r1(weightValue(goalKg, u));
  const yAxis =
    goal == null
      ? { ...yAxisBase, type: "value" as const, name: unit, scale: true }
      : {
          ...yAxisBase,
          type: "value" as const,
          name: unit,
          scale: true,
          min: (v: { min: number }) => Math.min(v.min, goal),
          max: (v: { max: number }) => Math.max(v.max, goal),
        };
  return {
    ...base(),
    xAxis: { ...xAxisBase, type: "category", data: points.map((p) => shortDay(p.date)) },
    yAxis,
    series: [
      {
        name: "Weigh-in",
        type: "scatter",
        symbolSize: 8,
        itemStyle: { color: series[3], borderColor: ink.surface, borderWidth: 2 },
        data: points.map((p) => conv(p.weight_kg)),
      },
      {
        name: "Trend",
        type: "line",
        showSymbol: false,
        connectNulls: true,
        lineStyle: { width: 2, color: series[0] },
        itemStyle: { color: series[0] },
        data: points.map((p) => conv(p.weight_trend_kg)),
        markLine:
          goal == null
            ? undefined
            : {
                silent: true,
                symbol: "none",
                label: { formatter: "Goal" },
                lineStyle: { type: "dashed", color: series[3] },
                data: [{ yAxis: goal }],
              },
      },
    ],
  };
}
