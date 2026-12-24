// Option builders for the Training load screen. Pure: typed data in, ECharts option out.
import type { EChartsOption } from "echarts";
import type { DayValue } from "../lib/bindings/DayValue";
import type { LoadPoint } from "../lib/bindings/LoadPoint";
import type { WeekCell } from "../lib/bindings/WeekCell";
import { shortDay } from "../lib/format";
import {
  activePalette,
  axis3d,
  base,
  tooltipBase,
  xAxisBase,
  yAxisBase,
  type Palette,
} from "./theme";

export const WEEKDAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

const r1 = (v: number) => Math.round(v * 10) / 10;

/** Daily load (bars) with fitness (CTL) and fatigue (ATL): one axis, all in TRIMP units. */
export function loadOption(points: LoadPoint[], p: Palette = activePalette()): EChartsOption {
  const { ink, series } = p;
  return {
    ...base(p),
    xAxis: { ...xAxisBase(p), type: "category", data: points.map((p) => shortDay(p.date)) },
    yAxis: { ...yAxisBase(p), type: "value", name: "TRIMP" },
    series: [
      {
        name: "Daily load",
        type: "bar",
        data: points.map((p) => r1(p.load)),
        itemStyle: { color: p.neutral, borderRadius: [3, 3, 0, 0] },
        barMaxWidth: 8,
      },
      {
        name: "Fitness (CTL)",
        type: "line",
        data: points.map((p) => r1(p.ctl)),
        showSymbol: false,
        lineStyle: { width: 2, color: series[0] },
        itemStyle: { color: series[0] },
        endLabel: { show: true, formatter: "Fitness", color: ink.secondary, fontSize: 11 },
      },
      {
        name: "Fatigue (ATL)",
        type: "line",
        data: points.map((p) => r1(p.atl)),
        showSymbol: false,
        lineStyle: { width: 2, color: series[1] },
        itemStyle: { color: series[1] },
        endLabel: { show: true, formatter: "Fatigue", color: ink.secondary, fontSize: 11 },
      },
    ],
    grid: { left: 48, right: 64, top: 36, bottom: 28 },
  };
}

/** Form (TSB): positive = fresh (blue), negative = fatigued (red). Diverging around zero. */
export function formOption(points: LoadPoint[], p: Palette = activePalette()): EChartsOption {
  const { series, negative } = p;
  return {
    ...base(p),
    legend: { show: false },
    xAxis: { ...xAxisBase(p), type: "category", data: points.map((p) => shortDay(p.date)) },
    yAxis: { ...yAxisBase(p), type: "value", name: "Form (TSB)" },
    series: [
      {
        name: "Form (TSB)",
        type: "bar",
        barMaxWidth: 8,
        data: points.map((p) => ({
          value: r1(p.tsb),
          itemStyle: {
            color: p.tsb >= 0 ? series[0] : negative,
            borderRadius: p.tsb >= 0 ? [3, 3, 0, 0] : [0, 0, 3, 3],
          },
        })),
      },
    ],
  };
}

/** WHOOP strain per activity, beside TRIMP (never mixed into load). */
export function strainOption(
  strain: DayValue[],
  dates: string[],
  p: Palette = activePalette(),
): EChartsOption {
  const { ink, series } = p;
  return {
    ...base(p),
    legend: { show: false },
    tooltip: {
      ...tooltipBase(p),
      trigger: "item",
      formatter: (p: any) => `${p.name}<br/>Strain ${p.value}`,
    },
    xAxis: { ...xAxisBase(p), type: "category", data: dates.map(shortDay) },
    yAxis: { ...yAxisBase(p), type: "value", name: "WHOOP strain", min: 0, max: 21 },
    series: [
      {
        name: "Strain",
        type: "scatter",
        symbolSize: 9,
        itemStyle: { color: series[2], borderColor: ink.surface, borderWidth: 2 },
        data: strain.map((s) => [shortDay(s.date), r1(s.value)]),
      },
    ],
  };
}

/** Max daily load across the cells (for the color scale). */
export const maxLoad = (weeks: WeekCell[]): number => Math.max(1, ...weeks.map((w) => w.load));

/** 2D equivalent of the 3D hero: weeks × weekday heatmap of daily load. */
export function weekHeatOption(weeks: WeekCell[], p: Palette = activePalette()): EChartsOption {
  const { ink, sequential } = p;
  const starts = [...new Set(weeks.map((w) => w.week_start))].sort();
  return {
    ...base(p),
    legend: { show: false },
    tooltip: {
      ...tooltipBase(p),
      trigger: "item",
      formatter: (p: any) =>
        `Week of ${shortDay(starts[p.value[1]] ?? "")}, ${WEEKDAYS[p.value[0]]}<br/>Load ${p.value[2]}`,
    },
    grid: { left: 64, right: 16, top: 8, bottom: 56 },
    xAxis: { ...xAxisBase(p), type: "category", data: WEEKDAYS },
    yAxis: { ...yAxisBase(p), type: "category", data: starts.map(shortDay), inverse: true },
    visualMap: {
      min: 0,
      max: maxLoad(weeks),
      calculable: false,
      orient: "horizontal",
      left: "center",
      bottom: 0,
      itemHeight: 120,
      textStyle: { color: ink.secondary, fontSize: 11 },
      inRange: { color: sequential },
    },
    series: [
      {
        type: "heatmap",
        data: weeks.map((w) => [w.weekday, starts.indexOf(w.week_start), r1(w.load)]),
        itemStyle: { borderColor: ink.surface, borderWidth: 2, borderRadius: 3 },
      },
    ],
  };
}

/** 3D hero: weeks × weekday × load bars, slowly auto-rotating, draggable. */
export function weekBars3dOption(weeks: WeekCell[], p: Palette = activePalette()): EChartsOption {
  const starts = [...new Set(weeks.map((w) => w.week_start))].sort();
  const axis = axis3d(p);
  return {
    backgroundColor: "transparent",
    tooltip: { ...tooltipBase(p) },
    visualMap: {
      show: false,
      min: 0,
      max: maxLoad(weeks),
      inRange: { color: p.sequential.slice(1) },
    },
    xAxis3D: { ...axis, type: "category", name: "", data: WEEKDAYS },
    yAxis3D: { ...axis, type: "category", name: "", data: starts.map(shortDay) },
    zAxis3D: { ...axis, type: "value", name: "Load" },
    grid3D: {
      boxWidth: 90,
      boxDepth: Math.min(160, 12 * starts.length),
      viewControl: { autoRotate: true, autoRotateSpeed: 4, distance: 270, alpha: 25, beta: 30 },
      light: { main: { intensity: 1.1, shadow: false }, ambient: { intensity: 0.4 } },
      environment: "none",
    },
    series: [
      {
        type: "bar3D",
        shading: "lambert",
        bevelSize: 0.3,
        data: weeks.map((w) => [w.weekday, starts.indexOf(w.week_start), r1(w.load)]),
      },
    ],
  } as EChartsOption;
}
