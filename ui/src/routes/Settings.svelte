<script lang="ts">
  import { appInfo, errText, getSettings, saveSettings } from "../lib/api";
  import type { AppInfo } from "../lib/bindings/AppInfo";
  import type { LiftMerge } from "../lib/bindings/LiftMerge";
  import type { Settings } from "../lib/bindings/Settings";
  import { convertWeightInput, parseWeightGoal, weightValue } from "../lib/format";
  import {
    APPEARANCES,
    COLOR_SCHEMES,
    loadAppearance,
    loadScheme,
    setAppearance,
    saveScheme,
    type Appearance,
    type ColorScheme,
  } from "../lib/appearance";
  import Loading from "../components/Loading.svelte";

  let { onsaved }: { onsaved: (s: Settings) => void } = $props();

  let appearance = $state<Appearance>(loadAppearance());
  let scheme = $state<ColorScheme>(loadScheme());

  function appearanceChanged() {
    setAppearance(appearance);
  }

  function schemeChanged() {
    saveScheme(scheme);
  }

  let s = $state<Settings | null>(null);
  let info = $state<AppInfo | null>(null);
  let error = $state("");
  let saved = $state("");
  let saving = $state(false);
  // Optional numbers are edited as text: empty = derived default.
  let hrMax = $state("");
  let hrRest = $state("");
  let weightGoalInput = $state("");
  let goalUnits = $state<Settings["units"]>("metric");

  let mergesInput = $state("");
  let mainInput = $state("");
  let trackedInput = $state("");

  const lines = (text: string) =>
    text
      .split("\n")
      .map((l) => l.trim())
      .filter((l) => l !== "");

  function parseMerges(text: string): LiftMerge[] {
    return lines(text).map((line) => {
      const [from, to, ...rest] = line.split("=>").map((p) => p.trim());
      if (!from || !to || rest.length) throw `Merge "${line}" must look like: Exercise => Lift.`;
      return { from, to };
    });
  }

  const zones: string[] = (Intl as any).supportedValuesOf?.("timeZone") ?? [];

  Promise.all([getSettings(), appInfo()])
    .then(([x, i]) => {
      s = x;
      info = i;
      hrMax = x.hr_max == null ? "" : String(x.hr_max);
      hrRest = x.hr_rest == null ? "" : String(x.hr_rest);
      goalUnits = x.units;
      mergesInput = x.lift_merges.map((m) => `${m.from} => ${m.to}`).join("\n");
      mainInput = x.main_lifts.join("\n");
      trackedInput = x.tracked_lifts.join("\n");
      weightGoalInput =
        x.weight_goal_kg == null ? "" : weightValue(x.weight_goal_kg, x.units).toFixed(1);
    })
    .catch((e) => (error = errText(e)));

  /** Empty = derived default; otherwise a whole number in range, or an error message. */
  function opt(v: string, name: string, lo: number, hi: number): number | null | string {
    if (v.trim() === "") return null;
    const n = Number(v);
    return Number.isFinite(n) && n >= lo && n <= hi
      ? n
      : `${name} must be a number from ${lo} to ${hi}, or empty.`;
  }

  function unitsChanged() {
    if (!s) return;
    weightGoalInput = convertWeightInput(weightGoalInput, goalUnits, s.units);
    goalUnits = s.units;
  }

  async function save(e: SubmitEvent) {
    e.preventDefault();
    if (!s) return;
    saving = true;
    saved = "";
    error = "";
    try {
      const max = opt(hrMax, "Max HR", 100, 240);
      const rest = opt(hrRest, "Resting HR", 25, 120);
      const bad = [max, rest].find((x) => typeof x === "string");
      if (typeof bad === "string") throw bad;
      const goalKg = parseWeightGoal(weightGoalInput, goalUnits);
      if (!Number.isFinite(s.protein_g_per_kg)) throw "Protein target must be a number.";
      const lift_merges = parseMerges(mergesInput);
      const next = await saveSettings({
        ...s,
        lift_merges,
        main_lifts: lines(mainInput),
        tracked_lifts: lines(trackedInput),
        hr_max: max as number | null,
        hr_rest: rest as number | null,
        weight_goal_kg: goalKg,
      });
      s = next;
      saved = "Saved.";
      onsaved(next);
    } catch (err) {
      error = errText(err);
    } finally {
      saving = false;
    }
  }
</script>

