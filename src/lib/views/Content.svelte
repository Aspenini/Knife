<script lang="ts">
  import { untrack } from "svelte";
  import { Search, Download, Trash2, RefreshCw, FilePlus, ExternalLink, CircleAlert, Package, ArrowUpCircle, Layers } from "@lucide/svelte";
  import { open as openDialog } from "@tauri-apps/plugin-dialog";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { app } from "../state.svelte";
  import { api } from "../api";
  import type { ContentVersion, InstallPlan, InstalledItem, ProjectHit, Provider, SearchSort, ServerConfig, UpdateInfo } from "../types";
  import Segmented from "../ui/Segmented.svelte";
  import Input from "../ui/Input.svelte";
  import Button from "../ui/Button.svelte";
  import IconButton from "../ui/IconButton.svelte";
  import Switch from "../ui/Switch.svelte";
  import Select from "../ui/Select.svelte";
  import Dialog from "../ui/Dialog.svelte";
  import Spinner from "../ui/Spinner.svelte";
  import { confirm } from "../ui/confirm.svelte";
  import ApplyModpack from "../dialogs/ApplyModpack.svelte";
  import { bytes, compact, relative } from "../format";

  let { server }: { server: ServerConfig } = $props();

  const info = $derived(app.kindInfo(server.kind));
  const noun = $derived(info?.content === "mods" ? "mod" : "plugin");
  const Noun = $derived(info?.content === "mods" ? "Mods" : "Plugins");
  // Pumpkin's plugins aren't listed anywhere Knife can search: they're added from files.
  const fileOnly = $derived(server.kind === "pumpkin");

  let tab = $state<"installed" | "browse">("installed");
  let installed = $state<InstalledItem[]>([]);
  let loadingInstalled = $state(false);
  let updates = $state<Record<string, UpdateInfo>>({});
  let checking = $state(false);
  let providers = $state<Provider[]>(["modrinth"]);
  let provider = $state<Provider>("modrinth");
  let query = $state("");
  let sort = $state<SearchSort>("relevance");
  let hits = $state<ProjectHit[]>([]);
  let total = $state(0);
  let searching = $state(false);
  let searchSeq = 0;

  // Project detail
  let project = $state<ProjectHit | null>(null);
  let versions = $state<ContentVersion[]>([]);
  let versionId = $state("");
  let loadingVersions = $state(false);
  let plan = $state<InstallPlan | null>(null);
  let planning = $state(false);
  let detailOpen = $state(false);
  let applyOpen = $state(false);

  async function loadInstalled() {
    loadingInstalled = true;
    try {
      installed = await api.installedContent(server.id);
    } catch (e) {
      app.fail(e);
    } finally {
      loadingInstalled = false;
    }
  }

  $effect(() => {
    void server.id;
    updates = {};
    hits = [];
    loadInstalled();
    api.contentProviders(server.id).then((p) => {
      providers = p;
      if (p.length && !p.includes(provider)) provider = p[0];
    });
  });

  // Refresh after install tasks for this server finish.
  const finishedTasks = $derived(
    Object.values(app.tasks).filter((t) => t.serverId === server.id && t.state === "completed").length,
  );
  $effect(() => {
    if (finishedTasks) untrack(loadInstalled);
  });

  async function runSearch(reset = true) {
    const seq = ++searchSeq;
    searching = true;
    try {
      const page = await api.searchContent(server.id, provider, query, sort, reset ? 0 : hits.length);
      if (seq !== searchSeq) return;
      hits = reset ? page.hits : [...hits, ...page.hits];
      total = page.total;
    } catch (e) {
      if (seq === searchSeq) app.fail(e);
    } finally {
      if (seq === searchSeq) searching = false;
    }
  }

  let debounce: ReturnType<typeof setTimeout>;
  $effect(() => {
    if (tab !== "browse") return;
    void query;
    void sort;
    void provider;
    void server.id;
    clearTimeout(debounce);
    debounce = setTimeout(() => runSearch(true), 280);
  });

  async function openProject(h: ProjectHit) {
    project = h;
    detailOpen = true;
    versions = [];
    plan = null;
    loadingVersions = true;
    try {
      versions = await api.contentVersions(server.id, h.provider, h.provider === "hangar" ? h.slug : h.id);
      versionId = (versions.find((v) => v.channel === "release") ?? versions[0])?.id ?? "";
    } catch (e) {
      app.fail(e);
    } finally {
      loadingVersions = false;
    }
  }

  async function prepareInstall() {
    const v = versions.find((x) => x.id === versionId);
    if (!v || !project) return;
    planning = true;
    try {
      plan = await api.planContentInstall(server.id, v, project.title, project.iconUrl);
    } catch (e) {
      app.fail(e);
    } finally {
      planning = false;
    }
  }

  async function executePlan() {
    if (!plan) return;
    try {
      const taskId = await api.executeContentPlan(plan.id);
      detailOpen = false;
      plan = null;
      const t = await app.waitTask(taskId);
      if (t.state === "completed") {
        await loadInstalled();
        const rt = app.runtimes[server.id];
        app.toast("success", rt?.status === "running" ? `Installed. Restart the server to load the new ${noun}.` : "Installed");
      }
    } catch (e) {
      app.fail(e);
    }
  }

  async function checkUpdates() {
    checking = true;
    try {
      const list = await api.checkContentUpdates(server.id);
      updates = Object.fromEntries(list.map((u) => [u.key, u]));
      await loadInstalled();
      if (!list.length) app.toast("info", `All ${Noun.toLowerCase()} are up to date`);
    } catch (e) {
      app.fail(e);
    } finally {
      checking = false;
    }
  }

  async function update(u: UpdateInfo) {
    try {
      plan = await api.planContentUpdate(server.id, u);
      project = null;
      detailOpen = true;
    } catch (e) {
      app.fail(e);
    }
  }

  async function toggle(item: InstalledItem, enabled: boolean) {
    try {
      await api.setContentEnabled(server.id, item.key, enabled);
      await loadInstalled();
    } catch (e) {
      app.fail(e);
      await loadInstalled();
    }
  }

  async function remove(item: InstalledItem) {
    const r = await confirm({ title: `Remove ${title(item)}?`, body: "The file is moved to the trash. Its configuration folder is kept.", confirm: "Remove", danger: true });
    if (!r.ok) return;
    try {
      await api.removeContent(server.id, item.key);
      delete updates[item.key];
      await loadInstalled();
    } catch (e) {
      app.fail(e);
    }
  }

  async function addFile() {
    const filters = fileOnly
      ? [{ name: "Pumpkin plugins", extensions: ["wasm", "dll", "so", "dylib"] }]
      : [{ name: "Java archives", extensions: ["jar"] }];
    const files = await openDialog({ multiple: true, filters });
    if (!files) return;
    try {
      await api.addLocalContent(server.id, Array.isArray(files) ? files : [files]);
      await loadInstalled();
    } catch (e) {
      app.fail(e);
    }
  }

  function title(i: InstalledItem) {
    return i.source?.title ?? i.meta.name ?? i.key.replace(/\.(jar|wasm|dll|so|dylib)$/i, "");
  }

  const formats: Record<string, string> = { wasm: "WebAssembly", windows: "Windows library", linux: "Linux library", macos: "macOS library" };

  const versionItems = $derived(
    versions.map((v) => ({ value: v.id, label: `${v.versionNumber}`, hint: v.channel !== "release" ? v.channel : relative(v.published) })),
  );
  const isInstalled = (h: ProjectHit) => installed.some((i) => i.source?.projectId === (h.provider === "hangar" ? h.slug : h.id));
  const updateCount = $derived(Object.keys(updates).length);
