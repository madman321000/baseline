<script lang="ts">
  import type { WeekCell } from "../lib/bindings/WeekCell";
  import Hero from "./Hero.svelte";
  import { weekBars3dOption, weekHeatOption } from "./load.options";

  let { weeks }: { weeks: WeekCell[] } = $props();
</script>

<Hero
  label="Load by week and weekday"
  option3d={weekBars3dOption(weeks)}
  option2d={weekHeatOption(weeks)}
  empty={weeks.every((w) => w.load === 0)}
/>