<section class="page">
  <div class="page-head"><h1>Settings</h1></div>
  <div class="card">
    <h2>Appearance</h2>
    <div class="grid fields">
      <label class="field">
        Appearance
        <select bind:value={appearance} onchange={appearanceChanged}>
          {#each APPEARANCES as a (a)}<option value={a}>{a}</option>{/each}
        </select>
      </label>
      <label class="field">
        Color scheme
        <select bind:value={scheme} onchange={schemeChanged}>
          {#each COLOR_SCHEMES as c (c)}<option value={c}>{c}</option>{/each}
        </select>
      </label>
    </div>
  </div>
  {#if !s}
    <Loading {error} />
  {:else}
    <form class="grid" onsubmit={save}>
      <div class="card">
        <h2>General</h2>
        <div class="grid fields">
          <label class="field">
            Time zone (for "day" boundaries)
            <input list="zones" bind:value={s.timezone} spellcheck="false" />
            <datalist id="zones">
              {#each zones as z (z)}<option value={z}></option>{/each}
            </datalist>
          </label>
          <label class="field">
            Units
            <select bind:value={s.units} onchange={unitsChanged}>
              <option value="metric">Metric (km, kg)</option>
              <option value="imperial">Imperial (mi, lb)</option>
            </select>
          </label>
          <label class="field">
            Weight goal ({s.units === "imperial" ? "lb" : "kg"})
            <input inputmode="decimal" bind:value={weightGoalInput} placeholder="none" />
          </label>
          <label class="field row-field">
            <input type="checkbox" bind:checked={s.launch_at_login} />
            Open at login (keeps the Health Auto Export receiver running)
          </label>
        </div>
      </div>

      <div class="card">
        <h2>Heart rate and load</h2>
        <p class="small muted">
          Used for TRIMP. Leave empty to derive them: max HR from WHOOP or your highest recorded HR,
          resting HR from the last 30 days.
        </p>
        <div class="grid fields">
          <label class="field">
            Max HR (bpm)
            <input inputmode="numeric" bind:value={hrMax} placeholder="derived" />
          </label>
          <label class="field">
            Resting HR (bpm)
            <input inputmode="numeric" bind:value={hrRest} placeholder="derived" />
          </label>
          <label class="field">
            TRIMP formula
            <select bind:value={s.sex}>
              <option value="male">Male coefficients</option>
              <option value="female">Female coefficients</option>
            </select>
          </label>
          <label class="field">
            Protein target (g per kg)
            <input type="number" step="0.1" min="0" bind:value={s.protein_g_per_kg} />
          </label>
        </div>
      </div>

      <div class="card">
        <h2>Lifts</h2>
        <p class="small muted">
          One lift per line. Names are matched ignoring case. Exercises that are not tracked still
          count toward volume.
        </p>
        <div class="grid fields">
          <label class="field">
            Main lifts (relative strength)
            <textarea rows="4" bind:value={mainInput} spellcheck="false"></textarea>
          </label>
          <label class="field">
            Tracked lifts (1RM, besides the main lifts)
            <textarea rows="8" bind:value={trackedInput} spellcheck="false"></textarea>
          </label>
          <label class="field">
            Extra exercise merges (Exercise =&gt; Lift)
            <textarea rows="4" bind:value={mergesInput} spellcheck="false"></textarea>
          </label>
        </div>
      </div>

      <div class="card">
        <h2>Sync</h2>
        <div class="grid fields">
          <label class="field">
            Sync Strava and WHOOP every (minutes)
            <input type="number" min="5" bind:value={s.sync_minutes} />
          </label>
          <label class="field">
            History to fetch (days)
            <input type="number" min="1" bind:value={s.backfill_days} />
          </label>
          <label class="field row-field">
            <input type="checkbox" bind:checked={s.hae_summarize} />
            Health Auto Export "Summarize Data" is on (must match the app's setting)
          </label>
          <label class="field">
            Health Auto Export port
            <input type="number" min="1024" max="65535" bind:value={s.hae_port} />
          </label>
          <label class="field">
            OAuth callback port
            <input type="number" min="1024" max="65535" bind:value={s.oauth_port} />
          </label>
        </div>
        <p class="small muted">Port changes apply after restarting Baseline.</p>
      </div>

      <div class="row">
        <button class="btn primary" type="submit" disabled={saving}>Save</button>
        {#if saved}<span class="muted small" role="status">{saved}</span>{/if}
        {#if error}<span class="error" role="alert">{error}</span>{/if}
      </div>
    </form>

    {#if info}
      <div class="card small muted">
        <div>Baseline {info.version}</div>
        <div>Data: <code>{info.data_dir}</code></div>
        <div>Logs: <code>{info.log_dir}</code></div>
      </div>
    {/if}
  {/if}
</section>

<style>
  .fields {
    grid-template-columns: repeat(auto-fit, minmax(240px, 1fr));
  }
  .row-field {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--text);
  }
</style>
