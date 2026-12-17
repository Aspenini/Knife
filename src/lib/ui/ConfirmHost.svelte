<script lang="ts">
  import Dialog from "./Dialog.svelte";
  import Button from "./Button.svelte";
  import { confirmState } from "./confirm.svelte";

  let open = $state(false);
  let option = $state(false);
  $effect(() => {
    open = !!confirmState.current;
    option = confirmState.current?.optionDefault ?? false;
  });

  function finish(ok: boolean) {
    const c = confirmState.current;
    confirmState.current = null;
    c?.resolve({ ok, option });
  }
</script>

{#if confirmState.current}
  {@const c = confirmState.current}
  <Dialog bind:open title={c.title} width="w-[420px]" onclose={() => finish(false)}>
    <p class="text-[12.5px] leading-relaxed text-fg-2">{c.body}</p>
    {#if c.option}
      <label class="mt-3 flex items-center gap-2 text-[12.5px] text-fg-2">
        <input type="checkbox" bind:checked={option} class="accent-[var(--accent)]" />
        {c.option}
      </label>
    {/if}
    {#snippet footer()}
      <Button variant="ghost" onclick={() => finish(false)}>Cancel</Button>
      <Button variant={c.danger ? "danger" : "primary"} onclick={() => finish(true)}>{c.confirm ?? "Confirm"}</Button>
    {/snippet}
  </Dialog>
{/if}
