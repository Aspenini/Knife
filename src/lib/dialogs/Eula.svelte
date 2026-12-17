<script lang="ts">
  import { ExternalLink } from "@lucide/svelte";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { app } from "../state.svelte";
  import { api } from "../api";
  import Dialog from "../ui/Dialog.svelte";
  import Button from "../ui/Button.svelte";

  let { id }: { id: string } = $props();
  let open = $state(true);
  let busy = $state(false);
  const server = $derived(app.servers.find((s) => s.id === id));

  async function accept() {
    busy = true;
    try {
      await api.acceptEula(id);
      close();
      await app.start(id);
    } catch (e) {
      app.fail(e);
      busy = false;
    }
  }

  function close() {
    open = false;
    app.eulaFor = null;
  }
</script>

<Dialog bind:open title="Minecraft EULA" width="w-[460px]" onclose={() => (app.eulaFor = null)}>
  <p class="text-[12.5px] leading-relaxed text-fg-2">
    Before {server?.name ?? "this server"} can start, you need to agree to the Minecraft End User License Agreement. Knife records your
    acceptance in the server's <span class="font-mono text-[12px]">eula.txt</span>.
  </p>
  <button class="mt-3 inline-flex items-center gap-1 text-[12.5px] text-accent hover:underline" onclick={() => openUrl("https://aka.ms/MinecraftEULA")}>
    Read the EULA <ExternalLink class="size-3" />
  </button>
  {#snippet footer()}
    <Button variant="ghost" onclick={close}>Cancel</Button>
    <Button variant="primary" loading={busy} onclick={accept}>I agree, start server</Button>
  {/snippet}
</Dialog>
