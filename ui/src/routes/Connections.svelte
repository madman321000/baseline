<script lang="ts">
  import {
    cancelConnect,
    connect,
    connections,
    disconnect,
    errText,
    getSettings,
    haeInfo,
    rotateHae,
    saveSettings,
    setClientSecret,
    syncNow,
  } from "../lib/api";
  import type { Connection } from "../lib/bindings/Connection";
  import type { HaeInfo } from "../lib/bindings/HaeInfo";
  import type { Provider } from "../lib/bindings/Provider";
  import * as f from "../lib/format";
  import Loading from "../components/Loading.svelte";
  import RepCountCard from "../components/RepCountCard.svelte";

  let { tick }: { tick: number } = $props();

  let conns = $state<Connection[] | null>(null);
  let hae = $state<HaeInfo | null>(null);
  let error = $state("");
  let msg = $state<Record<string, string>>({});
  let connecting = $state<Record<string, boolean>>({});
  let ids = $state<Record<string, string>>({});
  let secrets = $state<Record<string, string>>({});
  let showToken = $state(false);

  $effect(() => {
    void tick;
    load();
  });

  async function load() {
    try {
      const [c, h] = await Promise.all([connections(), haeInfo()]);
      conns = c;
      hae = h;
      for (const x of c) ids[x.provider] ??= x.client_id;
      error = "";
    } catch (e) {
      error = errText(e);
    }
  }

  const portal: Record<Provider, [string, string]> = {
    strava: ["https://www.strava.com/settings/api", "strava.com/settings/api"],
    whoop: ["https://developer-dashboard.whoop.com", "developer-dashboard.whoop.com"],
  };

  async function saveCredentials(p: Provider) {
    msg[p] = "";
    try {
      const s = await getSettings();
      const id = (ids[p] ?? "").trim();
      await saveSettings(
        p === "strava" ? { ...s, strava_client_id: id } : { ...s, whoop_client_id: id },
      );
      const secret = (secrets[p] ?? "").trim();
      if (secret) await setClientSecret(p, secret);
      secrets[p] = "";
      msg[p] = "Saved.";
      await load();
    } catch (e) {
      msg[p] = errText(e);
    }
  }

  async function doConnect(p: Provider) {
    msg[p] = "Finish signing in in your browser…";
    connecting[p] = true;
    try {
      await connect(p);
      msg[p] = "Connected. First sync started.";
    } catch (e) {
      msg[p] = errText(e);
    } finally {
      connecting[p] = false;
      await load();
    }
  }

  async function doCancel(p: Provider) {
    await cancelConnect(p).catch(() => {});
  }

  async function doDisconnect(p: Provider) {
    if (
      !confirm(
        "Disconnect? Stored data stays; syncing stops and the tokens are removed from the Keychain.",
      )
    )
      return;
    try {
      await disconnect(p);
      msg[p] = "Disconnected.";
    } catch (e) {
      msg[p] = errText(e);
    }
    await load();
  }

  function connState(c: Connection): [string, string] {
    const s = c.status;
    if (!c.connected) return ["", "Not connected"];
    if (s.needs_reconnect) return ["critical", "Reconnect needed"];
    if (s.syncing) return ["good", "Syncing…"];
    if (s.paused_until && new Date(s.paused_until) > new Date())
      return ["warning", `Rate limited until ${f.when(s.paused_until)}`];
    if (s.last_error) return ["serious", "Last sync failed"];
    return ["good", "Connected"];
  }

  async function rotate() {
    if (
      !confirm(
        "Make a new token? Health Auto Export must be updated with it, or its pushes will be refused.",
      )
    )
      return;
    try {
      hae = await rotateHae();
      showToken = true;
    } catch (e) {
      error = errText(e);
    }
  }

  const copy = (text: string) => navigator.clipboard?.writeText(text);
</script>

