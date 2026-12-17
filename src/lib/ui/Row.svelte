<script lang="ts">
  import type { Snippet } from "svelte";
  let {
    label,
    help = null,
    children,
    stacked = false,
  }: { label: string; help?: string | null; children: Snippet; stacked?: boolean } = $props();
</script>

<div class="flex gap-6 border-b border-line py-3 last:border-b-0 {stacked ? 'flex-col gap-2' : 'items-center justify-between'}">
  <div class="min-w-0">
    <div class="text-[12.5px] text-fg">{label}</div>
    {#if help}<div class="mt-0.5 text-[11.5px] leading-snug text-fg-3">{help}</div>{/if}
  </div>
  <div class="flex shrink-0 items-center gap-2 {stacked ? 'w-full' : 'w-[260px] justify-end'}">
    {@render children()}
  </div>
</div>
