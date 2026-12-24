<script lang="ts">
  import { errText, fuel, getSettings, saveSettings, weightGoal } from "../lib/api";
  import type { FuelPoint } from "../lib/bindings/FuelPoint";
  import type { Settings } from "../lib/bindings/Settings";
  import type { Units } from "../lib/bindings/Units";
  import type { WeightGoal } from "../lib/bindings/WeightGoal";
  import EChart from "../charts/EChart.svelte";
  import { weightOption } from "../charts/recovery.options";
  import Loading from "../components/Loading.svelte";
  import Range from "../components/Range.svelte";
  import { dash, dayWithYear, parseWeightGoal, signed, weight, weightValue } from "../lib/format";

  let { units, tick, onsaved }: { units: Units; tick: number; onsaved: (s: Settings) => void } =
    $props();

  let days = $state(30);
  let data = $state<FuelPoint[] | null>(null);
  let goal = $state<WeightGoal | null>(null);
  let goalInput = $state("");
  let error = $state("");
  let goalError = $state("");
  let reload = $state(0);

  let seq = 0;
  let goalLoaded = false;
  const fillGoalInput = (s: Settings) => {
    goalInput = s.weight_goal_kg == null ? "" : weightValue(s.weight_goal_kg, s.units).toFixed(1);
  };
  $effect(() => {
    void tick;
    void reload;
    const my = ++seq;
    Promise.all([fuel(days), weightGoal(), getSettings()])
      .then(([d, g, s]) => {
        if (my !== seq) return;
        data = d;
        goal = g;
        if (!goalLoaded) {
          goalLoaded = true;
          fillGoalInput(s);
        }
        error = "";
      })
      .catch((e) => {
        if (my === seq) error = errText(e);
      });
  });

  const trends = $derived((data ?? []).map((p) => p.weight_trend_kg).filter((v) => v != null));
  const rangeChange = $derived(trends.length > 1 ? trends[trends.length - 1]! - trends[0]! : null);
  const unitName = $derived(units === "imperial" ? "lb" : "kg");
  const eta = $derived(
    goal?.eta ? dayWithYear(goal.eta, new Date().toISOString().slice(0, 10)) : dash,
  );

  async function saveGoal() {
    goalError = "";
    try {
      const goalKg = parseWeightGoal(goalInput, units);
      const next = await saveSettings({ ...(await getSettings()), weight_goal_kg: goalKg });
      fillGoalInput(next);
      onsaved(next);
      reload++;
    } catch (e) {
      goalError = errText(e);
    }
  }
</script>

<section class="page">
  <div class="page-head">
    <h1>Weight</h1>
    <Range
      bind:value={days}
      options={[
        [7, "Week"],
        [30, "Month"],
        [182, "6 months"],
        [365, "Year"],
      ]}
    />
  </div>
  {#if !data}
    <Loading {error} />
  {:else}
    <div class="grid tiles">
      <div class="card tile">
        <div class="sub">Trend</div>
        <div class="value">{weight(goal?.trend_kg ?? trends[trends.length - 1], units)}</div>
      </div>
      <div class="card tile">
        <div class="sub">Change over range</div>
        <div class="value">
          {signed(rangeChange == null ? null : weightValue(rangeChange, units), 1, unitName)}
        </div>
      </div>
      <div class="card tile">
        <div class="sub">Goal</div>
        <div class="value">{weight(goal?.goal_kg, units)}</div>
        <div class="sub">
          {goal?.remaining_kg == null
            ? "Set a goal below"
            : `${weight(Math.abs(goal.remaining_kg), units)} to go`}
        </div>
      </div>
      <div class="card tile">
        <div class="sub">Predicted goal date</div>
        <div class="value">{eta}</div>
        <div class="sub">
          {goal == null
            ? "Set a goal to see a prediction"
            : goal.weekly_rate_kg == null
              ? "Needs 30 days of weigh-ins"
              : `At ${signed(weightValue(goal.weekly_rate_kg, units), 2, unitName)} per week`}
        </div>
      </div>
    </div>
    <div class="card">
      <h2>Weigh-ins and trend</h2>
      <EChart
        option={weightOption(data, units, goal?.goal_kg ?? null)}
        empty={!data.some((p) => p.weight_kg != null)}
        height={300}
        label="Weight, trend and goal"
      />
    </div>
    <div class="card">
      <h2>Weight goal</h2>
      <label class="field">
        Goal ({unitName})
        <input inputmode="decimal" bind:value={goalInput} placeholder="none" />
      </label>
      <div>
        <button onclick={saveGoal}>Save goal</button>
      </div>
      {#if goalError}<p class="small" role="alert">{goalError}</p>{/if}
      <p class="small muted">
        The prediction extrapolates the last 30 days of trend; it shows no date when the trend is
        flat or heading away from the goal.
      </p>
    </div>
  {/if}
</section>
