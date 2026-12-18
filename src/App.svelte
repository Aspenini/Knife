<script lang="ts">
  import { onMount } from "svelte";
  import { Plus, FolderInput, Package } from "@lucide/svelte";
  import { app } from "./lib/state.svelte";
  import { api, errorText } from "./lib/api";
  import TitleBar from "./lib/components/TitleBar.svelte";
  import Sidebar from "./lib/components/Sidebar.svelte";
  import ServerHeader from "./lib/components/ServerHeader.svelte";
  import Toasts from "./lib/components/Toasts.svelte";
  import ConfirmHost from "./lib/ui/ConfirmHost.svelte";
  import Button from "./lib/ui/Button.svelte";
  import Spinner from "./lib/ui/Spinner.svelte";
  import Console from "./lib/views/Console.svelte";
  import Settings from "./lib/views/Settings.svelte";
  import Players from "./lib/views/Players.svelte";
  import Content from "./lib/views/Content.svelte";
  import Files from "./lib/views/Files.svelte";
  import Network from "./lib/views/Network.svelte";
  import Worlds from "./lib/views/Worlds.svelte";
  import Backups from "./lib/views/Backups.svelte";
  import CreateServer from "./lib/dialogs/CreateServer.svelte";
  import ImportServer from "./lib/dialogs/ImportServer.svelte";
  import AppSettings from "./lib/dialogs/AppSettings.svelte";
  import Eula from "./lib/dialogs/Eula.svelte";
  import Quit from "./lib/dialogs/Quit.svelte";

  let failed = $state<string | null>(null);

  onMount(() => {
    app
      .init()
      .then(() => {
        if (app.settings?.checkForUpdates && !import.meta.env.DEV) {
          api
            .checkForUpdate()
            .then((u) => u && app.toast("info", `Knife ${u.version} is available`, "Download it from Settings → About."))
            .catch(() => {});
        }
      })
      .catch((e) => (failed = errorText(e)));
  });

  const server = $derived(app.selected);
  const info = $derived(server ? app.kindInfo(server.kind) : undefined);
</script>

<div class="flex h-full flex-col bg-bg text-fg">
  <TitleBar />
  {#if failed}
    <div class="flex flex-1 flex-col items-center justify-center gap-2 p-8 text-center">
      <div class="text-[13px] font-medium">Knife could not start</div>
      <div class="selectable max-w-[520px] text-[12.5px] text-fg-3">{failed}</div>
    </div>
  {:else if !app.ready}
    <div class="flex flex-1 items-center justify-center text-fg-3"><Spinner class="size-4" /></div>
  {:else}
    <div class="flex min-h-0 flex-1">
      <Sidebar />
      <main class="flex min-w-0 flex-1 flex-col bg-surface">
        {#if server}
          {#key server.id}
            <ServerHeader {server} />
            <div class="anim-fade min-h-0 flex-1">
              {#if app.view === "console"}
                <Console {server} />
              {:else if app.view === "settings"}
                <Settings {server} />
              {:else if app.view === "players"}
                <Players {server} />
              {:else if app.view === "content" && info?.content}
                <Content {server} />
              {:else if app.view === "worlds" && info?.worlds}
                <Worlds {server} />
              {:else if app.view === "backups"}
                <Backups {server} />
              {:else if app.view === "files"}
                <Files {server} />
              {:else if app.view === "network" && info?.proxy}
                <Network {server} />
              {:else}
                <Console {server} />
              {/if}
            </div>
          {/key}
        {:else}
          <div class="flex flex-1 flex-col items-center justify-center gap-5">
            <svg viewBox="0 0 1024 1024" class="size-10 opacity-90" aria-hidden="true">
              <path d="M300 724 L708 236 C742 198 790 214 772 262 L452 772 Z" fill="currentColor" class="text-fg" />
              <path d="M300 724 L452 772 L392 838 L238 790 Z" fill="var(--accent)" />
            </svg>
            <div class="text-center">
              <div class="text-[14px] font-medium">No servers yet</div>
              <div class="mt-1 text-[12.5px] text-fg-3">Create a server or bring in one you already have.</div>
            </div>
            <div class="flex gap-2">
              <Button variant="primary" onclick={() => ((app.createMode = "server"), (app.dialog = "create"))}><Plus /> New server</Button>
              <Button onclick={() => ((app.createMode = "modpack"), (app.dialog = "create"))}><Package /> Import modpack</Button>
              <Button onclick={() => (app.dialog = "import")}><FolderInput /> Import</Button>
            </div>
          </div>
        {/if}
      </main>
    </div>

    {#if app.dialog === "create"}<CreateServer />{/if}
    {#if app.dialog === "import"}<ImportServer />{/if}
    {#if app.dialog === "appSettings"}<AppSettings />{/if}
    {#if app.dialog === "quit"}<Quit />{/if}
    {#if app.eulaFor}<Eula id={app.eulaFor} />{/if}
  {/if}
  <Toasts />
  <ConfirmHost />
</div>
