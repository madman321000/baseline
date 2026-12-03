<script lang="ts">
  import type { LoadPoint } from "../lib/bindings/LoadPoint";
  import EChart from "./EChart.svelte";
  import { formOption } from "./load.options";

  let { points, height = 160 }: { points: LoadPoint[]; height?: number } = $props();
</script>

<EChart option={formOption(points)} empty={points.length === 0} {height} label="Form (TSB)" />
