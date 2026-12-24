<script lang="ts">
  import {
    errText,
    getSettings,
    importRepcountCsv,
    repcountStatus,
    saveSettings,
    syncNow,
  } from "../lib/api";
  import type { RepCountCounts } from "../lib/bindings/RepCountCounts";
  import type { RepCountStatus } from "../lib/bindings/RepCountStatus";
  import * as f from "../lib/format";

  let { tick }: { tick: number } = $props();

  let status = $state<RepCountStatus | null>(null);
  let folder = $state("");
  let error = $state("");
  let msg = $state("");

  $effect(() => {
    void tick;
    load();
  });

  async function load() {
    try {
      status = await repcountStatus();
      folder = status.folder;
    } catch (e) {
      error = errText(e);
    }
  }

  const summary = (c: RepCountCounts) => `${c.new} new · ${c.existing} existing · ${c.bad} bad`;

  async function pick(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    if (!file) return;
    error = "";
    try {
      const counts = await importRepcountCsv(file.name, await file.text());
      msg = `${file.name}: ${summary(counts)}`;
      await load();
    } catch (err) {
      error = errText(err);
    } finally {
      input.value = "";
    }
  }

  async function saveFolder() {
    error = "";
    try {
      const s = await getSettings();
      await saveSettings({ ...s, repcount_folder: folder });
      await syncNow().catch(() => {});
      msg = folder.trim() ? "Folder saved. Scanning…" : "Folder cleared.";
      await load();
    } catch (err) {
      error = errText(err);
    }
  }
</script>

<div class="card">
  <div class="page-head">
    <h2>RepCount</h2>
  </div>
  {#if status?.last_import}
    <p class="small muted">
      Last import {f.when(status.last_import.at)} · {summary(status.last_import.counts)}
    </p>
  {:else if status}
    <p class="small muted">No import yet.</p>
  {/if}
  {#if error || status?.error}
    <p class="error small" role="alert">{error || status?.error}</p>
  {/if}

  <div class="row">
    <label class="btn">
      Import CSV
      <input type="file" accept=".csv,text/csv" onchange={pick} hidden />
    </label>
  </div>
  <label class="field">
    Watched folder
    <input
      bind:value={folder}
      placeholder="~/Library/Mobile Documents/com~apple~CloudDocs/RepCount"
    />
  </label>
  <p class="small muted">
    New or changed .csv files in this folder are imported at startup and on each sync.
  </p>
  <div class="row">
    <button class="btn" onclick={saveFolder}>Save folder</button>
  </div>
  {#if msg}<p class="small muted" role="status">{msg}</p>{/if}
</div>
