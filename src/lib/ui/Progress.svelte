<script lang="ts">
  let { value = null, class: cls = "" }: { value?: number | null; class?: string } = $props();
</script>

<div class="relative h-[3px] w-full overflow-hidden rounded-full bg-surface-3 {cls}">
  {#if value == null}
    <div class="absolute inset-y-0 w-2/5 rounded-full bg-accent" style="animation: indeterminate 1.1s ease-in-out infinite"></div>
  {:else}
    <div class="h-full rounded-full bg-accent transition-[width] duration-200" style="width: {Math.round(value * 100)}%"></div>
  {/if}
</div>
