<script lang="ts">
  import { errText, recovery } from "../lib/api";
  import type { RecoveryDay } from "../lib/bindings/RecoveryDay";
  import EChart from "../charts/EChart.svelte";
  import LoadHrvHero from "../charts/LoadHrvHero.svelte";
  import { hrvOption, rhrOption, sleepOption, trendOption } from "../charts/recovery.options";
  import { activePalette } from "../charts/theme";
  import Loading from "../components/Loading.svelte";
  import Range from "../components/Range.svelte";

  let { tick }: { tick: number } = $props();

  let days = $state(90);
  let data = $state<RecoveryDay[] | null>(null);
  let error = $state("");

  // Only the latest request may update the screen (a slow, older range must not win).
  let seq = 0;
  $effect(() => {
    void tick;
    const my = ++seq;
    recovery(days)
      .then((d) => {
        if (my !== seq) return;
        data = d;
        error = "";
      })
      .catch((e) => {
        if (my === seq) error = errText(e);
      });
  });

  const has = (k: keyof RecoveryDay) => !!data?.some((d) => d[k] != null);
</script>

<section class="page">
  <div class="page-head">
    <h1>Recovery</h1>
    <Range
      bind:value={days}
      options={[
        [30, "30 days"],
        [90, "90 days"],
        [180, "6 mo"],
        [365, "1 yr"],
      ]}
    />
  </div>
  {#if !data}
    <Loading {error} />
  {:else}
    <div class="grid two">
      <div class="card">
        <h2>Recovery score</h2>
        <EChart
          option={trendOption(
            data,
            data.map((d) => d.score),
            "Recovery (%)",
            activePalette().series[2],
          )}
          empty={!has("score")}
          height={180}
          label="Recovery score"
        />
      </div>
      <div class="card">
        <h2>HRV</h2>
        <EChart
          option={hrvOption(data)}
          empty={!has("hrv_ms")}
          height={180}
          label="Heart-rate variability"
        />
      </div>
      <div class="card">
        <h2>Resting heart rate</h2>
        <EChart
          option={rhrOption(data)}
          empty={!has("rhr")}
          height={180}
          label="Resting heart rate"
        />
      </div>
      <div class="card">
        <h2>Sleep</h2>
        <EChart option={sleepOption(data)} empty={!has("sleep_s")} height={180} label="Sleep" />
      </div>
    </div>
    <div class="card">
      <h2>Load and next-morning HRV</h2>
      <p class="muted small">
        Each point is a morning: the training load of the day before, sleep, and HRV.
      </p>
      <LoadHrvHero days={data} />
    </div>
  {/if}
</section>
