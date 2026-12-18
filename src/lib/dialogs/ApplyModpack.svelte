<script lang="ts">
  import { FileUp, TriangleAlert, CircleAlert, X, ArrowRight, ChevronRight } from "@lucide/svelte";
  import { open as openDialog } from "@tauri-apps/plugin-dialog";
  import { app } from "../state.svelte";
  import { api, errorText } from "../api";
  import type { ApplyItem, ApplyPreview, ServerConfig, TaskSnapshot } from "../types";
  import Dialog from "../ui/Dialog.svelte";
  import Button from "../ui/Button.svelte";
  import Spinner from "../ui/Spinner.svelte";
  import Progress from "../ui/Progress.svelte";
  import KindIcon from "../components/KindIcon.svelte";
  import { bytes } from "../format";

  let { open = $bindable(false), server, onapplied }: { open?: boolean; server: ServerConfig; onapplied?: () => void } = $props();

  let path = $state<string | null>(null);
  let preview = $state<ApplyPreview | null>(null);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let excluded = $state<Set<string>>(new Set());
  let overrides = $state(false);
  let removeExtra = $state(false);
  let showSame = $state(false);
  let taskId = $state<string | null>(null);
  const task = $derived<TaskSnapshot | undefined>(taskId ? app.tasks[taskId] : undefined);

  const running = $derived(!!app.runtimes[server.id] && app.runtimes[server.id].status !== "stopped" && app.runtimes[server.id].status !== "crashed");
  const replacing = $derived(preview?.items.filter((i) => i.action === "replace") ?? []);
  const adding = $derived(preview?.items.filter((i) => i.action === "add") ?? []);
  const same = $derived(preview?.items.filter((i) => i.action === "unchanged") ?? []);
  const chosen = $derived([...replacing, ...adding].filter(isOn));
  const changes = $derived(chosen.length + (removeExtra ? (preview?.extra.length ?? 0) : 0) + (overrides ? (preview?.configFiles ?? 0) : 0));
  const downloadBytes = $derived(chosen.filter((i) => !i.bundled).reduce((n, i) => n + i.size, 0));

  function reset() {
    path = null;
    preview = null;
    error = null;
    excluded = new Set();
    overrides = false;
    removeExtra = false;
    showSame = false;
    taskId = null;
  }

  function isOn(i: ApplyItem) {
    return !i.problem && !excluded.has(i.path);
  }

  function toggle(i: ApplyItem) {
    const next = new Set(excluded);
    if (next.has(i.path)) next.delete(i.path);
    else next.add(i.path);
    excluded = next;
  }

  async function load(p: string) {
    loading = true;
    error = null;
    preview = null;
    path = p;
    try {
      const v = await api.previewApplyModpack(server.id, p);
      preview = v;
      // Files Knife would not install by default (client-only per Modrinth) start off.
      excluded = new Set(v.items.filter((i) => !i.included && !i.problem && i.action !== "unchanged").map((i) => i.path));
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }

  async function pick() {
    const f = await openDialog({ multiple: false, filters: [{ name: "Modrinth modpack", extensions: ["mrpack"] }] });
    if (f && !Array.isArray(f)) load(f);
  }

  async function apply() {
    if (!preview || !path) return;
    error = null;
    try {
      taskId = await api.applyModpack(server.id, { path, excluded: [...excluded], overrides, removeExtra });
      const t = await app.waitTask(taskId);
      if (t.state === "completed") {
        app.dismissTask(t.id);
        app.toast("success", `${server.name} now matches ${preview.name} ${preview.versionId}`);
        onapplied?.();
        open = false;
        reset();
      }
    } catch (e) {
      error = errorText(e);
      taskId = null;
    }
  }

  function back() {
    if (taskId) app.dismissTask(taskId);
    taskId = null;
  }

  const fileName = (p: string) => p.split("/").pop() ?? p;
  const label = (i: ApplyItem) => i.title ?? fileName(i.path);
</script>

{#snippet row(i: ApplyItem)}
  <label
    class="flex min-h-8 items-center gap-2.5 border-b border-line px-3 py-1 text-[12px] last:border-b-0 {i.problem ? 'opacity-55' : 'cursor-pointer hover:bg-surface-2'}"
    title={i.problem ?? i.path}
  >
    <input type="checkbox" checked={isOn(i)} disabled={!!i.problem} onchange={() => toggle(i)} class="accent-[var(--accent)]" />
    <span class="min-w-0 flex-1 truncate">
      {label(i)}
      {#if i.title}<span class="text-fg-3">{fileName(i.path)}</span>{/if}
    </span>
    {#if i.problem}
      <span class="shrink-0 rounded-sm border border-err/30 px-1.5 text-[10.5px] text-err">Unsafe</span>
    {:else if i.clientOnlyOnModrinth}
      <span class="shrink-0 rounded-sm border border-warn/30 px-1.5 text-[10.5px] text-warn">Client only (Modrinth)</span>
    {/if}
    {#if i.action === "replace"}
      <span class="flex shrink-0 items-center gap-1 text-[11px] text-fg-3 tabular-nums">
        {i.currentVersion ?? "installed"}<ArrowRight class="size-3" /><span class="text-fg-2">{i.packVersion ?? "pack version"}</span>
      </span>
    {:else}
      <span class="shrink-0 text-[11px] text-fg-3 tabular-nums">{i.packVersion ?? ""}</span>
    {/if}
  </label>
{/snippet}

<Dialog
  bind:open
  title="Apply modpack"
  width="w-[620px]"
  dismissable={!(task && task.state === "running")}
  onclose={() => {
    if (!task || task.state !== "running") reset();
  }}
>
  {#if taskId && task}
    <div class="py-2">
      {#if task.state === "running"}
        <div class="mb-1.5 truncate text-[12px] text-fg-2">{task.stage}</div>
        <Progress value={task.progress} />
        <div class="mt-3 text-[11.5px] text-fg-3">Files are swapped in only after everything has downloaded. You can close this window.</div>
      {:else if task.state === "failed"}
        <div class="flex gap-2 rounded border border-err/30 bg-err/[0.07] px-3 py-2 text-[12px]">
          <TriangleAlert class="mt-px size-3.5 shrink-0 text-err" />
          <div class="selectable min-w-0">
            <div class="text-fg">{task.error?.message}</div>
            {#if task.error?.hint}<div class="mt-0.5 text-fg-3">{task.error.hint}</div>{/if}
          </div>
        </div>
        <Button class="mt-3" size="sm" onclick={back}>Back</Button>
      {:else if task.state === "cancelled"}
        <div class="text-[12.5px] text-fg-2">Cancelled. The server's files were not changed.</div>
        <Button class="mt-3" size="sm" onclick={back}>Back</Button>
      {/if}
    </div>
  {:else if !preview}
    <button
      onclick={pick}
      disabled={loading}
      class="flex h-40 w-full flex-col items-center justify-center gap-2 rounded border border-dashed border-line-strong text-[12.5px] text-fg-2 transition-colors duration-100 hover:border-accent hover:text-fg"
    >
      {#if loading}
        <Spinner class="size-4" />
        Comparing the modpack with {server.name}
      {:else}
        <FileUp class="size-5 text-fg-3" />
        Choose a Modrinth modpack (.mrpack)
        <span class="max-w-[440px] text-center text-[11.5px] text-fg-3">
          Knife adds the pack's mods that are missing and puts back the pack's version of any that differ, so the server matches players using this pack.
        </span>
      {/if}
    </button>
    {#if error}<div class="mt-3 text-[12px] text-err">{error}</div>{/if}
  {:else}
    <div class="space-y-4">
      <div class="flex items-start gap-3">
        <KindIcon kind={preview.kind} class="size-9 shrink-0" />
        <div class="min-w-0 flex-1">
          <div class="flex items-baseline gap-2">
            <span class="truncate text-[13.5px] font-medium">{preview.name}</span>
            <span class="shrink-0 text-[12px] text-fg-3">{preview.versionId}</span>
          </div>
          <div class="text-[12px] text-fg-2">
            {app.kindInfo(preview.kind)?.name ?? preview.kind}{preview.loader ? ` ${preview.loader}` : ""} · Minecraft {preview.minecraft}
          </div>
        </div>
        <button class="shrink-0 rounded p-1 text-fg-3 hover:bg-surface-3 hover:text-fg" aria-label="Choose another modpack" title="Choose another modpack" onclick={reset}>
          <X class="size-4" />
        </button>
      </div>

      {#if preview.blocked}
        <div class="flex gap-2 rounded border border-err/30 bg-err/[0.07] px-3 py-2 text-[12px] text-fg-2">
          <CircleAlert class="mt-px size-3.5 shrink-0 text-err" />{preview.blocked}
        </div>
      {:else}
        {#if running}
          <div class="flex gap-2 rounded border border-warn/30 bg-warn/[0.07] px-3 py-2 text-[12px] text-fg-2">
            <TriangleAlert class="mt-px size-3.5 shrink-0 text-warn" />Stop {server.name} before applying the modpack.
          </div>
        {/if}
        {#each preview.warnings as w (w)}
          <div class="flex gap-2 rounded border border-warn/30 bg-warn/[0.07] px-3 py-2 text-[12px] text-fg-2">
            <TriangleAlert class="mt-px size-3.5 shrink-0 text-warn" />{w}
          </div>
        {/each}

        {#if !replacing.length && !adding.length}
          <div class="rounded border border-line bg-surface-2 px-3 py-3 text-[12.5px] text-fg-2">
            Every mod in the pack is already on the server in the pack's version.
          </div>
        {/if}

        {#if replacing.length}
          <div>
            <div class="mb-1.5 text-[12px] text-fg-3">Change to the pack's version ({replacing.length})</div>
            <div class="max-h-[180px] overflow-y-auto rounded border border-line">
              {#each replacing as i (i.path)}{@render row(i)}{/each}
            </div>
          </div>
        {/if}

        {#if adding.length}
          <div>
            <div class="mb-1.5 text-[12px] text-fg-3">Add from the pack ({adding.length})</div>
            <div class="max-h-[160px] overflow-y-auto rounded border border-line">
              {#each adding as i (i.path)}{@render row(i)}{/each}
            </div>
          </div>
        {/if}

        {#if same.length}
          <div>
            <button class="flex items-center gap-1 text-[12px] text-fg-3 hover:text-fg" onclick={() => (showSame = !showSame)}>
              <ChevronRight class="size-3.5 transition-transform {showSame ? 'rotate-90' : ''}" />
              Already the same as the pack ({same.length})
            </button>
            {#if showSame}
              <div class="mt-1.5 max-h-[140px] overflow-y-auto rounded border border-line">
                {#each same as i (i.path)}
                  <div class="flex h-7 items-center gap-2 border-b border-line px-3 text-[12px] text-fg-2 last:border-b-0">
                    <span class="min-w-0 flex-1 truncate">{label(i)}</span>
                    <span class="shrink-0 text-[11px] text-fg-3">{i.packVersion ?? ""}</span>
                  </div>
                {/each}
              </div>
            {/if}
          </div>
        {/if}

        {#if preview.extra.length}
          <div class="rounded border border-line bg-surface-2 p-3">
            <div class="text-[12px] text-fg-2">
              {preview.extra.length} installed mod{preview.extra.length === 1 ? " isn't" : "s aren't"} in the pack:
              <span class="text-fg-3">{preview.extra.map((e) => e.title).join(", ")}</span>
            </div>
            <label class="mt-2 flex cursor-pointer items-center gap-2 text-[12px]">
              <input type="checkbox" bind:checked={removeExtra} class="accent-[var(--accent)]" />
              Move {preview.extra.length === 1 ? "it" : "them"} to the trash
              <span class="text-fg-3">(otherwise {preview.extra.length === 1 ? "it stays" : "they stay"})</span>
            </label>
          </div>
        {/if}

        {#if preview.configFiles}
          <label class="flex cursor-pointer items-start gap-2.5 text-[12px]">
            <input type="checkbox" bind:checked={overrides} class="mt-0.5 accent-[var(--accent)]" />
            <span>
              Also apply the pack's config files ({preview.configFiles})
              <span class="block text-[11.5px] text-fg-3">Replaces the server's copies of those files, including changes you made to them.</span>
            </span>
          </label>
        {/if}

        <div class="text-[11.5px] text-fg-3">
          {bytes(downloadBytes)} to download. Replaced and removed jars are moved to the trash.
        </div>
      {/if}
      {#if error}<div class="text-[12px] text-err">{error}</div>{/if}
    </div>
  {/if}
  {#snippet footer()}
    {#if task && task.state === "running"}
      <Button variant="ghost" onclick={() => api.cancelTask(task.id).catch(() => {})}>Cancel</Button>
      <Button onclick={() => (open = false)}>Close</Button>
    {:else}
      <Button
        variant="ghost"
        onclick={() => {
          open = false;
          reset();
        }}>Cancel</Button
      >
      {#if preview && !taskId}
        <Button variant="primary" disabled={!!preview.blocked || running || changes === 0} onclick={apply}>
          Apply {changes ? `${changes} change${changes === 1 ? "" : "s"}` : ""}
        </Button>
      {/if}
    {/if}
  {/snippet}
</Dialog>
