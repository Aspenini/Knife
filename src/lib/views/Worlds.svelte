<script lang="ts">
  import {
    Plus,
    Globe,
    Lock,
    Sprout,
    Copy,
    MoreHorizontal,
    FolderOpen,
    Pencil,
    Trash2,
    Archive,
    CircleCheck,
    SlidersHorizontal,
    Dices,
  } from "@lucide/svelte";
  import { revealItemInDir } from "@tauri-apps/plugin-opener";
  import { app } from "../state.svelte";
  import { api, errorText } from "../api";
  import type { GameRulesView, Generation, ServerConfig, WorldInfo, WorldsView } from "../types";
  import Button from "../ui/Button.svelte";
  import IconButton from "../ui/IconButton.svelte";
  import Input from "../ui/Input.svelte";
  import Select from "../ui/Select.svelte";
  import Switch from "../ui/Switch.svelte";
  import Row from "../ui/Row.svelte";
  import Dialog from "../ui/Dialog.svelte";
  import Menu, { type MenuItem } from "../ui/Menu.svelte";
  import { confirm } from "../ui/confirm.svelte";
  import NewWorld from "../dialogs/NewWorld.svelte";
  import { bytes, relative } from "../format";

  let { server }: { server: ServerConfig } = $props();

  let view = $state<WorldsView | null>(null);
  let selected = $state<string | null>(null);
  let adding = $state(false);
  const status = $derived(app.runtimes[server.id]?.status ?? "stopped");
  const stopped = $derived(status === "stopped" || status === "crashed");
  const world = $derived(view?.worlds.find((w) => w.name === selected) ?? null);
  const finished = $derived(Object.values(app.tasks).filter((t) => t.serverId === server.id && t.state === "completed").length);

  async function load() {
    try {
      const v = await api.worlds(server.id);
      view = v;
      if (!selected || !v.worlds.some((w) => w.name === selected)) selected = v.active;
    } catch (e) {
      app.fail(e);
    }
  }

  $effect(() => {
    void server.id;
    void status;
    void finished;
    load();
  });

  function updated(v: WorldsView | null, name?: string) {
    if (v) view = v;
    else load();
    if (name) selected = name;
  }

  // ---- actions --------------------------------------------------------------

  async function makeActive(w: WorldInfo) {
    try {
      updated(await api.setActiveWorld(server.id, w.name));
      app.toast("success", w.generated ? `${w.name} loads on the next start` : `${w.name} is generated on the next start`);
    } catch (e) {
      app.fail(e);
    }
  }

  let renaming = $state(false);
  let newName = $state("");
  let renameError = $state<string | null>(null);
  async function rename() {
    if (!world) return;
    try {
      const target = newName.trim();
      updated(await api.renameWorld(server.id, world.name, target), target);
      renaming = false;
    } catch (e) {
      renameError = errorText(e);
    }
  }

  async function remove(w: WorldInfo) {
    const folders = w.folders.length > 1 ? ` (${w.folders.join(", ")})` : "";
    const r = await confirm({
      title: `Delete ${w.name}?`,
      body: w.generated
        ? `The world's folders${folders} are moved to the trash.${w.active ? " This is the active world: the server generates a new one with the same name on its next start." : ""}`
        : "This world has not been generated yet. Its settings are discarded.",
      confirm: "Delete",
      danger: true,
    });
    if (!r.ok) return;
    try {
      updated(await api.deleteWorld(server.id, w.name));
    } catch (e) {
      app.fail(e);
    }
  }

  async function backUp(w: WorldInfo) {
    try {
      const id = await api.createBackup(server.id, { scope: { type: "worlds", names: [w.name] }, note: "" });
      const t = await app.waitTask(id);
      if (t.state === "completed") app.toast("success", `Backed up ${w.name}`, "See the Backups tab.");
    } catch (e) {
      app.fail(e);
    }
  }

  function copy(text: string, what: string) {
    navigator.clipboard.writeText(text);
    app.toast("info", `Copied ${what}`);
  }

  function menu(w: WorldInfo): MenuItem[] {
    return [
      { label: "Rename", icon: Pencil, disabled: !stopped, onSelect: () => ((newName = w.name), (renameError = null), (renaming = true)) },
      { label: "Show in folder", icon: FolderOpen, disabled: !w.generated, onSelect: () => revealItemInDir(`${server.path}/${w.name}`) },
      "separator",
      { label: "Delete", icon: Trash2, danger: true, disabled: !stopped, onSelect: () => remove(w) },
    ];
  }

  // ---- pending generation edits -----------------------------------------------

  let genDraft = $state<Generation | null>(null);
  let savingGen = $state(false);
  $effect(() => {
    // A fresh copy whenever another world is selected or the data reloads.
    genDraft = world && !world.generated && world.generation ? { ...world.generation } : null;
  });
  const genDirty = $derived(!!genDraft && !!world?.generation && JSON.stringify(genDraft) !== JSON.stringify(world.generation));
  async function saveGeneration() {
    if (!world || !genDraft) return;
    savingGen = true;
    try {
      updated(await api.updatePendingWorld(server.id, world.name, $state.snapshot(genDraft)));
      app.toast("success", "Generation settings saved");
    } catch (e) {
      app.fail(e);
    } finally {
      savingGen = false;
    }
  }
  function randomSeed() {
    if (!genDraft) return;
    const a = new BigInt64Array(1);
    crypto.getRandomValues(a);
    genDraft.seed = a[0].toString();
  }

  // ---- game rules (per world) -------------------------------------------------

  let rules = $state<GameRulesView | null>(null);
  let ruleEdits = $state<Record<string, string>>({});
  let ruleFilter = $state("");
  async function loadRules(name: string) {
    try {
      rules = await api.worldGameRules(server.id, name);
      ruleEdits = {};
    } catch (e) {
      rules = null;
      app.fail(e);
    }
  }
  $effect(() => {
    const w = world;
    void status;
    if (w?.generated) loadRules(w.name);
    else rules = null;
  });
  async function applyRules() {
    if (!world) return;
    try {
      await api.setWorldGameRules(server.id, world.name, ruleEdits);
      app.toast("success", "Game rules updated");
      if (rules?.running) {
        for (const [k, v] of Object.entries(ruleEdits)) {
          const r = rules.rules.find((x) => x.name === k);
          if (r) r.value = v;
        }
        ruleEdits = {};
      } else await loadRules(world.name);
    } catch (e) {
      app.fail(e);
    }
  }
  const filteredRules = $derived(
    (rules?.rules ?? []).filter((r) => !ruleFilter || r.label.toLowerCase().includes(ruleFilter.toLowerCase()) || r.name.toLowerCase().includes(ruleFilter.toLowerCase())),
  );

  // ---- display helpers --------------------------------------------------------

  function typeLabel(v: string) {
    return view?.levelTypes.find((t) => t.value === v || t.value.replace("minecraft:", "") === v.replace("minecraft:", ""))?.label ?? v.replace("minecraft:", "");
  }
  function dimLabel(d: string) {
    return { "minecraft:overworld": "Overworld", "minecraft:the_nether": "Nether", "minecraft:the_end": "End" }[d] ?? d.replace("minecraft:", "");
  }
  const cap = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);
