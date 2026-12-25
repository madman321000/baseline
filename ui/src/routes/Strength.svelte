<script lang="ts">
  import { errText, strength } from "../lib/api";
  import type { Strength } from "../lib/bindings/Strength";
  import * as f from "../lib/format";
  import EChart from "../charts/EChart.svelte";
  import {
    e1rmOption,
    relativeStrengthOption,
    weeklyVolumeOption,
  } from "../charts/strength.options";
  import Loading from "../components/Loading.svelte";
  import Range from "../components/Range.svelte";

  let { tick }: { tick: number } = $props();

  let weeks = $state(12);
  let data = $state<Strength | null>(null);
  let chosen = $state("");
  let error = $state("");

  let seq = 0;
  $effect(() => {
    void tick;
    const my = ++seq;
    strength(weeks)
      .then((d) => {
        if (my !== seq) return;
        data = d;
        if (!d.lifts.some((l) => l.exercise === chosen)) chosen = d.lifts[0]?.exercise ?? "";
        error = "";
      })
      .catch((e) => {
        if (my === seq) error = errText(e);
      });
  });

  const lift = $derived(data?.lifts.find((l) => l.exercise === chosen) ?? data?.lifts[0]);
  const mainRows = $derived(data ? data.lifts.filter((l) => l.is_main) : []);

  const last = (points: { value: number }[] | undefined) => points?.[points.length - 1]?.value;
  const withUnit = (v: number | null | undefined, unit: string) => f.num(v, 0, unit);
  const percent = (v: number | null) => (v == null ? f.dash : `${f.signed(v, 1)}%`);
  const times = (v: number | undefined) => (v == null ? f.dash : `${v.toFixed(2)}×`);
  const relativeNow = (exercise: string) =>
    last(data?.relative.find((r) => r.exercise === exercise)?.points);
</script>

<section class="page">
  <div class="page-head">
    <h1>Strength</h1>
    <Range
      bind:value={weeks}
      label="Volume weeks"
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
    <div class="card">
      <div class="page-head">
        <h2>Estimated 1RM</h2>
        <select bind:value={chosen} aria-label="Lift">
          {#each data.lifts as l (l.exercise)}
            <option value={l.exercise}>{l.exercise}</option>
          {/each}
        </select>
      </div>
      <p class="muted small">Diamonds mark each new personal record.</p>
      {#if lift}
        <EChart option={e1rmOption(lift, data.unit)} label={`${lift.exercise} estimated 1RM`} />
      {:else}
        <p class="muted">No lifts logged yet.</p>
      {/if}
    </div>

    <div class="card">
      <h2>Main lifts</h2>
      {#if mainRows.length === 0}
        <p class="muted">No main-lift sets yet.</p>
      {:else}
        <div class="scroll">
          <table>
            <thead>
              <tr>
                <th>Lift</th>
                <th>e1RM</th>
                <th>PR</th>
                <th>28 days</th>
                <th>84 days</th>
                <th>× bodyweight</th>
              </tr>
            </thead>
            <tbody>
              {#each mainRows as l (l.exercise)}
                <tr>
                  <td>{l.exercise}</td>
                  <td>{withUnit(last(l.e1rm), data.unit)}</td>
                  <td>{withUnit(l.pr, data.unit)}</td>
                  <td>{percent(l.change_28d_pct)}</td>
                  <td>{percent(l.change_84d_pct)}</td>
                  <td>{times(relativeNow(l.exercise))}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    </div>

    <div class="grid two">
      <div class="card">
        <h2>Relative strength</h2>
        <p class="muted small">Estimated 1RM as a multiple of bodyweight.</p>
        <EChart
          option={relativeStrengthOption(data.relative)}
          empty={data.relative.length === 0}
          emptyText="Log bodyweight to see relative strength"
          label="Relative strength over time"
        />
      </div>
      <div class="card">
        <h2>Weekly volume by muscle</h2>
        <p class="muted small">Weight × reps per week, in {data.unit}.</p>
        <EChart
          option={weeklyVolumeOption(data.weekly_volume, data.unit, data.volume_weeks)}
          empty={data.weekly_volume.length === 0}
          label="Weekly volume by muscle group"
        />
      </div>
    </div>
  {/if}
</section>

<style>
  .scroll {
    overflow-x: auto;
  }
</style>
