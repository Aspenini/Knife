<script lang="ts">
  import { Archive, MoreHorizontal, FolderOpen, Trash2, RotateCcw, Globe, Server, CalendarClock, ShieldCheck } from "@lucide/svelte";
  import { revealItemInDir } from "@tauri-apps/plugin-opener";
  import { app } from "../state.svelte";
  import { api, errorText } from "../api";
  import type { BackupInfo, BackupsView, ServerConfig, WorldsView } from "../types";
  import Button from "../ui/Button.svelte";
  import IconButton from "../ui/IconButton.svelte";
  import Input from "../ui/Input.svelte";
  import Select from "../ui/Select.svelte";
  import Segmented from "../ui/Segmented.svelte";
  import Row from "../ui/Row.svelte";
  import Dialog from "../ui/Dialog.svelte";
  import Menu, { type MenuItem } from "../ui/Menu.svelte";
  import { confirm } from "../ui/confirm.svelte";
  import { bytes, relative } from "../format";

  let { server }: { server: ServerConfig } = $props();

  const proxy = $derived(app.kindInfo(server.kind)?.proxy ?? false);
  // Picking worlds needs the world list, which Knife only keeps for some server types.
  const worldsTab = $derived(app.kindInfo(server.kind)?.worlds ?? false);
  const status = $derived(app.runtimes[server.id]?.status ?? "stopped");
  const stopped = $derived(status === "stopped" || status === "crashed");
  const finished = $derived(Object.values(app.tasks).filter((t) => t.serverId === server.id && t.state !== "running").length);
  const working = $derived(Object.values(app.tasks).some((t) => t.serverId === server.id && t.state === "running"));
  const scheduled = $derived(server.schedule.some((e) => e.enabled && e.action === "backup"));

  let view = $state<BackupsView | null>(null);
  let keep = $state("10");

  async function load() {
    try {
      view = await api.backups(server.id);
      keep = String(view.settings.keep);
    } catch (e) {
      app.fail(e);
    }
  }
  $effect(() => {
    void server.id;
    void finished;
    load();
  });

  async function saveSettings(patch: Partial<BackupsView["settings"]>) {
    if (!view) return;
    try {
      view = await api.setBackupSettings(server.id, { ...view.settings, ...patch });
      keep = String(view.settings.keep);
    } catch (e) {
      app.fail(e);
      keep = String(view.settings.keep);
    }
  }

  // ---- back up now ------------------------------------------------------------

  let creating = $state(false);
  let scopeMode = $state<"full" | "worlds">("full");
  let worlds = $state<WorldsView | null>(null);
  let picked = $state<string[]>([]);
  let note = $state("");
  let createError = $state<string | null>(null);
  let starting = $state(false);

  async function openCreate() {
    scopeMode = "full";
    note = "";
    createError = null;
    picked = [];
    creating = true;
    if (worldsTab) {
      worlds = await api.worlds(server.id).catch(() => null);
      picked = worlds?.worlds.filter((w) => w.active && w.generated).map((w) => w.name) ?? [];
    }
  }

  async function create() {
    starting = true;
    createError = null;
    try {
      const taskId = await api.createBackup(server.id, {
        scope: scopeMode === "full" ? { type: "full" } : { type: "worlds", names: $state.snapshot(picked) },
        note: note.trim(),
      });
      creating = false;
      const t = await app.waitTask(taskId);
      if (t.state === "completed") app.toast("success", "Backup created");
    } catch (e) {
      createError = errorText(e);
    } finally {
      starting = false;
    }
  }

  // ---- restore / delete ---------------------------------------------------------

  async function restore(b: BackupInfo) {
    const what = b.scope.type === "full" ? "the whole server folder" : b.scope.names.length === 1 ? `the world ${b.scope.names[0]}` : `the worlds ${b.scope.names.join(", ")}`;
    const otherSoftware = b.kind !== server.kind || b.version !== server.version;
    const r = await confirm({
      title: "Restore this backup?",
      body:
        `This replaces ${what} with the backup from ${new Date(b.createdAt).toLocaleString()}.` +
        (b.scope.type === "full" ? " Files added since then are removed; logs are kept." : " Everything else is left as it is.") +
        (otherSoftware ? ` The backup was taken on ${app.kindInfo(b.kind)?.name ?? b.kind} ${b.version}; the server now runs ${app.kindInfo(server.kind)?.name ?? server.kind} ${server.version}.` : ""),
      confirm: "Restore",
      danger: true,
      option: "Back up the current state first",
      optionDefault: true,
    });
    if (!r.ok) return;
    try {
      const taskId = await api.restoreBackup(server.id, b.id, r.option);
      const t = await app.waitTask(taskId);
      if (t.state === "completed") app.toast("success", "Backup restored");
    } catch (e) {
      app.fail(e);
    }
  }

  async function remove(b: BackupInfo) {
    const r = await confirm({
      title: "Delete this backup?",
      body: `The backup from ${new Date(b.createdAt).toLocaleString()} (${bytes(b.size)}) is permanently deleted. This cannot be undone.`,
      confirm: "Delete",
      danger: true,
    });
    if (!r.ok) return;
    try {
      view = await api.deleteBackup(server.id, b.id);
    } catch (e) {
      app.fail(e);
    }
  }

  function menu(b: BackupInfo): MenuItem[] {
    return [
      { label: "Show in folder", icon: FolderOpen, onSelect: () => revealItemInDir(b.path) },
      "separator",
      { label: "Delete", icon: Trash2, danger: true, onSelect: () => remove(b) },
    ];
  }

  function scopeLabel(b: BackupInfo) {
    if (b.scope.type === "full") return "Full server";
    return b.scope.names.length === 1 ? b.scope.names[0] : `${b.scope.names.length} worlds`;
  }
  const reasonLabel = { manual: "Manual", scheduled: "Scheduled", beforeRestore: "Before restore" } as const;

  // Group by day for an easier timeline.
  const groups = $derived.by(() => {
    const out: { day: string; items: BackupInfo[] }[] = [];
    for (const b of view?.backups ?? []) {
      const d = new Date(b.createdAt);
      const today = new Date();
      const yesterday = new Date(Date.now() - 86400000);
      const day =
        d.toDateString() === today.toDateString()
          ? "Today"
          : d.toDateString() === yesterday.toDateString()
            ? "Yesterday"
            : d.toLocaleDateString(undefined, { weekday: "short", year: "numeric", month: "short", day: "numeric" });
      const last = out[out.length - 1];
      if (last?.day === day) last.items.push(b);
      else out.push({ day, items: [b] });
    }
    return out;
  });
