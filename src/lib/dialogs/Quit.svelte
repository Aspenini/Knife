<script lang="ts">
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { app } from "../state.svelte";
  import { api } from "../api";
  import Dialog from "../ui/Dialog.svelte";
  import Button from "../ui/Button.svelte";
  import Progress from "../ui/Progress.svelte";

  let open = $state(true);
  let stopping = $state(false);
  const running = $derived(
    app.servers.filter((s) => {
      const st = app.runtimes[s.id]?.status;
      return st === "running" || st === "starting" || st === "stopping";
    }),
  );

  async function quit() {
    stopping = true;
    try {
      await api.quit();
    } catch (e) {
      app.fail(e);
      stopping = false;
    }
  }

  async function minimize() {
    close();
    await getCurrentWindow().minimize();
  }

  function close() {
    open = false;
    app.dialog = null;
  }
</script>

<Dialog bind:open title={stopping ? "Stopping servers" : "Quit Knife?"} width="w-[420px]" dismissable={!stopping} onclose={() => (app.dialog = null)}>
  {#if stopping}
    <p class="mb-3 text-[12.5px] text-fg-2">Saving worlds and stopping {running.length} server{running.length === 1 ? "" : "s"}. Knife closes when they are done.</p>
    <Progress />
  {:else}
    <p class="text-[12.5px] leading-relaxed text-fg-2">
      {running.map((s) => s.name).join(", ")}
      {running.length === 1 ? "is" : "are"} still running. Quitting stops {running.length === 1 ? "it" : "them"} safely first.
    </p>
  {/if}
  {#snippet footer()}
    {#if !stopping}
      <Button variant="ghost" onclick={close}>Cancel</Button>
      <Button onclick={minimize}>Minimize</Button>
      <Button variant="danger" onclick={quit}>Stop servers and quit</Button>
    {/if}
  {/snippet}
</Dialog>
