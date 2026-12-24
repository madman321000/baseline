<script lang="ts">
  import { errText, todayView } from "../lib/api";
  import type { AcwrBand } from "../lib/bindings/AcwrBand";
  import type { Arrow } from "../lib/bindings/Arrow";
  import type { Today } from "../lib/bindings/Today";
  import type { Units } from "../lib/bindings/Units";
  import type { Vital } from "../lib/bindings/Vital";
  import * as f from "../lib/format";
  import Loading from "../components/Loading.svelte";
  import ActivityRow from "../components/ActivityRow.svelte";

  let { units, tick }: { units: Units; tick: number } = $props();

  let data = $state<Today | null>(null);
  let error = $state("");
  let date = $state<string | null>(null);
  let today = $state("");

  function step(by: number) {
    if (!data) return;
    date = f.stepDay(date ?? data.date, by, today);
  }

  // Only the latest request may update the screen (a slow, older range must not win).
  let seq = 0;
  $effect(() => {
    void tick;
    const my = ++seq;
    const requested = date;
    todayView(requested ?? undefined)
      .then((d) => {
        if (my !== seq) return;
        if (requested === null) today = d.date;
        data = d;
        error = "";
      })
      .catch((e) => {
        if (my === seq) error = errText(e);
      });
  });

  const arrows: Record<Arrow, string> = {
    strong_up: "↑↑",
    up: "↑",
    flat: "→",
    down: "↓",
    strong_down: "↓↓",
  };

  const bands: Record<AcwrBand, [string, string]> = {
    under: ["", "Below usual load"],
    optimal: ["good", "In your usual range"],
    caution: ["warning", "Above usual load"],
    high_risk: ["critical", "Load spike"],
  };

  function vs(v: Vital | null, digits = 0): string {
    if (!v) return "";
    const m = v.compare.mean7;
    return m == null ? "building baseline" : `7-day avg ${m.toFixed(digits)}`;
  }
</script>

<section class="page">
  <div class="page-head">
    <div>
      <h1>Day</h1>
      {#if data}<p class="muted small">{f.day(data.date)}</p>{/if}
    </div>
    <div class="day-nav">
      <button aria-label="Previous day" disabled={!data} onclick={() => step(-1)}>←</button>
      <button disabled={date === null} onclick={() => (date = null)}>Today</button>
      <button aria-label="Next day" disabled={!data || date === null} onclick={() => step(1)}>
        →
      </button>
    </div>
  </div>

  {#if !data}
    <Loading {error} />
  {:else}
    <h3>Readiness</h3>
    <div class="grid tiles">
      <div class="card tile">
        <h3>Recovery</h3>
        <div class="value">{f.num(data.recovery_score, 0, "%")}</div>
        <div class="sub">{data.recovery_score == null ? "no WHOOP recovery yet" : "WHOOP"}</div>
      </div>
      <div class="card tile">
        <h3>HRV</h3>
        <div class="value">
          {f.num(data.hrv?.compare.value, 0, "ms")}
          {#if data.hrv?.arrow}<span class="arrow" title="vs your 7-day baseline">
              {arrows[data.hrv.arrow]}
            </span>{/if}
        </div>
        <div class="sub">{vs(data.hrv)}{data.hrv ? ` · ${f.sourceName(data.hrv.source)}` : ""}</div>
      </div>
      <div class="card tile">
        <h3>Resting HR</h3>
        <div class="value">
          {f.num(data.rhr?.compare.value, 0, "bpm")}
          {#if data.rhr?.arrow}<span class="arrow" title="vs your 7-day baseline">
              {arrows[data.rhr.arrow]}
            </span>{/if}
        </div>
        <div class="sub">{vs(data.rhr)}{data.rhr ? ` · ${f.sourceName(data.rhr.source)}` : ""}</div>
      </div>
      <div class="card tile">
        <h3>Sleep</h3>
        <div class="value">{f.duration(data.sleep_s)}</div>
        <div class="sub">
          {data.sleep_perf == null ? "" : `${data.sleep_perf.toFixed(0)}% of need`}
        </div>
      </div>
    </div>

    <h3>Load</h3>
    <div class="grid tiles">
      <div class="card tile">
        <h3>Fitness (CTL)</h3>
        <div class="value">{f.num(data.load?.ctl, 0)}</div>
        <div class="sub">42-day load</div>
      </div>
      <div class="card tile">
        <h3>Fatigue (ATL)</h3>
        <div class="value">{f.num(data.load?.atl, 0)}</div>
        <div class="sub">7-day load</div>
      </div>
      <div class="card tile">
        <h3>Form (TSB)</h3>
        <div class="value">{f.signed(data.load?.tsb, 0)}</div>
        <div class="sub">positive = fresh</div>
      </div>
      <div class="card tile">
        <h3>Acute : chronic</h3>
        <div class="value">{f.num(data.load?.acwr, 2)}</div>
        <div class="sub">
          {#if data.acwr_band}
            <span class="status {bands[data.acwr_band][0]}">{bands[data.acwr_band][1]}</span>
          {:else}
            building fitness baseline
          {/if}
        </div>
      </div>
    </div>

    <h3>Fuel</h3>
    <div class="grid tiles">
      <div class="card tile">
        <h3>Energy in / out</h3>
        <div class="value">
          {f.num(data.fuel.energy_in_kcal, 0)}<span class="muted"> / </span>{f.num(
            data.fuel.energy_out_kcal,
            0,
          )}
        </div>
        <div class="sub">kcal · balance {f.signed(data.fuel.balance_kcal, 0)}</div>
      </div>
      <div class="card tile">
        <h3>Protein</h3>
        <div class="value">{f.num(data.fuel.protein_g, 0, "g")}</div>
        <div class="sub">
          {data.fuel.protein_g_per_kg == null
            ? ""
            : `${data.fuel.protein_g_per_kg.toFixed(1)} g/kg`}
          {data.fuel.protein_target_g == null
            ? ""
            : ` · target ${data.fuel.protein_target_g.toFixed(0)} g`}
        </div>
      </div>
      <div class="card tile">
        <h3>Weight trend</h3>
        <div class="value">{f.weight(data.weight_trend_kg, units)}</div>
        <div class="sub">
          {data.weight_change_7d_kg == null
            ? ""
            : `${f.signed(f.weightValue(data.weight_change_7d_kg, units), 1, units === "imperial" ? "lb" : "kg")} in 7 days`}
        </div>
      </div>
    </div>

    <h3>Activities</h3>
    <div class="card">
      {#if data.activities.length === 0}
        <p class="muted">No activities on this day.</p>
      {:else}
        {#each data.activities as a (a.id)}
          <ActivityRow activity={a} {units} />
        {/each}
      {/if}
    </div>
  {/if}
</section>

<style>
  .day-nav {
    display: flex;
    gap: 6px;
  }
  .arrow {
    font-size: 16px;
    color: var(--muted);
    margin-left: 4px;
  }
</style>
