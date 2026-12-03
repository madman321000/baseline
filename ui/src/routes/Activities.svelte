<script lang="ts">
  import {
    activities,
    errText,
    mergeActivities,
    resetActivity,
    unlinkedRecords,
    unmergeActivity,
  } from "../lib/api";
  import type { ActivityItem } from "../lib/bindings/ActivityItem";
  import type { RawSummary } from "../lib/bindings/RawSummary";
  import type { Units } from "../lib/bindings/Units";
  import * as f from "../lib/format";
  import ActivityRow from "../components/ActivityRow.svelte";
  import Loading from "../components/Loading.svelte";
  import Range from "../components/Range.svelte";

  let { units, tick }: { units: Units; tick: number } = $props();

  let days = $state(30);
  let items = $state<ActivityItem[] | null>(null);
  let held = $state<RawSummary[]>([]);
  let error = $state("");
  let actionError = $state("");
  let busy = $state(false);
  let open = $state<Set<number>>(new Set());
  let selActs = $state<Set<number>>(new Set());
  let selRecs = $state<Set<number>>(new Set());
  let reload = $state(0);

  // Only the latest request may update the screen (a slow, older range must not win).
  let seq = 0;
  $effect(() => {
    void tick;
    const my = ++seq;
    void reload;
    Promise.all([activities(days), unlinkedRecords(days)])
      .then(([a, h]) => {
        if (my !== seq) return;
        items = a;
        held = h;
        error = "";
        selActs = new Set([...selActs].filter((id) => a.some((x) => x.activity.id === id)));
        selRecs = new Set([...selRecs].filter((id) => h.some((x) => x.id === id)));
      })
      .catch((e) => {
        if (my === seq) error = errText(e);
      });
  });

  const toggle = (s: Set<number>, id: number): Set<number> => {
    const n = new Set(s);
    if (n.has(id)) n.delete(id);
    else n.add(id);
    return n;
  };

  const canMerge = $derived(selActs.size + selRecs.size >= 2 && selActs.size >= 1);

  async function run(fn: () => Promise<unknown>) {
    busy = true;
    actionError = "";
    try {
      await fn();
      reload++;
    } catch (e) {
      actionError = errText(e);
    } finally {
      busy = false;
    }
  }

  const merge = () =>
    run(async () => {
      await mergeActivities([...selActs], [...selRecs]);
      selActs = new Set();
      selRecs = new Set();
    });
  const keepSeparate = (id: number) => run(() => mergeActivities([], [id]));
  const split = (id: number) => run(() => unmergeActivity(id));
  const reset = (id: number) => run(() => resetActivity(id));

  function rawLine(r: RawSummary): string {
    const app = r.source_app ? ` (${r.source_app})` : "";
    const parts = [
      `${f.sourceName(r.source)}${app}`,
      r.sport_raw,
      `${f.timeOfDay(r.start_utc)}–${f.timeOfDay(r.end_utc)}`,
      r.distance_m == null ? "" : f.distance(r.distance_m, units, 2),
      r.avg_hr == null ? "" : `${r.avg_hr.toFixed(0)} bpm`,
    ];
    return parts.filter(Boolean).join(" · ");
  }
</script>

<section class="page">
  <div class="page-head">
    <h1>Activities</h1>
    <div class="row">
      <button class="btn primary" disabled={!canMerge || busy} onclick={merge}>
        Merge selected{selActs.size + selRecs.size > 0 ? ` (${selActs.size + selRecs.size})` : ""}
      </button>
      <Range
        bind:value={days}
        options={[
          [7, "7 days"],
          [30, "30 days"],
          [90, "90 days"],
          [365, "1 yr"],
        ]}
      />
    </div>
  </div>
  <p class="muted small">
    Records from Strava, WHOOP and Apple Health of the same session are merged automatically. Select
    activities (and records needing review) to merge them by hand; split an activity to keep its
    records apart. Edited activities are locked: automatic merging leaves them alone until you reset
    them.
  </p>
  {#if actionError}<p class="error" role="alert">{actionError}</p>{/if}

  {#if !items}
    <Loading {error} />
  {:else}
    {#if held.length > 0}
      <div class="card review">
        <h2>Needs review</h2>
        <p class="muted small">
          These records overlap an activity you edited, so they were not merged automatically.
          Select one with that activity and merge, or keep it as its own activity.
        </p>
        {#each held as r (r.id)}
          <div class="held">
            <label class="row">
              <input
                type="checkbox"
                checked={selRecs.has(r.id)}
                onchange={() => (selRecs = toggle(selRecs, r.id))}
              />
              <span><strong>{f.day(r.start_utc.slice(0, 10))}</strong> · {rawLine(r)}</span>
            </label>
            <button class="btn" disabled={busy} onclick={() => keepSeparate(r.id)}>
              Keep separate
            </button>
          </div>
        {/each}
      </div>
    {/if}

    <div class="card">
      {#if items.length === 0}
        <p class="muted">No activities in this range.</p>
      {/if}
      {#each items as it (it.activity.id)}
        {@const a = it.activity}
        <div class="item">
          <input
            type="checkbox"
            aria-label="Select {a.sport_family} on {a.date_local}"
            checked={selActs.has(a.id)}
            onchange={() => (selActs = toggle(selActs, a.id))}
          />
          <div class="grow">
            <ActivityRow activity={a} {units}>
              <button
                class="btn"
                aria-expanded={open.has(a.id)}
                onclick={() => (open = toggle(open, a.id))}
              >
                {it.raws.length} record{it.raws.length === 1 ? "" : "s"}
              </button>
            </ActivityRow>
            {#if open.has(a.id)}
              <div class="raws small">
                {#each it.raws as r (r.id)}<div>{rawLine(r)}</div>{/each}
                <div class="muted">
                  Load from {it.load_method ?? "—"}.
                </div>
                <div class="row">
                  {#if it.raws.length > 1}
                    <button class="btn" disabled={busy} onclick={() => split(a.id)}>
                      Split into records
                    </button>
                  {/if}
                  {#if a.user_locked}
                    <button class="btn" disabled={busy} onclick={() => reset(a.id)}>
                      Reset to automatic
                    </button>
                  {/if}
                </div>
              </div>
            {/if}
          </div>
        </div>
      {/each}
    </div>
  {/if}
</section>

<style>
  .item {
    display: flex;
    gap: 10px;
    align-items: flex-start;
  }
  .item > input {
    margin-top: 14px;
  }
  .grow {
    flex: 1;
    min-width: 0;
  }
  .raws {
    display: grid;
    gap: 4px;
    padding: 4px 0 12px;
    color: var(--muted);
  }
  .review {
    border-color: #4a3f1c;
  }
  .held {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    padding: 6px 0;
    border-bottom: 1px solid var(--border);
  }
  .held:last-child {
    border-bottom: 0;
  }
</style>
