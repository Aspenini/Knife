<script lang="ts">
  import { onMount } from "svelte";
  import { FileUp, TriangleAlert, X, ExternalLink } from "@lucide/svelte";
  import { open as openDialog } from "@tauri-apps/plugin-dialog";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { app } from "../state.svelte";
  import { api, errorText } from "../api";
  import type { JavaRuntime, ModpackPreview, PackFile, TaskSnapshot } from "../types";
  import Button from "../ui/Button.svelte";
  import Input from "../ui/Input.svelte";
  import Select from "../ui/Select.svelte";
  import Spinner from "../ui/Spinner.svelte";
  import Progress from "../ui/Progress.svelte";
  import KindIcon from "../components/KindIcon.svelte";
  import { bytes, memory } from "../format";

  let {
    ready = $bindable(false),
    busy = $bindable(false),
    onfinished,
  }: { ready?: boolean; busy?: boolean; onfinished: (serverId: string) => void } = $props();

  let pack = $state<ModpackPreview | null>(null);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let dragging = $state(false);

  let name = $state("");
  let port = $state<number | null>(null);
  let memoryMb = $state(4096);
  let javaValue = $state("auto");
  let runtimes = $state<JavaRuntime[]>([]);
  let location = $state(app.settings?.serversDir ?? "");
  let eula = $state(false);
  let excluded = $state<Set<string>>(new Set());
  let filter = $state<"attention" | "all">("attention");

  let taskId = $state<string | null>(null);
  let serverId = $state<string | null>(null);
  const task = $derived<TaskSnapshot | undefined>(taskId ? app.tasks[taskId] : undefined);

  const info = $derived(pack ? app.kindInfo(pack.kind) : undefined);
  const totalMb = $derived(Math.floor((app.info?.totalMemory ?? 8 * 1024 ** 3) / 1024 / 1024));
  const maxMb = $derived(Math.max(1024, Math.floor((totalMb * 0.85) / 512) * 512));
  const nameTaken = $derived(app.servers.some((s) => s.name.toLowerCase() === name.trim().toLowerCase()));
  const compatibleRuntimes = $derived(
    pack
      ? runtimes.filter((r) => r.major >= pack!.javaRequirement.min && (pack!.javaRequirement.max == null || r.major <= pack!.javaRequirement.max))
      : [],
  );
  const chosen = $derived(pack ? pack.files.filter((f) => isOn(f)) : []);
  const downloadBytes = $derived(chosen.filter((f) => !f.bundled).reduce((n, f) => n + f.size, 0));
  const attention = $derived(
    pack ? pack.files.filter((f) => f.server === "unknown" || f.server === "optional" || f.clientOnlyOnModrinth || !f.included) : [],
  );
  const shown = $derived(filter === "attention" ? attention : (pack?.files ?? []));

  $effect(() => {
    ready = !!pack && !!name.trim() && !nameTaken && eula && !!location && !taskId;
  });
  $effect(() => {
    busy = !!task && task.state === "running";
  });

  // Finish when the background task completes.
  $effect(() => {
    if (!task || !serverId) return;
    if (task.state === "completed") onfinished(serverId);
  });

  function isOn(f: PackFile) {
    if (f.problem || f.server === "unsupported") return false;
    return !excluded.has(f.path);
  }

  function toggle(f: PackFile) {
    const next = new Set(excluded);
    if (next.has(f.path)) next.delete(f.path);
    else next.add(f.path);
    excluded = next;
  }

  async function load(path: string) {
    loading = true;
    error = null;
    pack = null;
    try {
      const p = await api.inspectModpack(path);
      pack = p;
      name = uniqueName(p.name);
      // Files Knife unticked (e.g. client-only per Modrinth) start excluded but can be re-ticked.
      excluded = new Set(p.files.filter((f) => !f.included && !f.problem && f.server !== "unsupported").map((f) => f.path));
      filter = p.files.some((f) => f.server === "unknown" || f.server === "optional" || f.clientOnlyOnModrinth || !f.included) ? "attention" : "all";
      // Modded servers need more headroom than vanilla.
      const wanted = p.kind === "vanilla" ? (app.settings?.defaultMemoryMb ?? 4096) : Math.max(app.settings?.defaultMemoryMb ?? 4096, 6144);
      memoryMb = Math.min(wanted, maxMb);
      port = await api.suggestPort(p.kind).catch(() => null);
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }

  function uniqueName(base: string) {
    let n = base.trim() || "Modpack";
    let i = 2;
    while (app.servers.some((s) => s.name.toLowerCase() === n.toLowerCase())) n = `${base} (${i++})`;
    return n;
  }

  async function pick() {
    const f = await openDialog({ multiple: false, filters: [{ name: "Modrinth modpack", extensions: ["mrpack"] }] });
    if (f && !Array.isArray(f)) load(f);
  }

  async function chooseLocation() {
    const dir = await openDialog({ directory: true, defaultPath: location || undefined });
    if (dir && !Array.isArray(dir)) location = dir;
  }

  onMount(() => {
    api.javaRuntimes(false).then((r) => (runtimes = r)).catch(() => {});
    const un = getCurrentWebview().onDragDropEvent((e) => {
      if (taskId) return;
      const p = e.payload;
      if (p.type === "enter" || p.type === "over") dragging = true;
      else if (p.type === "leave") dragging = false;
      else if (p.type === "drop") {
        dragging = false;
        const file = p.paths.find((x) => x.toLowerCase().endsWith(".mrpack"));
        if (file) load(file);
        else if (p.paths.length) error = "Drop a Modrinth modpack (.mrpack) file.";
      }
    });
    return () => {
      un.then((f) => f());
    };
  });

  /** Start installing. Called by the dialog's footer. */
  export async function install() {
    if (!pack || !ready) return;
    error = null;
    const java = javaValue === "auto" ? null : { mode: "custom" as const, path: javaValue };
    try {
      const [sid, tid] = await api.createFromModpack({
        path: pack.path,
        name: name.trim(),
        memoryMb,
        port,
        acceptEula: eula,
        java,
        location: location === app.settings?.serversDir ? null : location,
        excluded: [...excluded],
      });
      serverId = sid;
      taskId = tid;
    } catch (e) {
      error = errorText(e);
    }
  }

  export async function cancel() {
    if (taskId) await api.cancelTask(taskId).catch(() => {});
  }

  function retry() {
    if (taskId) app.dismissTask(taskId);
    taskId = null;
    serverId = null;
  }

  function badge(f: PackFile): { text: string; tone: string } | null {
    if (f.problem) return { text: "Unsafe", tone: "text-err border-err/30" };
    if (f.server === "unsupported") return { text: "Client only", tone: "text-fg-3 border-line" };
    if (f.clientOnlyOnModrinth) return { text: "Client only (Modrinth)", tone: "text-warn border-warn/30" };
    if (f.server === "unknown") return { text: "Unknown", tone: "text-warn border-warn/30" };
    if (f.server === "optional") return { text: "Optional", tone: "text-fg-2 border-line-strong" };
    if (f.bundled) return { text: "Bundled", tone: "text-fg-3 border-line" };
    return null;
  }

  const fileName = (p: string) => p.split("/").pop() ?? p;
  const folderOf = (p: string) => p.split("/").slice(0, -1).join("/");
</script>

{#if taskId && task}
  <!-- Installing -->
  <div class="py-2">
    <div class="mb-3 flex items-center gap-3">
      {#if pack}<KindIcon kind={pack.kind} class="size-8" />{/if}
      <div class="min-w-0">
        <div class="truncate text-[13px] font-medium">{name}</div>
        <div class="truncate text-[12px] text-fg-3">{pack?.name} {pack?.versionId}</div>
      </div>
    </div>
    {#if task.state === "running"}
      <div class="mb-1.5 truncate text-[12px] text-fg-2">{task.stage}</div>
      <Progress value={task.progress} />
      <div class="mt-3 text-[11.5px] text-fg-3">You can close this window; installation continues in the background.</div>
    {:else if task.state === "failed"}
      <div class="flex gap-2 rounded border border-err/30 bg-err/[0.07] px-3 py-2 text-[12px]">
        <TriangleAlert class="mt-px size-3.5 shrink-0 text-err" />
        <div class="selectable min-w-0">
          <div class="text-fg">{task.error?.message}</div>
          {#if task.error?.hint}<div class="mt-0.5 text-fg-3">{task.error.hint}</div>{/if}
          <div class="mt-1 text-fg-3">Nothing was left behind. You can change the settings and try again.</div>
        </div>
      </div>
      <Button class="mt-3" size="sm" onclick={retry}>Back</Button>
    {:else if task.state === "cancelled"}
      <div class="text-[12.5px] text-fg-2">Installation cancelled. Downloaded files were removed.</div>
      <Button class="mt-3" size="sm" onclick={retry}>Back</Button>
    {/if}
  </div>
{:else if !pack}
  <!-- Pick or drop a file -->
  <button
    onclick={pick}
    disabled={loading}
    class="flex h-44 w-full flex-col items-center justify-center gap-2 rounded border border-dashed text-[12.5px] transition-colors duration-100 {dragging
      ? 'border-accent bg-accent-soft text-fg'
      : 'border-line-strong text-fg-2 hover:border-accent hover:text-fg'}"
  >
    {#if loading}
      <Spinner class="size-4" />
      Reading modpack and checking mods on Modrinth
    {:else}
      <FileUp class="size-5 text-fg-3" />
      {dragging ? "Drop to import" : "Choose or drop a Modrinth modpack (.mrpack)"}
      <span class="text-[11.5px] text-fg-3">Knife sets up a dedicated server with the pack's server-side mods and files.</span>
    {/if}
  </button>
  {#if error}<div class="mt-3 text-[12px] text-err">{error}</div>{/if}
{:else}
  <!-- Review -->
  <div class="space-y-4">
    <div class="flex items-start gap-3">
      <KindIcon kind={pack.kind} class="size-9 shrink-0" />
      <div class="min-w-0 flex-1">
        <div class="flex items-baseline gap-2">
          <span class="truncate text-[13.5px] font-medium">{pack.name}</span>
          <span class="shrink-0 text-[12px] text-fg-3">{pack.versionId}</span>
        </div>
        <div class="text-[12px] text-fg-2">
          {info?.name ?? pack.kind}{pack.loader ? ` ${pack.loader}` : ""} · Minecraft {pack.minecraft} · Java {pack.javaRequirement.min}{pack.javaRequirement.max ? `–${pack.javaRequirement.max}` : "+"}
        </div>
        {#if pack.summary}<div class="mt-1 line-clamp-2 text-[12px] text-fg-3">{pack.summary}</div>{/if}
      </div>
      <button class="shrink-0 rounded p-1 text-fg-3 hover:bg-surface-3 hover:text-fg" aria-label="Choose another modpack" title="Choose another modpack" onclick={() => (pack = null)}>
        <X class="size-4" />
      </button>
    </div>

    {#each pack.warnings as w (w)}
      <div class="flex gap-2 rounded border border-warn/30 bg-warn/[0.07] px-3 py-2 text-[12px] text-fg-2">
        <TriangleAlert class="mt-px size-3.5 shrink-0 text-warn" />{w}
      </div>
    {/each}

    <div class="grid grid-cols-2 gap-x-4 gap-y-3">
      <label class="block">
        <span class="mb-1 block text-[12px] text-fg-3">Server name</span>
        <Input bind:value={name} invalid={nameTaken || !name.trim()} />
      </label>
      <label class="block">
        <span class="mb-1 block text-[12px] text-fg-3">Port</span>
        <Input type="number" min="1" max="65535" bind:value={port} />
      </label>
      <div>
        <span class="mb-1 block text-[12px] text-fg-3">Java</span>
        <Select
          bind:value={javaValue}
          items={[
            { value: "auto", label: "Automatic", hint: app.settings?.autoDownloadJava ? "downloads if needed" : "" },
            ...compatibleRuntimes.map((r) => ({ value: r.path, label: `Java ${r.major}`, hint: r.vendor ?? r.version })),
          ]}
        />
      </div>
      <div>
        <div class="mb-1 flex justify-between text-[12px]">
          <span class="text-fg-3">Memory</span>
          <span class="tabular-nums">{memory(memoryMb)}</span>
        </div>
        <input type="range" min="1024" max={maxMb} step="512" bind:value={memoryMb} class="mt-2 w-full accent-[var(--accent)]" />
      </div>
      <div class="col-span-2">
        <span class="mb-1 block text-[12px] text-fg-3">Location</span>
        <div class="flex gap-2">
          <Input value={location} readonly class="font-mono text-[11.5px]" />
          <Button onclick={chooseLocation}>Change</Button>
        </div>
      </div>
    </div>

    <div>
      <div class="mb-1.5 flex items-center justify-between text-[12px]">
        <span class="text-fg-3">
          {chosen.length} of {pack.files.length} files · {bytes(downloadBytes)} to download
        </span>
        <div class="flex gap-1">
          <button class="rounded px-1.5 py-0.5 {filter === 'attention' ? 'bg-surface-3 text-fg' : 'text-fg-3 hover:text-fg'}" onclick={() => (filter = "attention")}>
            Needs review ({attention.length})
          </button>
          <button class="rounded px-1.5 py-0.5 {filter === 'all' ? 'bg-surface-3 text-fg' : 'text-fg-3 hover:text-fg'}" onclick={() => (filter = "all")}>All</button>
        </div>
      </div>
      <div class="max-h-[200px] overflow-y-auto rounded border border-line">
        {#each shown as f (f.path)}
          {@const b = badge(f)}
          {@const locked = !!f.problem || f.server === "unsupported"}
          <label
            class="flex h-8 items-center gap-2.5 border-b border-line px-3 text-[12px] last:border-b-0 {locked ? 'opacity-55' : 'cursor-pointer hover:bg-surface-2'}"
            title={f.problem ?? (f.untrustedHosts.length ? `Downloads from ${f.untrustedHosts.join(", ")}` : f.path)}
          >
            <input type="checkbox" checked={isOn(f)} disabled={locked} onchange={() => toggle(f)} class="accent-[var(--accent)]" />
            <span class="min-w-0 flex-1 truncate">
              {f.title ?? fileName(f.path)}
              <span class="text-fg-3">{f.title ? fileName(f.path) : folderOf(f.path)}</span>
            </span>
            {#if f.untrustedHosts.length}<TriangleAlert class="size-3 shrink-0 text-warn" />{/if}
            {#if b}<span class="shrink-0 rounded-sm border px-1.5 text-[10.5px] {b.tone}">{b.text}</span>{/if}
            <span class="w-14 shrink-0 text-right text-[11px] text-fg-3 tabular-nums">{bytes(f.size)}</span>
          </label>
        {:else}
          <div class="px-3 py-4 text-center text-[12px] text-fg-3">
            {filter === "attention" ? "Every file declares server support" : "This modpack has no files to download"}
          </div>
        {/each}
      </div>
      <div class="mt-1.5 text-[11.5px] text-fg-3">
        Bundled: {pack.overrides.files} file{pack.overrides.files === 1 ? "" : "s"}{pack.overrides.jars ? ` (${pack.overrides.jars} jars)` : ""}{pack.serverOverrides.files
          ? ` · ${pack.serverOverrides.files} server file${pack.serverOverrides.files === 1 ? "" : "s"}`
          : ""}{pack.clientOverrideFiles ? ` · ${pack.clientOverrideFiles} client-only files skipped` : ""}
      </div>
    </div>

    <label class="flex cursor-pointer items-start gap-2.5 rounded border border-line bg-surface-2 p-3 text-[12.5px]">
      <input type="checkbox" bind:checked={eula} class="mt-0.5 accent-[var(--accent)]" />
      <span class="text-fg-2">
        I agree to the
        <button type="button" class="inline-flex items-center gap-0.5 text-accent hover:underline" onclick={() => openUrl("https://aka.ms/MinecraftEULA")}>
          Minecraft End User License Agreement <ExternalLink class="size-3" />
        </button>
      </span>
    </label>
    {#if error}<div class="text-[12px] text-err">{error}</div>{/if}
  </div>
{/if}
