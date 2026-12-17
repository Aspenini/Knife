<script lang="ts">
  import { untrack } from "svelte";
  import {
    Folder,
    FileText,
    File as FileIcon,
    ChevronRight,
    FolderPlus,
    FilePlus,
    Upload,
    RefreshCw,
    FolderOpen,
    Trash2,
    Pencil,
    MoreHorizontal,
    X,
    Save,
    TriangleAlert,
  } from "@lucide/svelte";
  import { open as openDialog } from "@tauri-apps/plugin-dialog";
  import { openPath, revealItemInDir } from "@tauri-apps/plugin-opener";
  import { app } from "../state.svelte";
  import { api, KnifeError } from "../api";
  import type { FileEntry, ServerConfig } from "../types";
  import Button from "../ui/Button.svelte";
  import IconButton from "../ui/IconButton.svelte";
  import Input from "../ui/Input.svelte";
  import Menu, { type MenuItem } from "../ui/Menu.svelte";
  import Dialog from "../ui/Dialog.svelte";
  import Spinner from "../ui/Spinner.svelte";
  import { confirm } from "../ui/confirm.svelte";
  import CodeEditor from "../components/CodeEditor.svelte";
  import { bytes, relative } from "../format";

  let { server }: { server: ServerConfig } = $props();

  const TEXT_EXT = new Set([
    "properties", "yml", "yaml", "json", "json5", "toml", "txt", "cfg", "conf", "ini", "log", "md", "sh", "bat", "cmd", "ps1",
    "mcmeta", "csv", "xml", "lang", "secret", "list", "sk", "js", "snbt",
  ]);

  let dir = $state("");
  let entries = $state<FileEntry[]>([]);
  let loading = $state(false);
  let selected = $state<Set<string>>(new Set());
  let renaming = $state<string | null>(null);
  let renameValue = $state("");

  // Editor
  let openPathRel = $state<string | null>(null);
  let original = $state("");
  let draft = $state("");
  let modified = $state<string | null>(null);
  let saving = $state(false);
  let syntaxError = $state<string | null>(null);
  let conflict = $state(false);
  const dirty = $derived(openPathRel !== null && draft !== original);

  // New item dialog
  let creating = $state<"file" | "dir" | null>(null);
  let newName = $state("");

  const crumbs = $derived(dir ? dir.split("/") : []);

  function ext(name: string) {
    const i = name.lastIndexOf(".");
    return i > 0 ? name.slice(i + 1).toLowerCase() : "";
  }
  function language(name: string) {
    const e = ext(name);
    if (e === "yml" || e === "yaml") return "yaml";
    if (e === "json" || e === "json5" || e === "mcmeta") return "json";
    if (e === "toml") return "toml";
    if (e === "properties" || e === "cfg" || e === "ini" || e === "conf" || e === "lang") return "properties";
    return "text";
  }
  const isText = (e: FileEntry) => !e.dir && (TEXT_EXT.has(ext(e.name)) || !e.name.includes("."));

  async function load(path = dir) {
    loading = true;
    try {
      entries = await api.listFiles(server.id, path);
      dir = path;
      selected = new Set();
    } catch (e) {
      app.fail(e);
    } finally {
      loading = false;
    }
  }

  $effect(() => {
    void server.id;
    untrack(() => {
      openPathRel = null;
      load("");
    });
  });

  async function guardDirty(): Promise<boolean> {
    if (!dirty) return true;
    const r = await confirm({ title: "Discard unsaved changes?", body: `Changes to ${openPathRel} have not been saved.`, confirm: "Discard", danger: true });
    return r.ok;
  }

  async function navigate(path: string) {
    if (!(await guardDirty())) return;
    openPathRel = null;
    await load(path);
  }

  async function openEntry(e: FileEntry) {
    if (e.dir) return navigate(e.path);
    if (!isText(e)) {
      try {
        await openPath(await api.absolutePath(server.id, e.path));
      } catch (err) {
        app.fail(err);
      }
      return;
    }
    if (!(await guardDirty())) return;
    await openFile(e.path);
  }

  async function openFile(path: string) {
    try {
      const f = await api.readFile(server.id, path);
      original = f.content;
      draft = f.content;
      modified = f.modified;
      openPathRel = path;
      syntaxError = null;
      conflict = false;
    } catch (e) {
      app.fail(e);
    }
  }

  async function save(force = false) {
    if (!openPathRel || saving) return;
    saving = true;
    try {
      const r = await api.writeFile(server.id, openPathRel, draft, conflict && force ? null : modified, force);
      if (r.saved) {
        original = draft;
        modified = r.modified;
        syntaxError = null;
        conflict = false;
        const rt = app.runtimes[server.id];
        if (rt && (rt.status === "running" || rt.status === "starting") && /\.(properties|ya?ml|json|toml)$/i.test(openPathRel)) {
          app.toast("info", "Saved. Restart the server for changes to apply.");
        }
      } else {
        syntaxError = r.syntaxError;
      }
    } catch (e) {
      if (e instanceof KnifeError && e.code === "conflict") conflict = true;
      else app.fail(e);
    } finally {
      saving = false;
    }
  }

  async function closeEditor() {
    if (!(await guardDirty())) return;
    openPathRel = null;
  }

  async function createItem() {
    if (!creating || !newName.trim()) return;
    try {
      const path = await api.createFile(server.id, dir, newName.trim(), creating === "dir");
      const kind = creating;
      creating = null;
      await load();
      if (kind === "file") await openFile(path);
    } catch (e) {
      app.fail(e);
    }
  }

  async function commitRename(e: FileEntry) {
    const name = renameValue.trim();
    renaming = null;
    if (!name || name === e.name) return;
    try {
      const path = await api.renameFile(server.id, e.path, name);
      if (openPathRel === e.path) openPathRel = path;
      await load();
    } catch (err) {
      app.fail(err);
    }
  }

  async function remove(paths: string[]) {
    const label = paths.length === 1 ? paths[0].split("/").pop() : `${paths.length} items`;
    const r = await confirm({ title: `Delete ${label}?`, body: "Deleted files are moved to the system trash.", confirm: "Delete", danger: true });
    if (!r.ok) return;
    try {
      await api.deleteFiles(server.id, paths);
      if (openPathRel && paths.some((p) => openPathRel === p || openPathRel!.startsWith(p + "/"))) openPathRel = null;
      await load();
    } catch (e) {
      app.fail(e);
    }
  }

  async function importFiles() {
    const files = await openDialog({ multiple: true });
    if (!files) return;
    try {
      await api.importFiles(server.id, dir, Array.isArray(files) ? files : [files]);
      await load();
    } catch (e) {
      app.fail(e);
    }
  }

  async function reveal(path: string) {
    try {
      const abs = await api.absolutePath(server.id, path);
      if (path === "" || path === dir) await openPath(abs);
      else await revealItemInDir(abs);
    } catch (e) {
      app.fail(e);
    }
  }

  function toggleSelect(e: FileEntry, ev: MouseEvent) {
    const next = new Set(ev.ctrlKey || ev.metaKey ? selected : []);
    if (next.has(e.path)) next.delete(e.path);
    else next.add(e.path);
    selected = next;
  }

  function itemsFor(e: FileEntry): MenuItem[] {
    return [
      { label: e.dir ? "Open" : isText(e) ? "Edit" : "Open with default app", onSelect: () => openEntry(e) },
      { label: "Rename", icon: Pencil, onSelect: () => ((renaming = e.path), (renameValue = e.name)) },
      { label: "Show in folder", icon: FolderOpen, onSelect: () => reveal(e.path) },
      "separator",
      { label: "Delete", icon: Trash2, danger: true, onSelect: () => remove(selected.has(e.path) ? [...selected] : [e.path]) },
    ];
  }

  function onKey(ev: KeyboardEvent) {
    if (openPathRel || renaming || creating) return;
    if (ev.key === "Delete" && selected.size) remove([...selected]);
    if (ev.key === "Backspace" && dir && !(ev.target instanceof HTMLInputElement)) navigate(crumbs.slice(0, -1).join("/"));
  }

  function focusSelect(node: HTMLInputElement) {
    node.focus();
    const dot = node.value.lastIndexOf(".");
    node.setSelectionRange(0, dot > 0 ? dot : node.value.length);
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="flex h-full min-h-0">
  <!-- Browser -->
  <div class="flex min-w-0 flex-col {openPathRel ? 'w-[300px] shrink-0 border-r border-line' : 'flex-1'}">
    <div class="flex h-10 shrink-0 items-center gap-1 border-b border-line px-3">
      <div class="flex min-w-0 flex-1 items-center gap-0.5 overflow-hidden text-[12.5px]">
        <button class="shrink-0 rounded px-1.5 py-0.5 text-fg-2 hover:bg-surface-3 hover:text-fg" onclick={() => navigate("")}>{server.name}</button>
        {#each crumbs as c, i (i)}
          <ChevronRight class="size-3 shrink-0 text-fg-3" />
          <button
            class="truncate rounded px-1.5 py-0.5 hover:bg-surface-3 {i === crumbs.length - 1 ? 'text-fg' : 'text-fg-2 hover:text-fg'}"
            onclick={() => navigate(crumbs.slice(0, i + 1).join("/"))}>{c}</button
          >
        {/each}
      </div>
      <IconButton size="sm" label="New file" onclick={() => ((creating = "file"), (newName = ""))}><FilePlus /></IconButton>
      <IconButton size="sm" label="New folder" onclick={() => ((creating = "dir"), (newName = ""))}><FolderPlus /></IconButton>
      <IconButton size="sm" label="Import files" onclick={importFiles}><Upload /></IconButton>
      <IconButton size="sm" label="Open folder" onclick={() => reveal(dir)}><FolderOpen /></IconButton>
      <IconButton size="sm" label="Refresh" onclick={() => load()}><RefreshCw /></IconButton>
    </div>
    <div class="min-h-0 flex-1 overflow-y-auto py-1" role="listbox" aria-label="Files" aria-multiselectable="true">
      {#if dir}
        <button class="flex h-8 w-full items-center gap-2.5 px-4 text-left text-[12.5px] text-fg-3 hover:bg-surface-2" onclick={() => navigate(crumbs.slice(0, -1).join("/"))}>
          <Folder class="size-3.5" /> ..
        </button>
      {/if}
      {#each entries as e (e.path)}
        <div
          role="option"
          tabindex="-1"
          aria-selected={selected.has(e.path)}
          class="group flex h-8 cursor-default items-center gap-2.5 px-4 text-[12.5px] {selected.has(e.path) || openPathRel === e.path
            ? 'bg-accent-soft'
            : 'hover:bg-surface-2'}"
          onclick={(ev) => toggleSelect(e, ev)}
          ondblclick={() => openEntry(e)}
          onkeydown={(ev) => ev.key === "Enter" && openEntry(e)}
        >
          {#if e.dir}
            <Folder class="size-3.5 shrink-0 text-accent" />
          {:else if isText(e)}
            <FileText class="size-3.5 shrink-0 text-fg-3" />
          {:else}
            <FileIcon class="size-3.5 shrink-0 text-fg-3" />
          {/if}
          {#if renaming === e.path}
            <input
              class="h-6 min-w-0 flex-1 rounded border border-accent bg-surface-2 px-1.5 text-[12.5px] outline-none"
              bind:value={renameValue}
              use:focusSelect
              onblur={() => commitRename(e)}
              onclick={(ev) => ev.stopPropagation()}
              onkeydown={(ev) => {
                ev.stopPropagation();
                if (ev.key === "Enter") commitRename(e);
                if (ev.key === "Escape") renaming = null;
              }}
            />
          {:else}
            <span class="min-w-0 flex-1 truncate">{e.name}</span>
          {/if}
          {#if !openPathRel}
            <span class="w-20 shrink-0 text-right text-[11.5px] text-fg-3 tabular-nums">{e.dir ? "" : bytes(e.size)}</span>
            <span class="w-28 shrink-0 text-right text-[11.5px] text-fg-3">{e.modified ? relative(e.modified) : ""}</span>
          {/if}
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
          <span class="contents" onclick={(ev) => ev.stopPropagation()} ondblclick={(ev) => ev.stopPropagation()}>
            <Menu items={itemsFor(e)}>
              {#snippet trigger(props)}
                <button {...props} class="rounded p-0.5 text-fg-3 opacity-0 group-hover:opacity-100 hover:bg-surface-3 hover:text-fg data-[state=open]:opacity-100" aria-label="More">
                  <MoreHorizontal class="size-3.5" />
                </button>
              {/snippet}
            </Menu>
          </span>
        </div>
      {/each}
      {#if loading && !entries.length}
        <div class="flex justify-center py-6 text-fg-3"><Spinner /></div>
      {:else if !entries.length}
        <div class="py-10 text-center text-[12px] text-fg-3">This folder is empty</div>
      {/if}
    </div>
    {#if selected.size > 1}
      <div class="flex h-9 shrink-0 items-center gap-2 border-t border-line px-4 text-[12px] text-fg-2">
        {selected.size} selected
        <Button size="sm" variant="danger" class="ml-auto" onclick={() => remove([...selected])}><Trash2 /> Delete</Button>
      </div>
    {/if}
  </div>

  <!-- Editor -->
  {#if openPathRel}
    <div class="flex min-w-0 flex-1 flex-col">
      <div class="flex h-10 shrink-0 items-center gap-2 border-b border-line pr-2 pl-4">
        <span class="min-w-0 truncate text-[12.5px]">{openPathRel}</span>
        {#if dirty}<span class="size-1.5 shrink-0 rounded-full bg-accent" title="Unsaved changes"></span>{/if}
        <div class="ml-auto flex items-center gap-1">
          <Button size="sm" variant={dirty ? "primary" : "secondary"} disabled={!dirty} loading={saving} onclick={() => save(false)}>
            {#if !saving}<Save />{/if} Save
          </Button>
          <IconButton size="sm" label="Close" onclick={closeEditor}><X /></IconButton>
        </div>
      </div>
      {#if syntaxError}
        <div class="flex items-center gap-2 border-b border-line bg-err/[0.07] px-4 py-2 text-[12px]">
          <TriangleAlert class="size-3.5 shrink-0 text-err" />
          <span class="selectable min-w-0 flex-1 truncate text-fg-2" title={syntaxError}>{syntaxError}</span>
          <Button size="sm" variant="ghost" onclick={() => save(true)}>Save anyway</Button>
        </div>
      {/if}
      {#if conflict}
        <div class="flex items-center gap-2 border-b border-line bg-warn/[0.08] px-4 py-2 text-[12px]">
          <TriangleAlert class="size-3.5 shrink-0 text-warn" />
          <span class="min-w-0 flex-1 text-fg-2">This file was changed by another program since you opened it.</span>
          <Button size="sm" variant="ghost" onclick={() => openFile(openPathRel!)}>Reload</Button>
          <Button size="sm" variant="ghost" onclick={() => save(true)}>Overwrite</Button>
        </div>
      {/if}
      <div class="min-h-0 flex-1">
        {#key openPathRel}
          <CodeEditor value={original} language={language(openPathRel)} onchange={(v) => (draft = v)} onsave={() => save(false)} />
        {/key}
      </div>
    </div>
  {/if}
</div>

<Dialog open={creating !== null} onclose={() => (creating = null)} title={creating === "dir" ? "New folder" : "New file"} width="w-[380px]">
  <form
    onsubmit={(e) => {
      e.preventDefault();
      createItem();
    }}
  >
    <Input bind:value={newName} placeholder={creating === "dir" ? "Folder name" : "File name"} autofocus />
  </form>
  {#snippet footer()}
    <Button variant="ghost" onclick={() => (creating = null)}>Cancel</Button>
    <Button variant="primary" disabled={!newName.trim()} onclick={createItem}>Create</Button>
  {/snippet}
</Dialog>
