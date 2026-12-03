<script lang="ts">
  import type { LoadPoint } from "../lib/bindings/LoadPoint";
  import EChart from "./EChart.svelte";
  import { loadOption } from "./load.options";

  let { points, height = 280 }: { points: LoadPoint[]; height?: number } = $props();
</script>

<EChart
  option={loadOption(points)}
  empty={points.length === 0}
  {height}
  label="Daily load, fitness and fatigue"
/>
