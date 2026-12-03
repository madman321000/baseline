<script lang="ts">
  import type { RecoveryDay } from "../lib/bindings/RecoveryDay";
  import Hero from "./Hero.svelte";
  import { loadHrv3dOption, loadHrvOption } from "./recovery.options";

  let { days }: { days: RecoveryDay[] } = $props();
</script>

<Hero
  label="Load the day before against HRV"
  option3d={loadHrv3dOption(days)}
  option2d={loadHrvOption(days)}
  empty={!days.some((d) => d.hrv_ms != null)}
/>
