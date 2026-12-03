<script lang="ts">
  import type { Units } from "../lib/bindings/Units";
  import type { WeeklyRunning } from "../lib/bindings/WeeklyRunning";
  import EChart from "./EChart.svelte";
  import { weeklyDistanceOption } from "./running.options";

  let {
    weeks,
    units,
    height = 220,
  }: { weeks: WeeklyRunning[]; units: Units; height?: number } = $props();
</script>

<EChart
  option={weeklyDistanceOption(weeks, units)}
  empty={weeks.every((w) => w.run_count === 0)}
  {height}
  label="Weekly running distance"
/>
