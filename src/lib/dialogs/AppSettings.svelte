<script lang="ts">
  import { untrack } from "svelte";
  import { FolderOpen, RefreshCw, Trash2, Download } from "@lucide/svelte";
  import { open as openDialog } from "@tauri-apps/plugin-dialog";
  import { openPath } from "@tauri-apps/plugin-opener";
  import { check, type Update } from "@tauri-apps/plugin-updater";
  import { relaunch } from "@tauri-apps/plugin-process";
  import { app } from "../state.svelte";
  import { api } from "../api";
  import type { AppSettings, JavaRuntime } from "../types";
  import Dialog from "../ui/Dialog.svelte";
  import Button from "../ui/Button.svelte";
  import IconButton from "../ui/IconButton.svelte";
  import Input from "../ui/Input.svelte";
  import Segmented from "../ui/Segmented.svelte";
  import Switch from "../ui/Switch.svelte";
  import Select from "../ui/Select.svelte";
  import Row from "../ui/Row.svelte";
  import Progress from "../ui/Progress.svelte";
  import { confirm } from "../ui/confirm.svelte";
  import { memory } from "../format";

  let open = $state(true);
  let page = $state<"general" | "java" | "about">("general");
  let s = $state<AppSettings>({ ...app.settings! });
  let runtimes = $state<JavaRuntime[]>([]);
  let scanning = $state(false);
  let downloadMajor = $state("21");
  let update = $state<Update | null>(null);
  let checking = $state(false);
  let checked = $state(false);
  let installing = $state(false);
  let installProgress = $state<number | null>(null);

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

  async function checkUpdates() {
    checking = true;
    try {
      update = await check();
      checked = true;
    } catch (e) {
      app.toast("error", "Could not check for updates", e instanceof Error ? e.message : String(e));
    } finally {
      checking = false;
    }
  }

  async function installUpdate() {
    if (!update) return;
    if (Object.values(app.runtimes).some((r) => r.status === "running" || r.status === "starting")) {
      const c = await confirm({ title: "Stop servers and update?", body: "Running servers are stopped before Knife restarts.", confirm: "Update" });
      if (!c.ok) return;
    }
    installing = true;
    let total = 0;
    let done = 0;
    try {
      await update.download((ev) => {
        if (ev.event === "Started") total = ev.data.contentLength ?? 0;
        else if (ev.event === "Progress") {
          done += ev.data.chunkLength;
          installProgress = total ? done / total : null;
        }
      });
      installProgress = null;
      // Servers are stopped gracefully before the installer replaces Knife.
      await api.stopAll();
      await update.install();
      await relaunch();
    } catch (e) {
      app.fail(e);
      installing = false;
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
    <Row label="Show snapshots and pre-releases">
      <Switch bind:checked={s.showSnapshots} label="Show snapshots" />
    </Row>
    {#if !app.info?.portable}
      <Row label="Check for Knife updates on launch">
        <Switch bind:checked={s.checkForUpdates} label="Check for updates" />
      </Row>
    {/if}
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
    <Row label="Knife {app.info?.version}" help={app.info?.portable ? "Portable edition. Update by replacing this folder's files; the data folder is kept." : "Open-source Minecraft server manager"}>
      <div class="flex items-center gap-2">
        {#if app.info?.portable}
          <span></span>
        {:else if update}
          <Button variant="primary" loading={installing} onclick={installUpdate}>Install {update.version} and restart</Button>
        {:else}
          <Button loading={checking} onclick={checkUpdates}>{checked ? "Up to date" : "Check for updates"}</Button>
        {/if}
      </div>
    </Row>
    {#if installing}<div class="py-2"><Progress value={installProgress} /></div>{/if}
    {#if update?.body}<div class="selectable rounded border border-line bg-surface-2 p-3 text-[12px] whitespace-pre-wrap text-fg-2">{update.body}</div>{/if}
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
