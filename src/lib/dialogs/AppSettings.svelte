<script lang="ts">
  import { untrack } from "svelte";
  import { FolderOpen, RefreshCw, Trash2, Download } from "@lucide/svelte";
  import { open as openDialog } from "@tauri-apps/plugin-dialog";
  import { openPath, openUrl } from "@tauri-apps/plugin-opener";
  import { app } from "../state.svelte";
  import { api } from "../api";
  import type { AppSettings, JavaRuntime, KnifeRelease } from "../types";
  import Dialog from "../ui/Dialog.svelte";
  import Button from "../ui/Button.svelte";
  import IconButton from "../ui/IconButton.svelte";
  import Input from "../ui/Input.svelte";
  import Segmented from "../ui/Segmented.svelte";
  import Switch from "../ui/Switch.svelte";
  import Select from "../ui/Select.svelte";
  import Row from "../ui/Row.svelte";
  import { confirm } from "../ui/confirm.svelte";
  import { memory } from "../format";

  let open = $state(true);
  let page = $state<"general" | "java" | "about">("general");
  let s = $state<AppSettings>({ ...app.settings! });
  let runtimes = $state<JavaRuntime[]>([]);
  let scanning = $state(false);
  let downloadMajor = $state("21");
  let update = $state<KnifeRelease | null>(null);
  let checking = $state(false);
  let checked = $state(false);

  const totalMb = $derived(Math.floor((app.info?.totalMemory ?? 8 * 1024 ** 3) / 1024 / 1024));
  const maxMb = $derived(Math.max(1024, Math.floor((totalMb * 0.85) / 512) * 512));

  // Persist each change as it is made.
  let first = true;
  $effect(() => {
    const next = JSON.stringify(s);
    if (first) {
      first = false;
      return;
    }
    untrack(() => {
      if (next !== JSON.stringify(app.settings)) app.saveSettings(JSON.parse(next)).catch((e) => app.fail(e));
    });
  });

  async function scan(refresh: boolean) {
    scanning = true;
    try {
      runtimes = await api.javaRuntimes(refresh);
    } catch (e) {
      app.fail(e);
    } finally {
      scanning = false;
    }
  }

  $effect(() => {
    if (page === "java") untrack(() => scan(false));
  });

  async function downloadJava() {
    try {
      const task = await api.downloadJava(Number(downloadMajor));
      const t = await app.waitTask(task);
      if (t.state === "completed") await scan(true);
    } catch (e) {
      app.fail(e);
    }
  }

  async function removeJava(r: JavaRuntime) {
    const c = await confirm({ title: `Remove Java ${r.major}?`, body: "Servers that need it will download it again when they start.", confirm: "Remove", danger: true });
    if (!c.ok) return;
    try {
      await api.removeJava(r.path);
      await scan(true);
    } catch (e) {
      app.fail(e);
    }
  }

  async function chooseServersDir() {
    const dir = await openDialog({ directory: true, defaultPath: s.serversDir });
    if (dir && !Array.isArray(dir)) s.serversDir = dir;
  }

  async function chooseBackupsDir() {
    const dir = await openDialog({ directory: true, defaultPath: s.backupsDir || undefined });
    if (dir && !Array.isArray(dir)) s.backupsDir = dir;
  }

  async function checkUpdates() {
    checking = true;
    try {
      update = await api.checkForUpdate();
      checked = true;
    } catch (e) {
      app.toast("error", "Could not check for updates", e instanceof Error ? e.message : String(e));
    } finally {
      checking = false;
    }
  }

  function close() {
    open = false;
    app.dialog = null;
  }
</script>

