<script lang="ts">
  // Range picker shown above a screen's charts.
  let {
    value = $bindable(),
    options,
    label = "Range",
  }: { value: number; options: [number, string][]; label?: string } = $props();
</script>

<div class="seg" role="group" aria-label={label}>
  {#each options as [n, text] (n)}
    <button class:on={value === n} aria-pressed={value === n} onclick={() => (value = n)}>
      {text}
    </button>
  {/each}
</div>
