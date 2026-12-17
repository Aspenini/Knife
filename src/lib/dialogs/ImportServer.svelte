<script lang="ts">
  import { FolderOpen, TriangleAlert } from "@lucide/svelte";
  import { open as openDialog } from "@tauri-apps/plugin-dialog";
  import { app } from "../state.svelte";
  import { api } from "../api";
  import type { Detected, ForkEntry, ServerKind } from "../types";
  import Dialog from "../ui/Dialog.svelte";
  import Button from "../ui/Button.svelte";
  import Input from "../ui/Input.svelte";
  import Select from "../ui/Select.svelte";
  import Segmented from "../ui/Segmented.svelte";
  import Switch from "../ui/Switch.svelte";
  import Spinner from "../ui/Spinner.svelte";
  import KindIcon from "../components/KindIcon.svelte";

  let open = $state(true);
  let mode = $state<"folder" | "fork">("folder");

  // Folder import
  let detected = $state<Detected | null>(null);
  let detecting = $state(false);
  let name = $state("");
  let kind = $state<ServerKind>("vanilla");
  let version = $state("");
  let installSoftware = $state(false);
  let importing = $state(false);
  let error = $state<string | null>(null);

  // Fork import
  let fork = $state<{ dataDir: string | null; entries: ForkEntry[]; fork2Detected: boolean } | null>(null);
  let loadingFork = $state(false);
  let chosen = $state<Set<string>>(new Set());

  const alreadyImported = (path: string) =>
    app.servers.some((s) => s.path.replace(/[\\/]+$/, "").toLowerCase() === path.replace(/[\\/]+$/, "").toLowerCase());

  async function pick() {
    const dir = await openDialog({ directory: true, title: "Select a server folder" });
    if (!dir || Array.isArray(dir)) return;
    detecting = true;
    error = null;
    try {
      const d = await api.detectDirectory(dir);
      detected = d;
      name = d.name;
      kind = d.kind ?? "vanilla";
      version = d.version ?? "";
      installSoftware = !d.launch;
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      detecting = false;
    }
  }

  async function importFolder() {
    if (!detected) return;
    importing = true;
    error = null;
    try {
      const [id, task] = await api.importServer({
        path: detected.path,
        name: name.trim(),
        kind,
        version: version.trim() || "latest",
        build: detected.build,
        launch: detected.launch,
        installSoftware: installSoftware || !detected.launch,
        memoryMb: null,
      });
      close();
      if (task) await app.waitTask(task);
      app.select(id);
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
      importing = false;
    }
  }

  $effect(() => {
    if (mode !== "fork" || fork || loadingFork) return;
    loadingFork = true;
    api
      .forkInstallation()
      .then((f) => {
        fork = f;
        chosen = new Set(f.entries.filter((e) => e.exists && !e.isNetwork && e.kind && !alreadyImported(e.path)).map((e) => e.name));
      })
      .catch((e) => app.fail(e))
      .finally(() => (loadingFork = false));
  });

  async function importFork() {
    importing = true;
    try {
      const ids = await api.importFork([...chosen]);
      app.toast("success", `Imported ${ids.length} server${ids.length === 1 ? "" : "s"} from Fork`);
      if (ids[0]) app.select(ids[0]);
      close();
    } catch (e) {
      app.fail(e);
      importing = false;
    }
  }

  function toggle(n: string) {
    const next = new Set(chosen);
    if (next.has(n)) next.delete(n);
    else next.add(n);
    chosen = next;
  }

  function close() {
    open = false;
    app.dialog = null;
  }
</script>

