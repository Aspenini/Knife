<script lang="ts">
  import { Plus, Package, Settings, FolderInput, Play, Square, RotateCw, Copy, Trash2, PencilLine, FolderOpen } from "@lucide/svelte";
  import { revealItemInDir } from "@tauri-apps/plugin-opener";
  import { app } from "../state.svelte";
  import { api } from "../api";
  import StatusDot from "./StatusDot.svelte";
  import KindIcon from "./KindIcon.svelte";
  import Tasks from "./Tasks.svelte";
  import Menu, { type MenuItem } from "../ui/Menu.svelte";
  import IconButton from "../ui/IconButton.svelte";
  import { confirm } from "../ui/confirm.svelte";
  import type { ServerConfig } from "../types";
  import { tick } from "svelte";

  let renaming = $state<string | null>(null);
  let renameValue = $state("");
  let renameInput: HTMLInputElement | undefined = $state();
  let dragId = $state<string | null>(null);
  let dropIndex = $state<number | null>(null);
  let ctx = $state<{ x: number; y: number; server: ServerConfig } | null>(null);

  const addItems: MenuItem[] = [
    { label: "New server", icon: Plus, onSelect: () => ((app.createMode = "server"), (app.dialog = "create")) },
    { label: "Import modpack", icon: Package, onSelect: () => ((app.createMode = "modpack"), (app.dialog = "create")) },
    { label: "Import existing", icon: FolderInput, onSelect: () => (app.dialog = "import") },
  ];

  function subtitle(s: ServerConfig): string {
    const rt = app.runtimes[s.id];
    if (rt?.status === "running") {
      const n = rt.playerCount ?? rt.players.length;
      return rt.maxPlayers ? `${n}/${rt.maxPlayers} online` : `${n} online`;
    }
    if (rt?.status === "starting") return "Starting";
    if (rt?.status === "stopping") return "Stopping";
    if (rt?.status === "crashed") return "Crashed";
    const task = Object.values(app.tasks).find((t) => t.serverId === s.id && t.state === "running");
    if (task) return task.stage || "Working";
    const k = app.kindInfo(s.kind);
    return `${k?.name ?? s.kind} ${s.version === "latest" ? "" : s.version}`.trim();
  }

  async function startRename(s: ServerConfig) {
    renaming = s.id;
    renameValue = s.name;
    await tick();
    renameInput?.select();
  }

  async function commitRename() {
    const id = renaming;
    renaming = null;
    if (!id) return;
    const s = app.servers.find((x) => x.id === id);
    if (!s || renameValue.trim() === s.name) return;
    try {
      await api.renameServer(id, renameValue);
    } catch (e) {
      app.fail(e);
    }
  }

  async function duplicate(s: ServerConfig) {
    try {
      const [newId, taskId] = await api.duplicateServer(s.id, `${s.name} copy`);
      const t = await app.waitTask(taskId);
      if (t.state === "completed") app.select(newId);
    } catch (e) {
      app.fail(e);
    }
  }

  async function remove(s: ServerConfig) {
    const r = await confirm({
      title: `Remove ${s.name}?`,
      body: "The server is removed from Knife. Its folder stays on disk unless you choose to move it to the trash.",
      confirm: "Remove",
      danger: true,
      option: "Also move the server folder to the trash",
    });
    if (!r.ok) return;
    try {
      await api.deleteServer(s.id, r.option);
    } catch (e) {
      app.fail(e);
    }
  }

  function menuFor(s: ServerConfig): MenuItem[] {
    const st = app.runtimes[s.id]?.status ?? "stopped";
    const active = st === "running" || st === "starting" || st === "stopping";
    return [
      active
        ? { label: "Stop", icon: Square, onSelect: () => app.stop(s.id), disabled: st === "stopping" }
        : { label: "Start", icon: Play, onSelect: () => app.start(s.id) },
      { label: "Restart", icon: RotateCw, onSelect: () => app.restart(s.id), disabled: !active },
      "separator",
      { label: "Rename", icon: PencilLine, onSelect: () => startRename(s) },
      { label: "Duplicate", icon: Copy, onSelect: () => duplicate(s), disabled: active },
      { label: "Open folder", icon: FolderOpen, onSelect: () => revealItemInDir(s.path) },
      "separator",
      { label: "Remove", icon: Trash2, onSelect: () => remove(s), danger: true, disabled: active },
    ];
  }

  async function drop() {
    if (dragId == null || dropIndex == null) return;
    const list = [...app.servers];
    const from = list.findIndex((s) => s.id === dragId);
    const [item] = list.splice(from, 1);
    list.splice(dropIndex > from ? dropIndex - 1 : dropIndex, 0, item);
    list.forEach((s, i) => (s.order = i));
    app.servers = list;
    dragId = null;
    dropIndex = null;
    await api.reorderServers(list.map((s) => s.id)).catch((e) => app.fail(e));
  }
</script>