<section class="page">
  <div class="page-head">
    <h1>Connections</h1>
    <button class="btn" onclick={() => syncNow().catch((e) => (error = errText(e)))}>
      Sync now
    </button>
  </div>

  {#if !conns || !hae}
    <Loading {error} />
  {:else}
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    <div class="grid two">
      {#each conns as c (c.provider)}
        {@const [cls, text] = connState(c)}
        <div class="card">
          <div class="page-head">
            <h2>{c.name}</h2>
            <span class="status {cls}">{text}</span>
          </div>
          {#if c.connected}
            <p class="small muted">
              Last sync {f.when(c.status.last_success)}{c.status.last_count
                ? ` · ${c.status.last_count} records`
                : ""}
            </p>
            {#if c.status.last_error}<p class="error small">{c.status.last_error}</p>{/if}
          {/if}

          <details open={!c.connected || !c.has_client_secret}>
            <summary class="small">API application</summary>
            <div class="grid creds">
              <p class="small muted">
                Create your own API application at
                <a href={portal[c.provider][0]} target="_blank" rel="noreferrer">
                  {portal[c.provider][1]}
                </a>
                and set its redirect URI to
                <code>{c.redirect_uri}</code>
                <button class="link" onclick={() => copy(c.redirect_uri)}>copy</button>. The client
                secret is stored in the macOS Keychain.
              </p>
              <label class="field">
                Client ID
                <input bind:value={ids[c.provider]} autocomplete="off" spellcheck="false" />
              </label>
              <label class="field">
                Client secret {c.has_client_secret ? "(saved — enter a new one to replace it)" : ""}
                <input type="password" bind:value={secrets[c.provider]} autocomplete="off" />
              </label>
              <div class="row">
                <button class="btn" onclick={() => saveCredentials(c.provider)}>Save</button>
              </div>
            </div>
          </details>

          <div class="row">
            {#if connecting[c.provider]}
              <button class="btn" onclick={() => doCancel(c.provider)}>Cancel</button>
            {:else if !c.connected || c.status.needs_reconnect}
              <button
                class="btn primary"
                disabled={!c.client_id || !c.has_client_secret}
                onclick={() => doConnect(c.provider)}
              >
                {c.connected ? "Reconnect" : "Connect"}
              </button>
            {/if}
            {#if c.connected}
              <button class="btn danger" onclick={() => doDisconnect(c.provider)}>
                Disconnect
              </button>
            {/if}
          </div>
          {#if msg[c.provider]}<p class="small muted" role="status">{msg[c.provider]}</p>{/if}
        </div>
      {/each}
    </div>

    <RepCountCard {tick} />

    <div class="card">
      <div class="page-head">
        <h2>Apple Health (Health Auto Export)</h2>
        <span class="status {hae.listening ? 'good' : 'critical'}">
          {hae.listening ? "Listening" : "Not listening (port in use?)"}
        </span>
      </div>
      <p class="small muted">
        In Health Auto Export on your iPhone, add a REST API automation for Health Metrics and
        another for Workouts. Use Export Version 2, JSON, and these values. Your iPhone and Mac must
        be on the same network.
      </p>
      <table class="kv">
        <tbody>
          <tr>
            <td>URL</td>
            <td>
              <code>{hae.url}</code>
              <button class="link" onclick={() => copy(hae!.url)}>copy</button>
            </td>
          </tr>
          <tr>
            <td>Header</td>
            <td><code>X-Baseline-Token</code></td>
          </tr>
          <tr>
            <td>Token</td>
            <td>
              <code>{showToken ? hae.token : "•".repeat(16)}</code>
              <button class="link" onclick={() => (showToken = !showToken)}>
                {showToken ? "hide" : "show"}
              </button>
              <button class="link" onclick={() => copy(hae!.token)}>copy</button>
              <button class="link" onclick={rotate}>new token</button>
            </td>
          </tr>
          <tr>
            <td>Last push</td>
            <td>
              {#if hae.last_ingest}
                {f.when(hae.last_ingest.received_at)} · {hae.last_ingest.status} · {hae.last_ingest
                  .metrics} metrics,
                {hae.last_ingest.workouts} workouts
                {#if hae.last_ingest.detail}<div class="small muted">
                    {hae.last_ingest.detail}
                  </div>{/if}
              {:else}
                none yet
              {/if}
            </td>
          </tr>
          <tr>
            <td>Source apps</td>
            <td>
              {#if hae.source_apps.length === 0}
                <span class="muted">none yet</span>
              {:else}
                {#each hae.source_apps as app (app)}<span class="badge">{app}</span>
                {/each}
              {/if}
              {#if hae.source_apps.length > 0 && !hae.source_apps.some((a) => a
                    .toLowerCase()
                    .includes("macrofactor"))}
                <div class="small muted">
                  No MacroFactor data seen yet: allow MacroFactor to write nutrition to Apple
                  Health.
                </div>
              {/if}
            </td>
          </tr>
        </tbody>
      </table>
    </div>
  {/if}
</section>

<style>
  details summary {
    cursor: pointer;
    color: var(--muted);
  }
  .creds {
    margin-top: 10px;
    gap: 10px;
  }
  .link {
    background: none;
    border: 0;
    color: var(--accent);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
    padding: 0 4px;
  }
  .kv td {
    text-align: left;
    white-space: normal;
    vertical-align: top;
  }
  .kv td:first-child {
    color: var(--muted);
    width: 120px;
  }
</style>
