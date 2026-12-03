<script lang="ts">
  import { errText, running } from "../lib/api";
  import type { Running } from "../lib/bindings/Running";
  import type { Units } from "../lib/bindings/Units";
  import * as f from "../lib/format";
  import PaceHrHero from "../charts/PaceHrHero.svelte";
  import WeeklyDistanceChart from "../charts/WeeklyDistanceChart.svelte";
  import ZonesChart from "../charts/ZonesChart.svelte";
  import Loading from "../components/Loading.svelte";
  import Range from "../components/Range.svelte";

  let { units, tick }: { units: Units; tick: number } = $props();

  let weeks = $state(12);
  let scope = $state<"runs" | "all">("runs");
  let data = $state<Running | null>(null);
  let error = $state("");

  // Only the latest request may update the screen (a slow, older range must not win).
  let seq = 0;
  $effect(() => {
    void tick;
    const my = ++seq;
    running(weeks)
      .then((d) => {
        if (my !== seq) return;
        data = d;
        error = "";
      })
      .catch((e) => {
        if (my === seq) error = errText(e);
      });
  });

  const rows = $derived(data ? [...data.weeks].reverse() : []);
</script>

<section class="page">
  <div class="page-head">
    <h1>Running</h1>
    <Range
      bind:value={weeks}
      label="Weeks"
      options={[
        [8, "8 wk"],
        [12, "12 wk"],
        [26, "26 wk"],
        [52, "52 wk"],
      ]}
    />
  </div>
  {#if !data}
    <Loading {error} />
  {:else}
    <div class="grid two">
      <div class="card">
        <h2>Weekly distance</h2>
        <WeeklyDistanceChart weeks={data.weeks} {units} />
      </div>
      <div class="card">
        <div class="page-head">
          <h2>Time in HR zones</h2>
          <div class="seg" role="group" aria-label="Zone scope">
            <button
              class:on={scope === "runs"}
              aria-pressed={scope === "runs"}
              onclick={() => (scope = "runs")}
            >
              Runs
            </button>
            <button
              class:on={scope === "all"}
              aria-pressed={scope === "all"}
              onclick={() => (scope = "all")}
            >
              All training
            </button>
          </div>
        </div>
        <ZonesChart weeks={scope === "runs" ? data.zones_runs : data.zones_all} />
      </div>
    </div>

    <div class="card">
      <h2>Weeks</h2>
      {#if rows.every((w) => w.run_count === 0)}
        <p class="muted">No runs in this range.</p>
      {:else}
        <div class="scroll">
          <table>
            <thead>
              <tr>
                <th>Week of</th>
                <th>Runs</th>
                <th>Distance</th>
                <th>Time</th>
                <th>Avg pace</th>
                <th>Longest</th>
                <th>Best km</th>
                {#each [1, 2, 3, 4, 5] as z (z)}<th>Z{z} pace</th>{/each}
              </tr>
            </thead>
            <tbody>
              {#each rows as w (w.week_start)}
                <tr>
                  <td>{f.shortDay(w.week_start)}</td>
                  <td>{w.run_count}</td>
                  <td>{f.distance(w.distance_m, units)}</td>
                  <td>{f.duration(w.moving_s)}</td>
                  <td>{f.pace(w.avg_pace_s_per_km, units)}</td>
                  <td>{w.longest_run_m ? f.distance(w.longest_run_m, units) : f.dash}</td>
                  <td>{w.best_km_s == null ? f.dash : f.clock(w.best_km_s)}</td>
                  {#each w.pace_by_zone_s_per_km as p, i (i)}<td>{f.pace(p, units)}</td>{/each}
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    </div>

    <div class="card">
      <h2>Pace and heart rate</h2>
      <p class="muted small">
        Each run's average pace against its average HR; lighter is more recent.
      </p>
      <PaceHrHero runs={data.runs} {units} />
    </div>
  {/if}
</section>

<style>
  .scroll {
    overflow-x: auto;
  }
</style>