</script>

<div class="flex h-full min-h-0 flex-col">
  <div class="flex h-12 shrink-0 items-center gap-3 border-b border-line px-5">
    {#if fileOnly}
      <span class="text-[12.5px] font-medium">Installed{installed.length ? ` (${installed.length})` : ""}</span>
    {:else}
      <Segmented
        bind:value={tab}
        items={[
          { value: "installed", label: `Installed${installed.length ? ` (${installed.length})` : ""}` },
          { value: "browse", label: "Browse" },
        ]}
      />
    {/if}
    <div class="ml-auto flex items-center gap-2">
      {#if tab === "installed"}
        {#if info?.content === "mods"}
          <Button size="sm" variant="ghost" onclick={() => (applyOpen = true)} title="Add or change mods to match a Modrinth modpack"><Layers /> Apply modpack</Button>
        {/if}
        <Button size="sm" variant="ghost" onclick={addFile}><FilePlus /> Add file</Button>
        {#if !fileOnly}
          <Button size="sm" loading={checking} onclick={checkUpdates} disabled={!installed.length}>
            {#if !checking}<RefreshCw />{/if} Check for updates
          </Button>
        {/if}
      {:else}
        {#if providers.length > 1}
          <Segmented size="sm" bind:value={provider} items={providers.map((p) => ({ value: p, label: p === "modrinth" ? "Modrinth" : "Hangar" }))} />
        {/if}
      {/if}
    </div>
  </div>

  {#if tab === "installed"}
    <div class="min-h-0 flex-1 overflow-y-auto">
      {#if fileOnly}
        <div class="border-b border-line px-5 py-2.5 text-[11.5px] leading-relaxed text-fg-3">
          Pumpkin loads <span class="text-fg-2">.wasm</span> plugins on any system, and native ones built for this one. Get them from the plugin's author, built for
          this Pumpkin version ({server.version}); a mismatched native plugin can crash the server. Changes apply after a restart, and the Console shows why a
          plugin didn't load or what permissions it asks for.
        </div>
      {/if}
      {#if installed.length === 0 && !loadingInstalled}
        <div class="flex h-full flex-col items-center justify-center gap-3 text-[12.5px] text-fg-3">
          <Package class="size-6 opacity-60" />
          No {Noun.toLowerCase()} installed
          {#if fileOnly}
            <Button variant="primary" onclick={addFile}><FilePlus /> Add plugin file</Button>
          {:else}
            <Button variant="primary" onclick={() => (tab = "browse")}><Search /> Browse {Noun.toLowerCase()}</Button>
          {/if}
        </div>
      {/if}
      {#each installed as item (item.key)}
        {@const u = updates[item.key]}
        <div class="group flex h-14 items-center gap-3 border-b border-line px-5 hover:bg-surface-2 {item.enabled ? '' : 'opacity-60'}">
          {#if item.source?.iconUrl}
            <img src={item.source.iconUrl} alt="" class="size-8 shrink-0 rounded bg-surface-3 object-cover" loading="lazy" />
          {:else}
            <span class="inline-flex size-8 shrink-0 items-center justify-center rounded bg-surface-3 text-fg-3"><Package class="size-4" /></span>
          {/if}
          <div class="min-w-0 flex-1">
            <div class="flex items-center gap-2">
              <span class="truncate text-[12.5px] font-medium">{title(item)}</span>
              {#if item.source}<span class="text-[10.5px] text-fg-3">{item.source.provider === "modrinth" ? "Modrinth" : "Hangar"}</span>{/if}
              {#if fileOnly && item.meta.platform}<span class="text-[10.5px] text-fg-3">{formats[item.meta.platform] ?? item.meta.platform}</span>{/if}
            </div>
            <div class="truncate text-[11.5px] text-fg-3">
              {item.meta.version ?? item.source?.versionNumber ?? ""}{item.meta.authors.length ? ` · ${item.meta.authors.slice(0, 3).join(", ")}` : ""} · {item.key} · {bytes(item.size)}
            </div>
          </div>
          {#if u}
            <Button size="sm" variant="primary" onclick={() => update(u)}><ArrowUpCircle /> Update to {u.latest.versionNumber}</Button>
          {/if}
          <Switch checked={item.enabled} label="Enabled" onchange={(v) => toggle(item, v)} />
          <IconButton label="Remove" onclick={() => remove(item)} class="opacity-60 group-hover:opacity-100"><Trash2 /></IconButton>
        </div>
      {/each}
      {#if updateCount}
        <div class="px-5 py-3 text-[11.5px] text-fg-3">{updateCount} update{updateCount > 1 ? "s" : ""} available</div>
      {/if}
    </div>
  {:else}
    <div class="flex shrink-0 items-center gap-2 border-b border-line px-5 py-2.5">
      <div class="relative flex-1">
        <Search class="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-fg-3" />
        <Input bind:value={query} placeholder="Search {provider === 'modrinth' ? 'Modrinth' : 'Hangar'} for {Noun.toLowerCase()} compatible with {info?.name} {server.version === 'latest' ? '' : server.version}" class="pl-8" />
      </div>
      <div class="w-[150px]">
        <Select
          bind:value={sort}
          items={[
            { value: "relevance", label: "Relevance" },
            { value: "downloads", label: "Downloads" },
            { value: "updated", label: "Recently updated" },
          ]}
        />
      </div>
    </div>
    <div class="min-h-0 flex-1 overflow-y-auto">
      {#each hits as h (h.provider + h.id)}
        <button onclick={() => openProject(h)} class="flex w-full items-center gap-3 border-b border-line px-5 py-3 text-left hover:bg-surface-2">
          {#if h.iconUrl}
            <img src={h.iconUrl} alt="" class="size-10 shrink-0 rounded bg-surface-3 object-cover" loading="lazy" />
          {:else}
            <span class="inline-flex size-10 shrink-0 items-center justify-center rounded bg-surface-3 text-fg-3"><Package class="size-4" /></span>
          {/if}
          <div class="min-w-0 flex-1">
            <div class="flex items-baseline gap-2">
              <span class="truncate text-[12.5px] font-medium">{h.title}</span>
              <span class="shrink-0 text-[11px] text-fg-3">by {h.author}</span>
            </div>
            <div class="line-clamp-1 text-[12px] text-fg-2">{h.description}</div>
          </div>
          <div class="shrink-0 text-right text-[11px] text-fg-3 tabular-nums">
            <div>{compact(h.downloads)} downloads</div>
            <div>{relative(h.updated)}</div>
          </div>
          {#if isInstalled(h)}<span class="shrink-0 rounded-sm border border-ok/30 px-1.5 text-[10.5px] text-ok">Installed</span>{/if}
        </button>
      {/each}
      {#if searching}
        <div class="flex justify-center py-6 text-fg-3"><Spinner class="size-4" /></div>
      {:else if hits.length === 0}
        <div class="py-16 text-center text-[12.5px] text-fg-3">No compatible {Noun.toLowerCase()} found</div>
      {:else if hits.length < total}
        <div class="flex justify-center py-4"><Button size="sm" onclick={() => runSearch(false)}>Load more</Button></div>
      {/if}
    </div>
  {/if}
</div>

<Dialog bind:open={detailOpen} title={plan ? "Review installation" : (project?.title ?? "")} width="w-[560px]" onclose={() => (plan = null)}>
  {#if plan}
    <div class="space-y-1.5">
      {#each plan.items as item (item.version.id)}
        <div class="flex items-center gap-3 rounded border border-line bg-surface-2 px-3 py-2">
          {#if item.iconUrl}<img src={item.iconUrl} alt="" class="size-7 rounded object-cover" />{:else}<Package class="size-4 text-fg-3" />{/if}
          <div class="min-w-0 flex-1">
            <div class="truncate text-[12.5px] font-medium">{item.title} <span class="font-normal text-fg-3">{item.version.versionNumber}</span></div>
            <div class="truncate text-[11px] text-fg-3">
              {item.requested ? (item.replaces ? `Replaces ${item.replaces}` : "Selected") : "Required dependency"} · {item.version.file.filename}{item.version.file.size ? ` · ${bytes(item.version.file.size)}` : ""}
            </div>
          </div>
          {#if item.version.file.checksum}<span class="text-[10.5px] text-fg-3" title="Verified with {item.version.file.checksum.algorithm}">verified</span>{/if}
        </div>
      {/each}
    </div>
    {#each plan.problems as p (p)}
      <div class="mt-3 flex gap-2 rounded border border-err/30 bg-err/[0.07] px-3 py-2 text-[12px] text-fg-2">
        <CircleAlert class="mt-px size-3.5 shrink-0 text-err" />{p}
      </div>
    {/each}
    {#each plan.notes as n (n)}
      <div class="mt-2 text-[12px] text-fg-3">{n}</div>
    {/each}
  {:else if project}
    <div class="flex gap-3">
      {#if project.iconUrl}<img src={project.iconUrl} alt="" class="size-14 rounded bg-surface-3 object-cover" />{/if}
      <div class="min-w-0 flex-1">
        <p class="selectable text-[12.5px] leading-relaxed text-fg-2">{project.description}</p>
        <button class="mt-1 inline-flex items-center gap-1 text-[12px] text-accent hover:underline" onclick={() => openUrl(project!.url)}>
          View on {project.provider === "modrinth" ? "Modrinth" : "Hangar"} <ExternalLink class="size-3" />
        </button>
      </div>
    </div>
    <div class="mt-4">
      <div class="mb-1.5 text-[12px] text-fg-3">Version</div>
      {#if loadingVersions}
        <div class="flex items-center gap-2 text-[12px] text-fg-3"><Spinner /> Finding compatible versions</div>
      {:else if versions.length === 0}
        <div class="rounded border border-line bg-surface-2 px-3 py-3 text-[12px] text-fg-2">
          No version of this {noun} supports {info?.name} {server.version}. Knife will not install incompatible content.
        </div>
      {:else}
        <Select bind:value={versionId} items={versionItems} />
      {/if}
    </div>
  {/if}
  {#snippet footer()}
    <Button variant="ghost" onclick={() => (detailOpen = false)}>Cancel</Button>
    {#if plan}
      <Button variant="primary" disabled={plan.problems.length > 0} onclick={executePlan}>
        <Download /> Install {plan.items.length > 1 ? `${plan.items.length} files` : ""}
      </Button>
    {:else}
      <Button variant="primary" loading={planning} disabled={!versionId || loadingVersions} onclick={prepareInstall}>
        <Download /> Install
      </Button>
    {/if}
  {/snippet}
</Dialog>

<ApplyModpack bind:open={applyOpen} {server} onapplied={() => {
  updates = {};
  loadInstalled();
}} />
