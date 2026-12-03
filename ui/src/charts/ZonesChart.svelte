<script lang="ts">
  import type { WeeklyZones } from "../lib/bindings/WeeklyZones";
  import EChart from "./EChart.svelte";
  import { zonesStackedOption } from "./running.options";

  let { weeks, height = 240 }: { weeks: WeeklyZones[]; height?: number } = $props();
</script>

<EChart
  option={zonesStackedOption(weeks)}
  empty={weeks.every((w) => w.minutes.every((m) => m === 0))}
  emptyText="No heart-rate zone time yet"
  {height}
  label="Weekly time in HR zones"
/>