<Dialog bind:open title="Import servers" width="w-[580px]" onclose={() => (app.dialog = null)}>
  <div class="mb-4">
    <Segmented
      bind:value={mode}
      items={[
        { value: "folder", label: "Server folder" },
        { value: "fork", label: "From Fork" },
      ]}
    />
  </div>

  {#if mode === "folder"}
    {#if !detected}
      <button
        onclick={pick}
        class="flex h-32 w-full flex-col items-center justify-center gap-2 rounded border border-dashed border-line-strong text-[12.5px] text-fg-2 hover:border-accent hover:text-fg"
      >
        {#if detecting}<Spinner class="size-4" />{:else}<FolderOpen class="size-5 text-fg-3" />{/if}
        Choose a folder containing a Minecraft server
        <span class="text-[11.5px] text-fg-3">Files stay where they are. Knife only adds what it needs to run the server.</span>
      </button>
    {:else}
      <div class="mb-4 flex items-center gap-2 rounded border border-line bg-surface-2 px-3 py-2">
        <span class="selectable min-w-0 flex-1 truncate font-mono text-[11.5px] text-fg-2">{detected.path}</span>
        <Button size="sm" variant="ghost" onclick={pick}>Change</Button>
      </div>
      {#if !detected.looksLikeServer}
        <div class="mb-3 flex gap-2 text-[12px] text-warn">
          <TriangleAlert class="mt-px size-3.5 shrink-0" /> This folder does not look like a Minecraft server. Check the type and version before importing.
        </div>
      {/if}
      {#if alreadyImported(detected.path)}
        <div class="mb-3 text-[12px] text-err">This folder is already registered in Knife.</div>
      {/if}
      <div class="grid grid-cols-2 gap-x-4 gap-y-3">
        <label class="col-span-2 block">
          <span class="mb-1 block text-[12px] text-fg-3">Name</span>
          <Input bind:value={name} />
        </label>
        <div>
          <span class="mb-1 block text-[12px] text-fg-3">Type</span>
          <Select bind:value={kind} items={app.kinds.map((k) => ({ value: k.kind, label: k.name }))} />
        </div>
        <label class="block">
          <span class="mb-1 block text-[12px] text-fg-3">Minecraft version</span>
          <Input bind:value={version} placeholder="e.g. 1.21.4" invalid={!version.trim() && kind !== "bungeecord"} />
        </label>
      </div>
      <div class="mt-3 flex items-center justify-between rounded border border-line bg-surface-2 px-3 py-2.5 text-[12.5px]">
        <div>
          <div>{detected.launch ? `Launches ${detected.launch.file}` : "No server jar found"}</div>
          <div class="text-[11.5px] text-fg-3">
            {detected.launch ? "Download fresh server software instead" : "Knife will download the server software for this version"}
          </div>
        </div>
        <Switch bind:checked={installSoftware} disabled={!detected.launch} label="Download server software" />
      </div>
    {/if}
    {#if error}<div class="mt-3 text-[12px] text-err">{error}</div>{/if}
  {:else if loadingFork}
    <div class="flex justify-center py-10 text-fg-3"><Spinner class="size-4" /></div>
  {:else if fork}
    {#if !fork.dataDir || (!fork.entries.length && !fork.fork2Detected)}
      <div class="py-8 text-center text-[12.5px] text-fg-3">No Fork installation was found on this computer.</div>
    {:else}
      {#if fork.fork2Detected}
        <div class="mb-3 text-[12px] text-fg-3">
          A newer Fork version was detected. Its server list cannot be read; import those servers with "Server folder" instead.
        </div>
      {/if}
      <div class="max-h-[340px] overflow-y-auto rounded border border-line">
        {#each fork.entries as e (e.name)}
          {@const disabled = !e.exists || e.isNetwork || !e.kind || alreadyImported(e.path)}
          <label class="flex items-center gap-3 border-b border-line px-3 py-2 last:border-b-0 {disabled ? 'opacity-50' : 'cursor-pointer hover:bg-surface-2'}">
            <input type="checkbox" checked={chosen.has(e.name)} {disabled} onchange={() => toggle(e.name)} class="accent-[var(--accent)]" />
            {#if e.kind}<KindIcon kind={e.kind} class="size-6" />{/if}
            <div class="min-w-0 flex-1">
              <div class="truncate text-[12.5px]">{e.name}</div>
              <div class="truncate text-[11px] text-fg-3">
                {#if !e.exists}Folder missing: {e.path}
                {:else if e.isNetwork}Networks are not imported; import the proxy folder instead
                {:else if alreadyImported(e.path)}Already in Knife
                {:else}{app.kindInfo(e.kind ?? "")?.name ?? "Unknown type"} {e.version ?? ""}{e.maxRamMb ? ` · ${e.maxRamMb} MB` : ""}{e.schedule.length ? ` · ${e.schedule.length} scheduled` : ""}
                {/if}
              </div>
            </div>
          </label>
        {/each}
      </div>
      <div class="mt-2 text-[11.5px] text-fg-3">Servers are imported in place. Fork's memory, Java, startup and schedule settings are carried over.</div>
    {/if}
  {/if}

  {#snippet footer()}
    <Button variant="ghost" onclick={close}>Cancel</Button>
    {#if mode === "folder"}
      <Button
        variant="primary"
        disabled={!detected || !name.trim() || (!version.trim() && kind !== "bungeecord") || alreadyImported(detected?.path ?? "")}
        loading={importing}
        onclick={importFolder}>Import</Button
      >
    {:else}
      <Button variant="primary" disabled={!chosen.size} loading={importing} onclick={importFork}>
        Import {chosen.size || ""}
      </Button>
    {/if}
  {/snippet}
</Dialog>
