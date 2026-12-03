<script lang="ts">
  import type { EChartsOption } from "echarts";
  import EChart from "./EChart.svelte";

  // A 3D hero visual with its 2D equivalent one click away. Starts in 2D when the system asks for
  // reduced motion (the 3D view auto-rotates).
  let {
    label,
    option2d,
    option3d,
    empty = false,
    height = 380,
  }: {
    label: string;
    option2d: EChartsOption;
    option3d: EChartsOption;
    empty?: boolean;
    height?: number;
  } = $props();

  const reduced =
    typeof window !== "undefined" &&
    window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
  let mode: "3d" | "2d" = $state(reduced ? "2d" : "3d");
</script>

<div class="hero">
  <div class="toggle" role="group" aria-label="{label} view">
    <button class:on={mode === "3d"} aria-pressed={mode === "3d"} onclick={() => (mode = "3d")}>
      3D
    </button>
    <button class:on={mode === "2d"} aria-pressed={mode === "2d"} onclick={() => (mode = "2d")}>
      2D
    </button>
  </div>
  {#if mode === "3d"}
    <EChart option={option3d} gl {empty} {height} label="{label} (3D)" />
  {:else}
    <EChart option={option2d} {empty} {height} {label} />
  {/if}
</div>

<style>
  .hero {
    position: relative;
    padding-top: 36px;
  }
  .toggle {
    position: absolute;
    top: 0;
    right: 0;
    z-index: 2;
    display: flex;
    border: 1px solid var(--border);
    border-radius: 8px;
    overflow: hidden;
  }
  .toggle button {
    background: transparent;
    color: var(--muted);
    border: 0;
    padding: 4px 10px;
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }
  .toggle button.on {
    background: var(--panel-2);
    color: var(--text);
  }
</style>
