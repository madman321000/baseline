<script lang="ts">
  import type { RunPoint } from "../lib/bindings/RunPoint";
  import type { Units } from "../lib/bindings/Units";
  import Hero from "./Hero.svelte";
  import { paceHr3dOption, paceHrOption } from "./running.options";

  let { runs, units }: { runs: RunPoint[]; units: Units } = $props();
</script>

<Hero
  label="Pace against heart rate"
  option3d={paceHr3dOption(runs, units)}
  option2d={paceHrOption(runs, units)}
  empty={!runs.some((r) => r.avg_hr != null)}
/>
