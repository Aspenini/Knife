<script lang="ts">
  import { X, CircleAlert, Check } from "@lucide/svelte";
  import { app } from "../state.svelte";
  import { api } from "../api";
  import Progress from "../ui/Progress.svelte";
  import { bytes } from "../format";

  const tasks = $derived(Object.values(app.tasks).filter((t) => t.title));
</script>

{#if tasks.length}
  <div class="max-h-[40%] shrink-0 space-y-1 overflow-y-auto border-t border-line p-2">
    {#each tasks as t (t.id)}
      <div class="anim-up rounded border border-line bg-surface p-2">
        <div class="flex items-center gap-2">
          {#if t.state === "failed"}<CircleAlert class="size-3.5 shrink-0 text-err" />{/if}
          {#if t.state === "completed"}<Check class="size-3.5 shrink-0 text-ok" />{/if}
          <div class="min-w-0 flex-1 truncate text-[12px] font-medium">{t.title}</div>
          {#if t.state === "running" && t.cancellable}
            <button class="text-fg-3 hover:text-fg" aria-label="Cancel" title="Cancel" onclick={() => api.cancelTask(t.id)}>
              <X class="size-3.5" />
            </button>
          {:else if t.state !== "running"}
            <button class="text-fg-3 hover:text-fg" aria-label="Dismiss" title="Dismiss" onclick={() => app.dismissTask(t.id)}>
              <X class="size-3.5" />
            </button>
          {/if}
        </div>
        {#if t.state === "running"}
          <div class="mt-1 truncate text-[11px] text-fg-3" title={t.stage}>
            {t.stage}{t.bytesTotal ? ` · ${bytes(t.bytesDone)} / ${bytes(t.bytesTotal)}` : ""}
          </div>
          <Progress value={t.progress} class="mt-1.5" />
        {:else if t.state === "failed" && t.error}
          <div class="selectable mt-1 line-clamp-4 text-[11px] whitespace-pre-line text-err/90" title={t.error.message}>{t.error.message}</div>
        {:else if t.state === "cancelled"}
          <div class="mt-1 text-[11px] text-fg-3">Cancelled</div>
        {/if}
      </div>
    {/each}
  </div>
{/if}
