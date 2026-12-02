<script lang="ts">
  import { appVersion } from "./lib/api";

  let version = $state("");
  appVersion()
    .then((v) => (version = v))
    .catch(() => (version = "?"));
</script>

<main>
  <h1>hello</h1>
  <p>Baseline {version}</p>
</main>

<style>
  main {
    display: grid;
    place-items: center;
    min-height: 100vh;
  }
  h1 {
    color: var(--accent);
    font-weight: 600;
    letter-spacing: -0.02em;
  }
</style>