</script>

<div class="flex h-full min-h-0 flex-col">
  <div class="flex h-11 shrink-0 items-center gap-3 border-b border-line px-5">
    <span class="text-[12px] text-fg-3">
      {#if view}
        {view.backups.length} backup{view.backups.length === 1 ? "" : "s"}{view.backups.length ? ` · ${bytes(view.totalBytes)}` : ""}
      {/if}
    </span>
    {#if view}
      <Button size="sm" variant="ghost" onclick={() => revealItemInDir(view!.dir)} disabled={!view.backups.length}><FolderOpen /> Open folder</Button>
    {/if}
    <div class="flex-1"></div>
    <Button size="sm" variant="primary" onclick={openCreate} disabled={!view || working}><Archive /> Back up now</Button>
  </div>

  <div class="min-h-0 flex-1 overflow-y-auto">
    <div class="anim-fade mx-auto max-w-[760px] px-8 py-6">
      {#if !view}
        <div class="text-fg-3">Loading...</div>
      {:else}
        {#if !view.backups.length}
          <div class="flex flex-col items-center gap-2 rounded-md border border-dashed border-line py-10 text-center">
            <Archive class="size-6 text-fg-3" />
            <div class="text-[13px]">No backups yet</div>
            <div class="max-w-[360px] text-[12px] text-fg-3">
              Back up the whole server or just its worlds. Backups can be taken while the server runs; saving pauses until the copy is done.
            </div>
          </div>
        {/if}

        {#each groups as g (g.day)}
          <div class="mt-4 mb-1.5 text-[11.5px] font-medium tracking-wide text-fg-3 uppercase first:mt-0">{g.day}</div>
          <div class="overflow-hidden rounded-md border border-line">
            {#each g.items as b (b.id)}
              <div class="flex items-center gap-3 border-b border-line px-3.5 py-2.5 last:border-b-0 hover:bg-surface-2/60">
                <div class="flex size-8 shrink-0 items-center justify-center rounded bg-surface-2 text-fg-3">
                  {#if b.scope.type === "full"}<Server class="size-4" />{:else}<Globe class="size-4" />{/if}
                </div>
                <div class="min-w-0 flex-1">
                  <div class="flex items-center gap-2">
                    <span class="text-[12.5px] tabular-nums">{new Date(b.createdAt).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" })}</span>
                    <span class="truncate text-[12.5px] text-fg-2">{scopeLabel(b)}</span>
                    {#if b.reason !== "manual"}
                      <span class="flex shrink-0 items-center gap-1 rounded border border-line px-1.5 py-px text-[10.5px] text-fg-3">
                        {#if b.reason === "scheduled"}<CalendarClock class="size-3" />{:else}<ShieldCheck class="size-3" />{/if}
                        {reasonLabel[b.reason]}
                      </span>
                    {/if}
                  </div>
                  <div class="truncate text-[11.5px] text-fg-3">
                    {bytes(b.size)} · {app.kindInfo(b.kind)?.name ?? b.kind} {b.version} · {relative(b.createdAt)}{b.note ? ` · ${b.note}` : ""}
                  </div>
                </div>
                <Button size="sm" disabled={!stopped || working} title={stopped ? undefined : "Stop the server first"} onclick={() => restore(b)}>
                  <RotateCcw /> Restore
                </Button>
                <Menu items={menu(b)}>
                  {#snippet trigger(props)}
                    <IconButton {...props} label="More"><MoreHorizontal /></IconButton>
                  {/snippet}
                </Menu>
              </div>
            {/each}
          </div>
        {/each}

        <section class="mt-8">
          <h3 class="mb-1 text-[12.5px] font-medium">Automatic backups</h3>
          <Row label="Schedule" help={scheduled ? "Backups run on the schedule set in Settings → Automation." : "Add a “Back up” action in Settings → Automation to back up daily."}>
            <Button size="sm" onclick={() => (app.view = "settings")}>{scheduled ? "Edit schedule" : "Set up"}</Button>
          </Row>
          {#if !proxy}
            <Row label="Scheduled backups include">
              <Select
                value={view.settings.scheduledScope}
                items={[
                  { value: "full", label: "The whole server" },
                  { value: "activeWorld", label: "The active world" },
                ]}
                onchange={(v) => saveSettings({ scheduledScope: v as "full" | "activeWorld" })}
              />
            </Row>
          {/if}
          <Row label="Keep" help="Automatic backups beyond this many are deleted, oldest first. Backups you make yourself are never deleted. 0 keeps all.">
            <Input type="number" min="0" max="1000" bind:value={keep} onchange={() => saveSettings({ keep: Math.max(0, Math.floor(Number(keep) || 0)) })} class="w-[80px] text-right tabular-nums" />
          </Row>
          <Row label="Location" help={view.dir}>
            <span class="text-[11.5px] text-fg-3">Change in Knife settings</span>
          </Row>
        </section>
      {/if}
    </div>
  </div>
</div>

<Dialog bind:open={creating} title="Back up now" width="w-[460px]">
  {#if worldsTab}
    <div class="mb-3">
      <Segmented
        bind:value={scopeMode}
        items={[
          { value: "full", label: "Whole server" },
          { value: "worlds", label: "Worlds only" },
        ]}
      />
    </div>
  {/if}
  {#if scopeMode === "full"}
    <p class="text-[12px] text-fg-3">Everything in the server folder: worlds, configuration, plugins or mods. Logs, crash reports and downloaded libraries are left out.</p>
  {:else}
    {@const generated = worlds?.worlds.filter((w) => w.generated) ?? []}
    {#if !generated.length}
      <p class="text-[12px] text-fg-3">No world has been generated yet.</p>
    {:else}
      <div class="space-y-1">
        {#each generated as w (w.name)}
          <label class="flex items-center gap-2.5 rounded px-2 py-1.5 text-[12.5px] hover:bg-surface-2">
            <input
              type="checkbox"
              class="accent-[var(--accent)]"
              checked={picked.includes(w.name)}
              onchange={(e) => {
                const on = (e.target as HTMLInputElement).checked;
                picked = on ? [...picked, w.name] : picked.filter((n) => n !== w.name);
              }}
            />
            <span class="flex-1">{w.name}</span>
            {#if w.active}<span class="rounded bg-accent-soft px-1.5 py-px text-[10.5px] text-accent">Active</span>{/if}
            <span class="text-[11.5px] text-fg-3 tabular-nums">{bytes(w.size)}</span>
          </label>
        {/each}
      </div>
    {/if}
  {/if}
  <Row label="Note" help="Optional, e.g. “before updating to 1.22”." stacked>
    <Input bind:value={note} maxlength={200} />
  </Row>
  {#if !stopped}
    <p class="mt-2 text-[11.5px] text-fg-3">The server keeps running. World saving pauses while the files are copied.</p>
  {/if}
  {#if createError}<p class="mt-2 text-[12px] text-err">{createError}</p>{/if}
  {#snippet footer()}
    <Button variant="ghost" onclick={() => (creating = false)}>Cancel</Button>
    <Button variant="primary" loading={starting} disabled={scopeMode === "worlds" && !picked.length} onclick={create}>Back up</Button>
  {/snippet}
</Dialog>
