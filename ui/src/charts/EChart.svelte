<script module lang="ts">
  let glLoaded: Promise<unknown> | null = null;
  /** Load echarts-gl once, only when a 3D chart is shown. */
  export function loadGl(): Promise<unknown> {
    glLoaded ??= import("echarts-gl");
    return glLoaded;
  }
</script>

<script lang="ts">
  import * as echarts from "echarts";
  import type { EChartsOption } from "echarts";
  import { onDestroy } from "svelte";

  let {
    option,
    height = 260,
    gl = false,
    empty = false,
    emptyText = "No data yet",
    label = "Chart",
  }: {
    option: EChartsOption;
    height?: number;
    /** Needs echarts-gl (3D). */
    gl?: boolean;
    /** Show the empty state instead of a canvas. */
    empty?: boolean;
    emptyText?: string;
    /** Accessible name of the chart. */
    label?: string;
  } = $props();

  let el: HTMLDivElement | undefined = $state();
  // `gl` is fixed for a chart's lifetime.
  // svelte-ignore state_referenced_locally
  let glReady = $state(!gl);
  let failed = $state("");
  let chart: echarts.ECharts | null = null;
  let chartEl: HTMLDivElement | null = null;
  let ro: ResizeObserver | null = null;

  // svelte-ignore state_referenced_locally
  if (gl)
    loadGl().then(
      () => (glReady = true),
      (e) => {
        failed = "3D view unavailable";
        console.error(e);
      },
    );

  function teardown() {
    ro?.disconnect();
    chart?.dispose();
    ro = null;
    chart = null;
    chartEl = null;
  }

  // (Re)initialise whenever the canvas element appears (it is absent while empty), then apply the option.
  $effect(() => {
    if (!el || !glReady) return;
    if (chartEl !== el) {
      teardown();
      chart = echarts.init(el, null, { renderer: "canvas" });
      chartEl = el;
      const c = chart;
      ro = new ResizeObserver(() => c.resize());
      ro.observe(el);
    }
    chart?.setOption(option, { notMerge: true });
  });

  onDestroy(teardown);
</script>

{#if empty}
  <div class="empty" style:height="{height}px">{emptyText}</div>
{:else if failed}
  <div class="empty" style:height="{height}px">{failed}</div>
{:else}
  <div class="chart" role="img" aria-label={label} bind:this={el} style:height="{height}px"></div>
{/if}

<style>
  .chart {
    width: 100%;
  }
  .empty {
    display: grid;
    place-items: center;
    color: var(--muted);
    font-size: 13px;
    border: 1px dashed var(--border);
    border-radius: 10px;
  }
</style>
