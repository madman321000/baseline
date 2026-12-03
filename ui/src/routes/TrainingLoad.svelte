<script lang="ts">
  import { errText, trainingLoad } from "../lib/api";
  import type { TrainingLoad } from "../lib/bindings/TrainingLoad";
  import FormChart from "../charts/FormChart.svelte";
  import LoadChart from "../charts/LoadChart.svelte";
  import StrainChart from "../charts/StrainChart.svelte";
  import WeekLoadHero from "../charts/WeekLoadHero.svelte";
  import Loading from "../components/Loading.svelte";
  import Range from "../components/Range.svelte";

  let { tick }: { tick: number } = $props();

  let days = $state(90);
  let data = $state<TrainingLoad | null>(null);
  let error = $state("");

  // Only the latest request may update the screen (a slow, older range must not win).
  let seq = 0;
  $effect(() => {
    void tick;
    const my = ++seq;
    trainingLoad(days)
      .then((d) => {
        if (my !== seq) return;
        data = d;
        error = "";
      })
      .catch((e) => {
        if (my === seq) error = errText(e);
      });
  });
</script>

<section class="page">
  <div class="page-head">
    <h1>Training load</h1>
    <Range
      bind:value={days}
      options={[
        [42, "6 wk"],
        [90, "90 days"],
        [180, "6 mo"],
        [365, "1 yr"],
      ]}
    />
  </div>
  {#if !data}
    <Loading {error} />
  {:else}
    <div class="card">
      <h2>Load, fitness and fatigue</h2>
      <p class="muted small">
        Daily TRIMP from every activity, deduplicated. Fitness is the 42-day average, fatigue the
        7-day.
      </p>
      <LoadChart points={data.points} />
    </div>
    <div class="grid two">
      <div class="card">
        <h2>Form</h2>
        <p class="muted small">
          Yesterday's fitness minus fatigue. Above zero: fresh. Below: carrying fatigue.
        </p>
        <FormChart points={data.points} />
      </div>
      <div class="card">
        <h2>WHOOP strain</h2>
        <p class="muted small">
          Per activity, on WHOOP's 0–21 scale. Shown beside TRIMP, never added to it.
        </p>
        <StrainChart strain={data.strain} dates={data.points.map((p) => p.date)} />
      </div>
    </div>
    <div class="card">
      <h2>Weekly pattern</h2>
      <p class="muted small">Load by week and weekday. Drag to turn the 3D view.</p>
      <WeekLoadHero weeks={data.weeks} />
    </div>
  {/if}
</section>