<aside class="flex w-[232px] shrink-0 flex-col border-r border-line bg-bg">
  <div class="flex h-10 items-center justify-between pr-2 pl-3.5">
    <span class="text-[11px] font-semibold tracking-[0.08em] text-fg-3 uppercase">Servers</span>
    <Menu items={addItems}>
      {#snippet trigger(props)}
        <IconButton {...props} label="Add server"><Plus /></IconButton>
      {/snippet}
    </Menu>
  </div>

  <nav class="min-h-0 flex-1 overflow-y-auto px-2 pb-2" ondragover={(e) => e.preventDefault()} ondrop={drop}>
    {#each app.servers as s, i (s.id)}
      {@const rt = app.runtimes[s.id]}
      {#if dropIndex === i && dragId && dragId !== s.id}<div class="mx-2 h-px bg-accent"></div>{/if}
      <div
        role="button"
        tabindex="0"
        draggable={renaming !== s.id}
        ondragstart={() => (dragId = s.id)}
        ondragend={() => {
          dragId = null;
          dropIndex = null;
        }}
        ondragover={(e) => {
          const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
          dropIndex = e.clientY < r.top + r.height / 2 ? i : i + 1;
        }}
        onclick={() => app.select(s.id)}
        onkeydown={(e) => e.key === "Enter" && app.select(s.id)}
        oncontextmenu={(e) => {
          e.preventDefault();
          ctx = { x: e.clientX, y: e.clientY, server: s };
        }}
        class="group relative mb-px flex h-11 cursor-default items-center gap-2.5 rounded px-2 transition-colors duration-100 {app.selectedId ===
        s.id
          ? 'bg-surface-3'
          : 'hover:bg-surface-2'} {dragId === s.id ? 'opacity-40' : ''}"
      >
        {#if app.selectedId === s.id}<span class="absolute top-2 bottom-2 left-0 w-[2px] rounded-full bg-accent"></span>{/if}
        <KindIcon kind={s.kind} />
        <div class="min-w-0 flex-1">
          {#if renaming === s.id}
            <input
              bind:this={renameInput}
              bind:value={renameValue}
              onblur={commitRename}
              onkeydown={(e) => {
                if (e.key === "Enter") commitRename();
                if (e.key === "Escape") renaming = null;
              }}
              onclick={(e) => e.stopPropagation()}
              class="h-5 w-full rounded-sm border border-accent bg-surface px-1 text-[12.5px] outline-none"
            />
          {:else}
            <div class="truncate text-[12.5px] leading-tight {app.selectedId === s.id ? 'text-fg' : 'text-fg-2'}">{s.name}</div>
          {/if}
          <div class="truncate text-[11px] leading-tight text-fg-3">{subtitle(s)}</div>
        </div>
        <StatusDot status={rt?.status} />
      </div>
    {/each}
    {#if dropIndex === app.servers.length && dragId}<div class="mx-2 h-px bg-accent"></div>{/if}

    {#if app.servers.length === 0}
      <div class="px-2 py-6 text-center text-[12px] leading-relaxed text-fg-3">No servers yet</div>
    {/if}
  </nav>

  <Tasks />

  <div class="flex h-10 shrink-0 items-center border-t border-line px-2">
    <button
      onclick={() => (app.dialog = "appSettings")}
      class="inline-flex h-7 items-center gap-2 rounded px-2 text-[12px] text-fg-3 hover:bg-surface-3 hover:text-fg"
    >
      <Settings class="size-3.5" /> Settings
    </button>
    <span class="ml-auto pr-1 text-[11px] text-fg-3/70">{app.info ? `v${app.info.version}` : ""}</span>
  </div>
</aside>

{#if ctx}
  {@const c = ctx}
  <div
    class="fixed inset-0 z-40"
    role="presentation"
    onclick={() => (ctx = null)}
    oncontextmenu={(e) => {
      e.preventDefault();
      ctx = null;
    }}
  ></div>
  <div
    class="anim-pop fixed z-50 min-w-[180px] rounded-md border border-line-strong bg-surface p-1 shadow-[var(--shadow)]"
    style="left: {Math.min(c.x, innerWidth - 200)}px; top: {Math.min(c.y, innerHeight - 280)}px"
  >
    {#each menuFor(c.server) as item, i (i)}
      {#if item === "separator"}
        <div class="my-1 h-px bg-line"></div>
      {:else}
        <button
          disabled={item.disabled}
          onclick={() => {
            ctx = null;
            item.onSelect();
          }}
          class="flex h-7 w-full items-center gap-2 rounded-sm px-2 text-left text-[12.5px] hover:bg-surface-3 disabled:opacity-40 disabled:hover:bg-transparent {item.danger
            ? 'text-err'
            : 'text-fg-2 hover:text-fg'}"
        >
          {#if item.icon}<item.icon class="size-3.5" />{/if}
          {item.label}
        </button>
      {/if}
    {/each}
  </div>
{/if}
