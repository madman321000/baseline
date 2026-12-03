// Chart tokens. The app is dark only; every color here was checked with the dataviz validator against
// the panel surface (#12151d): categorical slots 1–4 pass CVD/normal-vision/contrast; the zone ramp
// passes as an ordinal one-hue ramp.
import type { EChartsOption } from "echarts";

export const ink = {
  primary: "#e6e8ef",
  secondary: "#8b91a5",
  grid: "#232838",
  axis: "#343a4d",
  surface: "#12151d",
};

/** Categorical series in fixed order: 1 blue, 2 orange, 3 aqua, 4 yellow. Never cycled. */
export const series = ["#338ced", "#e76624", "#00a888", "#d28e05"] as const;

/** HR zones Z1..Z5: one hue, darker = easier (ordinal ramp). */
export const zones = ["#1757ac", "#2370cd", "#338ced", "#6aabf1", "#9dc8f7"] as const;

/** Sequential blue ramp (near zero recedes into the surface), for heatmaps / 3D bars. */
export const sequential = ["#1a2233", "#1757ac", "#2370cd", "#338ced", "#6aabf1", "#9dc8f7"];

/** Status colors: reserved for state, always shown with a label. */
export const status = {
  good: "#0aac23",
  warning: "#fbb315",
  serious: "#f18a59",
  critical: "#dc3c3d",
} as const;

const axisCommon = {
  axisLine: { lineStyle: { color: ink.axis } },
  axisTick: { show: false },
  axisLabel: { color: ink.secondary, fontSize: 11 },
  splitLine: { lineStyle: { color: ink.grid, width: 1 } },
  nameTextStyle: { color: ink.secondary, fontSize: 11 },
};

export const xAxisBase = { ...axisCommon, splitLine: { show: false } };
export const yAxisBase = { ...axisCommon, axisLine: { show: false } };

export const tooltipBase = {
  backgroundColor: "#181c26",
  borderColor: "#2c3245",
  textStyle: { color: ink.primary, fontSize: 12 },
  extraCssText: "border-radius:8px;box-shadow:0 6px 24px rgba(0,0,0,.35);",
};

/** Options every chart starts from. */
export function base(): EChartsOption {
  return {
    backgroundColor: "transparent",
    textStyle: { color: ink.primary, fontFamily: "inherit" },
    animationDuration: 400,
    animationDurationUpdate: 300,
    grid: { left: 48, right: 16, top: 36, bottom: 28, containLabel: false },
    legend: {
      top: 0,
      right: 0,
      icon: "roundRect",
      itemWidth: 10,
      itemHeight: 10,
      textStyle: { color: ink.secondary, fontSize: 11 },
    },
    tooltip: {
      ...tooltipBase,
      trigger: "axis",
      axisPointer: { type: "line", lineStyle: { color: ink.axis } },
    },
  };
}
