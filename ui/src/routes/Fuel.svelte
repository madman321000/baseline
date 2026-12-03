<script lang="ts">
  import { errText, fuel } from "../lib/api";
  import type { FuelPoint } from "../lib/bindings/FuelPoint";
  import type { Units } from "../lib/bindings/Units";
  import EChart from "../charts/EChart.svelte";
  import { energyOption, proteinOption, weightOption } from "../charts/recovery.options";
  import Loading from "../components/Loading.svelte";
  import Range from "../components/Range.svelte";

  let { units, tick }: { units: Units; tick: number } = $props();

  let days = $state(30);
  let data = $state<FuelPoint[] | null>(null);
  let error = $state("");

  // Only the latest request may update the screen (a slow, older range must not win).
  let seq = 0;
  $effect(() => {
    void tick;
    const my = ++seq;
    fuel(days)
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
    <h1>Fuel</h1>
    <Range
      bind:value={days}
      options={[
        [14, "2 wk"],
        [30, "30 days"],
        [90, "90 days"],
      ]}
    />
  </div>
  {#if !data}
    <Loading {error} />
  {:else}
    <div class="card">
      <h2>Energy in and out</h2>
      <p class="muted small">
        In: MacroFactor (via Apple Health). Out: active + resting energy, one source per day.
      </p>
      <EChart
        option={energyOption(data)}
        empty={!data.some((p) => p.fuel.energy_in_kcal != null || p.fuel.energy_out_kcal != null)}
        emptyText="No nutrition or energy data yet: check Health Auto Export on the Connections screen"
        height={240}
        label="Energy in and out"
      />
    </div>
    <div class="grid two">
      <div class="card">
        <h2>Protein</h2>
        <EChart
          option={proteinOption(data)}
          empty={!data.some((p) => p.fuel.protein_g != null)}
          height={220}
          label="Protein against target"
        />
      </div>
      <div class="card">
        <h2>Weight</h2>
        <EChart
          option={weightOption(data, units)}
          empty={!data.some((p) => p.weight_kg != null)}
          height={220}
          label="Weight and trend"
        />
      </div>
    </div>
  {/if}
</section>
