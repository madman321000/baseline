<script lang="ts">
  import type { DayValue } from "../lib/bindings/DayValue";
  import EChart from "./EChart.svelte";
  import { strainOption } from "./load.options";

  let {
    strain,
    dates,
    height = 160,
  }: { strain: DayValue[]; dates: string[]; height?: number } = $props();
</script>

<EChart
  option={strainOption(strain, dates)}
  empty={strain.length === 0}
  emptyText="No WHOOP strain in this range"
  {height}
  label="WHOOP strain per activity"
/>