</script>

<div class="flex h-full min-h-0">
  <!-- World list -->
  <aside class="flex w-[248px] shrink-0 flex-col border-r border-line">
    <div class="flex h-11 shrink-0 items-center justify-between border-b border-line pr-2 pl-4">
      <span class="text-[12px] text-fg-3">{view ? `${view.worlds.length} world${view.worlds.length === 1 ? "" : "s"}` : ""}</span>
      <Button size="sm" onclick={() => (adding = true)} disabled={!view}><Plus /> Add world</Button>
    </div>
    <div class="min-h-0 flex-1 space-y-1 overflow-y-auto p-2">
      {#each view?.worlds ?? [] as w (w.name)}
        <button
          onclick={() => (selected = w.name)}
          class="group w-full rounded-md border px-3 py-2 text-left transition-colors duration-100 {selected === w.name
            ? 'border-line-strong bg-surface-3'
            : 'border-transparent hover:bg-surface-2'}"
        >
          <div class="flex items-center gap-2">
            <Globe class="size-3.5 shrink-0 {w.active ? 'text-accent' : 'text-fg-3'}" />
            <span class="min-w-0 flex-1 truncate text-[12.5px] {selected === w.name ? 'text-fg' : 'text-fg-2'}">{w.name}</span>
            {#if w.active}
              <span class="rounded bg-accent-soft px-1.5 py-px text-[10.5px] font-medium text-accent">Active</span>
            {/if}
          </div>
          <div class="mt-0.5 flex items-center gap-1.5 pl-5.5 text-[11px] text-fg-3">
            {#if w.generated}
              <span class="tabular-nums">{bytes(w.size)}</span>
              {#if w.lastPlayed}<span>·</span><span>{relative(w.lastPlayed)}</span>{/if}
              {#if w.generation?.hardcore}<span>·</span><span class="text-err">Hardcore</span>{/if}
            {:else}
              <span class="rounded border border-dashed border-line-strong px-1 text-[10.5px]">Not generated</span>
            {/if}
          </div>
        </button>
      {/each}
    </div>
  </aside>

  <!-- Detail -->
  <div class="relative flex min-w-0 flex-1 flex-col">
    {#if !view}
      <div class="p-8 text-fg-3">Loading...</div>
    {:else if world}
      <div class="min-h-0 flex-1 overflow-y-auto">
        <div class="anim-fade mx-auto max-w-[720px] px-8 py-6">
          <!-- Header -->
          <div class="flex items-start gap-3">
            <div class="min-w-0 flex-1">
              <div class="flex items-center gap-2">
                <h2 class="truncate text-[16px] font-semibold">{world.name}</h2>
                {#if world.active}
                  <span class="flex items-center gap-1 rounded bg-accent-soft px-1.5 py-0.5 text-[11px] font-medium text-accent"><CircleCheck class="size-3" /> Active</span>
                {/if}
              </div>
              <p class="mt-0.5 text-[12px] text-fg-3">
                {#if world.active}
                  The server loads this world{status === "running" ? " (running now)" : ""}.
                {:else if world.generated}
                  Kept on disk. Make it active to play it.
                {:else}
                  Generated the first time the server loads it.
                {/if}
              </p>
            </div>
            {#if !world.active}
              <Button variant="primary" size="sm" disabled={!stopped} title={stopped ? undefined : "Stop the server first"} onclick={() => makeActive(world!)}>
                <CircleCheck /> Make active
              </Button>
            {/if}
            {#if world.generated}
              <Button size="sm" onclick={() => backUp(world!)}><Archive /> Back up</Button>
            {/if}
            <Menu items={menu(world)}>
              {#snippet trigger(props)}
                <IconButton {...props} label="More"><MoreHorizontal /></IconButton>
              {/snippet}
            </Menu>
          </div>
          {#if !stopped && !world.active}
            <p class="mt-2 text-[11.5px] text-warn">Stop the server to switch to, rename or delete this world.</p>
          {/if}

          <!-- Generation: fixed once the world exists -->
          {#if world.generated && world.generation}
            {@const g = world.generation}
            <section class="mt-6 rounded-md border border-line bg-surface-2/60">
              <div class="flex items-center gap-2 border-b border-line px-4 py-2.5">
                <Lock class="size-3.5 text-fg-3" />
                <span class="text-[12.5px] font-medium">Generation</span>
                <span class="text-[11.5px] text-fg-3">Fixed when the world was created</span>
              </div>
              <dl class="grid grid-cols-[140px_1fr] gap-x-4 gap-y-2.5 px-4 py-3 text-[12.5px]">
                <dt class="text-fg-3">Seed</dt>
                <dd class="flex min-w-0 items-center gap-1.5">
                  <span class="truncate font-mono text-[12px] text-fg-2 select-all">{g.seed}</span>
                  <IconButton size="sm" label="Copy seed" onclick={() => copy(g.seed, "seed")}><Copy /></IconButton>
                </dd>
                <dt class="text-fg-3">World type</dt>
                <dd class="text-fg-2">{typeLabel(g.levelType)}</dd>
                <dt class="text-fg-3">Structures</dt>
                <dd class="text-fg-2">{g.structures ? "Generated" : "None"}</dd>
                <dt class="text-fg-3">Hardcore</dt>
                <dd class={g.hardcore ? "text-err" : "text-fg-2"}>{g.hardcore ? "Yes" : "No"}</dd>
              </dl>
            </section>
          {:else if genDraft}
            <section class="mt-6 rounded-md border border-dashed border-accent/50 bg-accent-soft/40">
              <div class="flex items-center gap-2 border-b border-dashed border-accent/30 px-4 py-2.5">
                <Sprout class="size-3.5 text-accent" />
                <span class="text-[12.5px] font-medium">Generation</span>
                <span class="text-[11.5px] text-fg-3">Used when the server first loads this world, then fixed</span>
              </div>
              <div class="px-4 pb-1">
                <Row label="Seed" help="Empty picks a random seed.">
                  <Input bind:value={genDraft.seed} placeholder="Random" class="font-mono" />
                  <IconButton label="Random seed" onclick={randomSeed}><Dices /></IconButton>
                </Row>
                <Row label="World type">
                  <Select bind:value={genDraft.levelType} items={view.levelTypes.some((t) => t.value === genDraft!.levelType) ? view.levelTypes : [...view.levelTypes, { value: genDraft.levelType, label: genDraft.levelType }]} />
                </Row>
                <Row label="Generate structures">
                  <Switch bind:checked={genDraft.structures} label="Generate structures" />
                </Row>
                <Row label="Hardcore" help="Players are banned when they die.">
                  <Switch bind:checked={genDraft.hardcore} label="Hardcore" />
                </Row>
                {#if genDraft.levelType.includes("flat") || genDraft.generatorSettings}
                  <Row label="Generator settings" help="Advanced: JSON layers for flat worlds." stacked>
                    <Input bind:value={genDraft.generatorSettings} class="font-mono text-[11.5px]" placeholder="Default" />
                  </Row>
                {/if}
              </div>
              {#if genDirty}
                <div class="flex justify-end gap-2 px-4 pb-3">
                  <Button size="sm" variant="ghost" onclick={() => (genDraft = { ...world!.generation! })}>Discard</Button>
                  <Button size="sm" variant="primary" loading={savingGen} onclick={saveGeneration}>Save</Button>
                </div>
              {/if}
            </section>
          {/if}

          <!-- Details read from the world -->
          {#if world.generated}
            <section class="mt-6">
              <h3 class="mb-1 text-[12.5px] font-medium">Details</h3>
              <dl class="grid grid-cols-[140px_1fr] gap-x-4 gap-y-2 text-[12.5px]">
                {#if world.minecraftVersion}<dt class="text-fg-3">Last saved by</dt><dd class="text-fg-2">Minecraft {world.minecraftVersion}</dd>{/if}
                {#if world.difficulty}<dt class="text-fg-3">Difficulty</dt><dd class="text-fg-2">{cap(world.difficulty)}</dd>{/if}
                {#if world.spawn}<dt class="text-fg-3">Spawn</dt><dd class="font-mono text-[12px] text-fg-2">{world.spawn.join(", ")}</dd>{/if}
                {#if world.dimensions.length}<dt class="text-fg-3">Dimensions</dt><dd class="text-fg-2">{world.dimensions.map(dimLabel).join(", ")}</dd>{/if}
                <dt class="text-fg-3">Size</dt><dd class="text-fg-2 tabular-nums">{bytes(world.size)}</dd>
                {#if world.lastPlayed}<dt class="text-fg-3">Last played</dt><dd class="text-fg-2">{new Date(world.lastPlayed).toLocaleString()}</dd>{/if}
                {#if world.created}<dt class="text-fg-3">Created</dt><dd class="text-fg-2">{new Date(world.created).toLocaleDateString()}</dd>{/if}
                <dt class="text-fg-3">Folders</dt><dd class="font-mono text-[11.5px] text-fg-2">{world.folders.join(", ")}</dd>
              </dl>
            </section>
          {/if}

          <!-- Game rules: can change any time -->
          <section class="mt-6">
            <div class="mb-1 flex items-center gap-2">
              <SlidersHorizontal class="size-3.5 text-fg-3" />
              <h3 class="text-[12.5px] font-medium">Game rules</h3>
              <span class="text-[11.5px] text-fg-3">Can be changed at any time</span>
            </div>
            {#if !world.generated}
              <div class="rounded border border-line bg-surface-2 px-4 py-5 text-center text-[12px] text-fg-3">
                Game rules can be edited once the server has generated this world.
              </div>
            {:else if !rules}
              <div class="text-[12px] text-fg-3">Loading...</div>
            {:else if !rules.available}
              <div class="rounded border border-line bg-surface-2 px-4 py-5 text-center text-[12px] text-fg-3">No game rules found in this world.</div>
            {:else}
              <div class="mt-2 mb-1"><Input bind:value={ruleFilter} placeholder="Filter game rules" /></div>
              {#if world.active && !stopped && !rules.running}
                <p class="mb-1 text-[11.5px] text-warn">Wait for the server to finish starting.</p>
              {/if}
              {#each filteredRules as r (r.name)}
                {@const v = ruleEdits[r.name] ?? r.value}
                <Row label={r.label} help={r.name}>
                  {#if r.boolean}
                    <Switch checked={v === "true"} label={r.label} onchange={(c) => (ruleEdits[r.name] = c ? "true" : "false")} />
                  {:else}
                    <Input value={v} oninput={(e) => (ruleEdits[r.name] = (e.target as HTMLInputElement).value)} class="w-[120px] text-right tabular-nums" />
                  {/if}
                </Row>
              {/each}
            {/if}
          </section>
        </div>
      </div>

      {#if Object.keys(ruleEdits).length}
        <div class="anim-up flex h-12 shrink-0 items-center justify-end gap-2 border-t border-line bg-surface px-5">
          <span class="mr-auto text-[12px] text-fg-3">{rules?.running ? "Applied now with /gamerule" : "Saved to the world's files"}</span>
          <Button variant="ghost" onclick={() => (ruleEdits = {})}>Discard</Button>
          <Button variant="primary" disabled={world.active && !stopped && !rules?.running} onclick={applyRules}>Apply</Button>
        </div>
      {/if}
    {/if}
  </div>
</div>

{#if view}
  <NewWorld bind:open={adding} serverId={server.id} {view} ondone={(v, name) => updated(v, name)} />
{/if}

<Dialog bind:open={renaming} title="Rename world" width="w-[400px]">
  <Row label="New name" stacked>
    <Input bind:value={newName} onkeydown={(e) => e.key === "Enter" && rename()} />
  </Row>
  {#if world && world.folders.length > 1}
    <p class="mt-2 text-[11.5px] text-fg-3">Its other dimension folders are renamed to match.</p>
  {/if}
  {#if renameError}<p class="mt-2 text-[12px] text-err">{renameError}</p>{/if}
  {#snippet footer()}
    <Button variant="ghost" onclick={() => (renaming = false)}>Cancel</Button>
    <Button variant="primary" disabled={!newName.trim()} onclick={rename}>Rename</Button>
  {/snippet}
</Dialog>
