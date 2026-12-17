<script lang="ts">
  import { X, CircleAlert, CircleCheck, Info } from "@lucide/svelte";
  import { app } from "../state.svelte";
</script>

<div class="pointer-events-none fixed right-4 bottom-4 z-[60] flex w-[360px] flex-col gap-2">
  {#each app.toasts as t (t.id)}
    <div class="anim-up pointer-events-auto flex gap-2.5 rounded-md border border-line-strong bg-surface p-3 shadow-[var(--shadow)]">
      {#if t.kind === "error"}<CircleAlert class="mt-px size-4 shrink-0 text-err" />
      {:else if t.kind === "success"}<CircleCheck class="mt-px size-4 shrink-0 text-ok" />
      {:else}<Info class="mt-px size-4 shrink-0 text-accent" />{/if}
      <div class="selectable min-w-0 flex-1 text-[12.5px] leading-snug">
        <div class="break-words whitespace-pre-line">{t.text}</div>
        {#if t.hint}<div class="mt-1 text-[12px] text-fg-3">{t.hint}</div>{/if}
      </div>
      <button class="h-fit text-fg-3 hover:text-fg" aria-label="Close" onclick={() => app.closeToast(t.id)}><X class="size-3.5" /></button>
    </div>
  {/each}
</div>
