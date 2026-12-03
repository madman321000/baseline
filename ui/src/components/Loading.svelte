<script lang="ts">
  let { error = "" }: { error?: string } = $props();
</script>

{#if error}
  <p class="error" role="alert">{error}</p>
{:else}
  <p class="muted">Loading…</p>
{/if}
