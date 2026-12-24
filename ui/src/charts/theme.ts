import type { EChartsOption } from "echarts";
import {
  loadAppearance,
  loadScheme,
  resolveAppearance,
  type ColorScheme,
  type ResolvedAppearance,
} from "../lib/appearance";

export interface Ink {
  primary: string;
  secondary: string;
  grid: string;
  axis: string;
  surface: string;
}

type Four = readonly [string, string, string, string];
type Six = readonly [string, string, string, string, string, string];

export interface Palette {
  ink: Ink;
  tooltip: { background: string; border: string };
  /** Categorical series in fixed order. Never cycled. */
  series: Four;
  /** HR zones Z1..Z5: one hue, ordinal ramp. */
  zones: readonly [string, string, string, string, string];
  /** Sequential ramp; the first step recedes into the mode's surface. */
  sequential: Six;
  neutral: string;
  negative: string;
}

interface SchemeColors {
  series: Four;
  sequential: Six;
}

const inks: Record<
  ResolvedAppearance,
  Pick<Palette, "ink" | "tooltip" | "neutral" | "negative">
> = {
  dark: {
    ink: {
      primary: "#e6e8ef",
      secondary: "#8b91a5",
      grid: "#232838",
      axis: "#343a4d",
      surface: "#12151d",
    },
    tooltip: { background: "#181c26", border: "#2c3245" },
    neutral: "#2a3146",
    negative: "#eb6263",
  },
  light: {
    ink: {
      primary: "#1b1f2a",
      secondary: "#5b6275",
      grid: "#e3e6ee",
      axis: "#c4c9d6",
      surface: "#ffffff",
    },
    tooltip: { background: "#eef0f6", border: "#d5d9e5" },
    neutral: "#d3d8e4",
    negative: "#c9393a",
  },
};

const schemes: Record<ColorScheme, Record<ResolvedAppearance, SchemeColors>> = {
  classic: {
    dark: {
      series: ["#338ced", "#e76624", "#00a888", "#d28e05"],
      sequential: ["#1a2233", "#1757ac", "#2370cd", "#338ced", "#6aabf1", "#9dc8f7"],
    },
    light: {
      series: ["#1a6fd1", "#c9501a", "#00826a", "#a06c00"],
      sequential: ["#e9eff9", "#9dc8f7", "#6aabf1", "#338ced", "#2370cd", "#1757ac"],
    },
  },
  ocean: {
    dark: {
      series: ["#00a888", "#338ced", "#d28e05", "#e76624"],
      sequential: ["#12261f", "#0b6b58", "#008f75", "#00a888", "#4cc4ab", "#8fdcca"],
    },
    light: {
      series: ["#00826a", "#1a6fd1", "#a06c00", "#c9501a"],
      sequential: ["#e6f4f0", "#8fdcca", "#4cc4ab", "#00a888", "#008f75", "#0b6b58"],
    },
  },
  ember: {
    dark: {
      series: ["#e76624", "#338ced", "#00a888", "#d28e05"],
      sequential: ["#2a1c14", "#9a3f12", "#c44f17", "#e76624", "#f09259", "#f7bd9b"],
    },
    light: {
      series: ["#c9501a", "#1a6fd1", "#00826a", "#a06c00"],
      sequential: ["#fbeee6", "#f7bd9b", "#f09259", "#e76624", "#c44f17", "#9a3f12"],
    },
  },
};

export function palette(mode: ResolvedAppearance, scheme: ColorScheme): Palette {
  const { series, sequential } = schemes[scheme][mode];
  const [, z1, z2, z3, z4, z5] = sequential;
  return { ...inks[mode], series, sequential, zones: [z1, z2, z3, z4, z5] };
}

export function activePalette(): Palette {
  return palette(resolveAppearance(loadAppearance()), loadScheme());
}

/** Status colors: reserved for state, always shown with a label. */
export const status = {
  good: "#0aac23",
  warning: "#fbb315",
  serious: "#f18a59",
  critical: "#dc3c3d",
} as const;

function axisCommon({ ink }: Palette) {
  return {
    axisLine: { lineStyle: { color: ink.axis } },
    axisTick: { show: false },
    axisLabel: { color: ink.secondary, fontSize: 11 },
    splitLine: { lineStyle: { color: ink.grid, width: 1 } },
    nameTextStyle: { color: ink.secondary, fontSize: 11 },
  };
}

export const xAxisBase = (p: Palette) => ({ ...axisCommon(p), splitLine: { show: false } });
export const yAxisBase = (p: Palette) => ({ ...axisCommon(p), axisLine: { show: false } });

export const tooltipBase = ({ ink, tooltip }: Palette) => ({
  backgroundColor: tooltip.background,
  borderColor: tooltip.border,
  textStyle: { color: ink.primary, fontSize: 12 },
  extraCssText: "border-radius:8px;box-shadow:0 6px 24px rgba(0,0,0,.35);",
});

export function axis3d({ ink }: Palette) {
  return {
    axisLine: { lineStyle: { color: ink.axis } },
    axisLabel: { textStyle: { color: ink.secondary, fontSize: 10 } },
    splitLine: { lineStyle: { color: ink.grid } },
    nameTextStyle: { color: ink.secondary },
  };
}

/** Options every chart starts from. */
export function base(p: Palette): EChartsOption {
  const { ink } = p;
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
      ...tooltipBase(p),
      trigger: "axis",
      axisPointer: { type: "line", lineStyle: { color: ink.axis } },
    },
  };
}
