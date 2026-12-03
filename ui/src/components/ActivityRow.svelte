<script lang="ts">
  import type { Snippet } from "svelte";
  import type { Activity } from "../lib/bindings/Activity";
  import type { Units } from "../lib/bindings/Units";
  import * as f from "../lib/format";

  // One canonical activity: sport, time, distance, duration, HR, load and where it came from.
  let {
    activity: a,
    units,
    children,
  }: { activity: Activity; units: Units; children?: Snippet } = $props();
</script>

<div class="act">
  <div class="main">
    <div class="title">
      <strong>{a.sport_family}</strong>
      <span class="muted small">{f.day(a.date_local)} · {f.timeOfDay(a.start_utc)}</span>
      {#if a.user_locked}<span
          class="badge"
          title="Edited by hand; automatic merging leaves it alone"
        >
          locked
        </span>{/if}
    </div>
    <div class="stats small num">
      {#if a.distance_m != null}<span>{f.distance(a.distance_m, units, 2)}</span>{/if}
      <span>{f.duration(a.moving_s)}</span>
      {#if a.avg_hr != null}<span>{f.num(a.avg_hr, 0, "bpm")}</span>{/if}
      {#if a.trimp != null}<span>TRIMP {a.trimp.toFixed(0)}</span>{/if}
      {#if a.strain != null}<span>strain {a.strain.toFixed(1)}</span>{/if}
    </div>
  </div>
  <div class="row">
    {#each a.sources as s (s)}<span class="badge">{f.sourceName(s)}</span>{/each}
    {@render children?.()}
  </div>
</div>

<style>
  .act {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    padding: 8px 0;
    border-bottom: 1px solid var(--border);
    flex-wrap: wrap;
  }
  .act:last-child {
    border-bottom: 0;
  }
  .title {
    display: flex;
    gap: 8px;
    align-items: baseline;
  }
  .stats {
    display: flex;
    gap: 12px;
    color: var(--muted);
    margin-top: 2px;
  }
</style>
