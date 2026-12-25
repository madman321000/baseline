<script lang="ts">
  import { onDestroy } from "svelte";
  import { getSettings, inTauri, onChanged, syncNow } from "./lib/api";
  import type { Settings } from "./lib/bindings/Settings";
  import type { Units } from "./lib/bindings/Units";
  import Activities from "./routes/Activities.svelte";
  import Connections from "./routes/Connections.svelte";
  import Fuel from "./routes/Fuel.svelte";
  import Recovery from "./routes/Recovery.svelte";
  import Running from "./routes/Running.svelte";
  import SettingsPage from "./routes/Settings.svelte";
  import Strength from "./routes/Strength.svelte";
  import Today from "./routes/Today.svelte";
  import TrainingLoad from "./routes/TrainingLoad.svelte";
  import Weight from "./routes/Weight.svelte";

  const screens = [
    ["day", "Day"],
    ["load", "Training load"],
    ["running", "Running"],
    ["strength", "Strength"],
    ["recovery", "Recovery"],
    ["fuel", "Fuel"],
    ["weight", "Weight"],
    ["activities", "Activities"],
    ["connections", "Connections"],
    ["settings", "Settings"],
  ] as const;
  type Screen = (typeof screens)[number][0];

  const initial = (location.hash.slice(1) as Screen) || "day";
  let screen: Screen = $state(screens.some(([k]) => k === initial) ? initial : "day");
  let units: Units = $state("metric");
  /** Bumped when the backend reports new data; screens refetch on change. */
  let tick = $state(0);
  let statusTick = $state(0);

  getSettings()
    .then((s) => (units = s.units))
    .catch(() => {});

  // Coalesce bursts of change events (a sync writes many records) into one refetch, remembering which
  // kinds arrived: a "data" event followed by "status" must still refetch the data.
  let timer: ReturnType<typeof setTimeout> | undefined;
  let unlisten: (() => void) | undefined;
  let gotData = false;
  let gotStatus = false;
  onChanged((what) => {
    if (what === "data") gotData = true;
    else gotStatus = true;
    clearTimeout(timer);
    timer = setTimeout(() => {
      if (gotData) tick++;
      if (gotStatus) statusTick++;
      gotData = gotStatus = false;
    }, 400);
  }).then((u) => (unlisten = u));
  onDestroy(() => {
    clearTimeout(timer);
    unlisten?.();
  });

  function go(s: Screen) {
    screen = s;
    history.replaceState(null, "", `#${s}`);
  }

  const onsaved = (s: Settings) => {
    units = s.units;
    tick++;
  };
</script>

<div class="shell">
  <nav aria-label="Screens">
    <div class="brand">Baseline</div>
    {#each screens as [key, name] (key)}
      <button
        class:on={screen === key}
        aria-current={screen === key ? "page" : undefined}
        onclick={() => go(key)}
      >
        {name}
      </button>
    {/each}
    <div class="spacer"></div>
    <button class="sync" onclick={() => syncNow().catch(() => {})}>Sync now</button>
    {#if !inTauri()}<div class="demo">Demo data (not running in the app)</div>{/if}
  </nav>
  <main>
    {#if screen === "day"}
      <Today {units} {tick} />
    {:else if screen === "load"}
      <TrainingLoad {tick} />
    {:else if screen === "running"}
      <Running {units} {tick} />
    {:else if screen === "strength"}
      <Strength {tick} />
    {:else if screen === "recovery"}
      <Recovery {tick} />
    {:else if screen === "fuel"}
      <Fuel {units} {tick} />
    {:else if screen === "weight"}
      <Weight {units} {tick} {onsaved} />
    {:else if screen === "activities"}
      <Activities {units} {tick} />
    {:else if screen === "connections"}
      <Connections tick={tick + statusTick} />
    {:else}
      <SettingsPage {onsaved} />
    {/if}
  </main>
</div>

<style>
  .shell {
    display: grid;
    grid-template-columns: 200px 1fr;
    height: 100vh;
    overflow: hidden;
  }
  nav {
    height: 100vh;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 20px 12px;
    border-right: 1px solid var(--border);
    background: var(--panel);
  }
  .brand {
    font-weight: 700;
    letter-spacing: -0.02em;
    color: var(--accent);
    padding: 0 10px 16px;
    font-size: 17px;
  }
  nav button {
    text-align: left;
    background: transparent;
    border: 0;
    color: var(--muted);
    padding: 7px 10px;
    border-radius: 8px;
    font: inherit;
    cursor: pointer;
  }
  nav button:hover {
    color: var(--text);
  }
  nav button.on {
    background: var(--panel-2);
    color: var(--text);
  }
  nav button:focus-visible {
    outline: 2px solid var(--accent);
  }
  .spacer {
    flex: 1;
  }
  .sync {
    border: 1px solid var(--border) !important;
    text-align: center !important;
  }
  .demo {
    font-size: 11px;
    color: var(--muted);
    padding: 8px 10px 0;
  }
  main {
    min-width: 0;
    overflow-y: auto;
  }
</style>