<Dialog bind:open title="Settings" width="w-[640px]" onclose={() => (app.dialog = null)}>
  <div class="mb-3">
    <Segmented
      bind:value={page}
      items={[
        { value: "general", label: "General" },
        { value: "java", label: "Java" },
        { value: "about", label: "About" },
      ]}
    />
  </div>

  {#if page === "general"}
    <Row label="Theme">
      <Segmented
        bind:value={s.theme}
        items={[
          { value: "system", label: "System" },
          { value: "dark", label: "Dark" },
          { value: "light", label: "Light" },
        ]}
      />
    </Row>
    <Row label="Servers folder" help="Where new servers are created. Existing servers stay where they are." stacked>
      <div class="flex gap-2">
        <Input value={s.serversDir} readonly class="font-mono text-[11.5px]" />
        <Button onclick={chooseServersDir}>Change</Button>
      </div>
    </Row>
    <Row label="Backups folder" help="Where backups are stored. Backups already taken are not moved." stacked>
      <div class="flex gap-2">
        <Input value={s.backupsDir || "Inside the Knife data folder"} readonly class="font-mono text-[11.5px]" />
        {#if s.backupsDir}<Button variant="ghost" onclick={() => (s.backupsDir = "")}>Reset</Button>{/if}
        <Button onclick={chooseBackupsDir}>Change</Button>
      </div>
    </Row>
    <Row label="Default memory for new servers">
      <div class="flex w-[260px] items-center gap-3">
        <input type="range" min="512" max={maxMb} step="512" bind:value={s.defaultMemoryMb} class="flex-1 accent-[var(--accent)]" />
        <span class="w-14 text-right text-[12px] tabular-nums">{memory(s.defaultMemoryMb)}</span>
      </div>
    </Row>
    <Row label="Graceful stop timeout" help="How long to wait for a server to save and stop before it is forced to close.">
      <div class="flex items-center gap-2">
        <Input type="number" min="10" max="600" bind:value={s.stopTimeoutSecs} class="w-[80px]" />
        <span class="text-[12px] text-fg-3">seconds</span>
      </div>
    </Row>
    <Row label="Console history" help="Lines kept per server in the console.">
      <Input type="number" min="500" max="100000" step="500" bind:value={s.consoleHistory} class="w-[100px]" />
    </Row>
    <Row label="Close button minimizes to tray" help="Closing the window keeps Knife and your servers running in the tray. Quit from the tray icon's menu.">
      <Switch bind:checked={s.closeToTray} label="Close button minimizes to tray" />
    </Row>
    <Row label="Show your public address" help="Next to each server's address, show the one players outside your network use (after port forwarding). Knife asks a public IP service (ipify) for it.">
      <Switch bind:checked={s.publicAddress} label="Show your public address" />
    </Row>
    <Row label="Show snapshots and pre-releases">
      <Switch bind:checked={s.showSnapshots} label="Show snapshots" />
    </Row>
    <Row label="Check for new Knife versions on launch" help="Asks GitHub for the latest release. Knife never downloads or installs updates by itself.">
      <Switch bind:checked={s.checkForUpdates} label="Check for new versions" />
    </Row>
  {:else if page === "java"}
    <Row label="Download Java automatically" help="Knife installs a compatible Eclipse Temurin runtime when a server needs one.">
      <Switch bind:checked={s.autoDownloadJava} label="Download Java automatically" />
    </Row>
    <div class="mt-3 mb-1.5 flex items-center justify-between">
      <span class="text-[12px] text-fg-3">Installed runtimes</span>
      <IconButton size="sm" label="Scan again" onclick={() => scan(true)} disabled={scanning}><RefreshCw class={scanning ? "animate-spin" : ""} /></IconButton>
    </div>
    <div class="overflow-hidden rounded border border-line">
      {#each runtimes as r (r.path)}
        <div class="flex items-center gap-3 border-b border-line px-3 py-2 last:border-b-0">
          <span class="w-14 shrink-0 text-[12.5px] font-medium">Java {r.major}</span>
          <div class="min-w-0 flex-1">
            <div class="truncate text-[12px]">{r.version}{r.vendor ? ` · ${r.vendor}` : ""}{r.managed ? " · Managed by Knife" : ""}</div>
            <div class="selectable truncate font-mono text-[11px] text-fg-3">{r.path}</div>
          </div>
          {#if r.managed}
            <IconButton size="sm" label="Remove" onclick={() => removeJava(r)}><Trash2 /></IconButton>
          {/if}
        </div>
      {:else}
        <div class="px-3 py-5 text-center text-[12px] text-fg-3">{scanning ? "Scanning" : "No Java installations found"}</div>
      {/each}
    </div>
    <div class="mt-3 flex items-center gap-2">
      <div class="w-[140px]">
        <Select
          bind:value={downloadMajor}
          items={["8", "11", "17", "21", "25"].map((v) => ({ value: v, label: `Java ${v}` }))}
        />
      </div>
      <Button onclick={downloadJava}><Download /> Download Temurin</Button>
    </div>
  {:else}
    <Row
      label="Knife {app.info?.version}"
      help={update
        ? app.info?.portable
          ? `Knife ${update.version} is available. Download the new portable zip and copy its files over this folder; the data folder is kept.`
          : `Knife ${update.version} is available. Download the installer and run it; your servers and settings are kept.`
        : "Open-source Minecraft server manager"}
    >
      <div class="flex items-center gap-2">
        {#if update}
          <Button variant="primary" onclick={() => openUrl(update!.url)}><Download /> Download {update.version}</Button>
        {:else}
          <Button loading={checking} onclick={checkUpdates}>{checked ? "Up to date" : "Check for updates"}</Button>
        {/if}
      </div>
    </Row>
    {#if update?.notes}<div class="selectable rounded border border-line bg-surface-2 p-3 text-[12px] whitespace-pre-wrap text-fg-2">{update.notes}</div>{/if}
    <Row label="Data folder" help={app.info?.dataDir}>
      <IconButton label="Open" onclick={() => openPath(app.info!.dataDir)}><FolderOpen /></IconButton>
    </Row>
    <Row label="Logs" help={app.info?.logDir}>
      <IconButton label="Open" onclick={() => openPath(app.info!.logDir)}><FolderOpen /></IconButton>
    </Row>
  {/if}

  {#snippet footer()}
    <Button onclick={close}>Done</Button>
  {/snippet}
</Dialog>
