<script lang="ts">
  import { open as openDialog } from "@tauri-apps/plugin-dialog";
  import { Dices, FolderOpen, FileArchive, Sprout } from "@lucide/svelte";
  import { app } from "../state.svelte";
  import { api, errorText } from "../api";
  import type { Generation, WorldsView } from "../types";
  import Dialog from "../ui/Dialog.svelte";
  import Segmented from "../ui/Segmented.svelte";
  import Row from "../ui/Row.svelte";
  import Input from "../ui/Input.svelte";
  import Select from "../ui/Select.svelte";
  import Switch from "../ui/Switch.svelte";
  import Button from "../ui/Button.svelte";

  let {
    open = $bindable(false),
    serverId,
    view,
    ondone,
  }: { open?: boolean; serverId: string; view: WorldsView; ondone: (v: WorldsView | null, selected: string) => void } = $props();

  type Mode = "create" | "import";
  let mode = $state<Mode>("create");
  let name = $state("");
  let gen = $state<Generation>({ seed: "", levelType: "", structures: true, hardcore: false, generatorSettings: "" });
  let activate = $state(false);
  let source = $state<string | null>(null);
  let busy = $state(false);
  let error = $state<string | null>(null);

  // Reset each time the dialog opens.
  $effect(() => {
    if (open) {
      mode = "create";
      name = suggestName();
      gen = { ...view.defaults };
      activate = !view.running;
      source = null;
      error = null;
    }
  });

  function suggestName() {
    const taken = new Set(view.worlds.map((w) => w.name.toLowerCase()));
    for (let i = 2; ; i++) if (!taken.has(`world${i}`)) return `world${i}`;
  }

  const flat = $derived(gen.levelType.includes("flat"));
  const typeItems = $derived(
    view.levelTypes.some((t) => t.value === gen.levelType) || !gen.levelType
      ? view.levelTypes
      : [...view.levelTypes, { value: gen.levelType, label: gen.levelType }],
  );

  function randomSeed() {
    const a = new BigInt64Array(1);
    crypto.getRandomValues(a);
    gen.seed = a[0].toString();
  }

  async function pick(directory: boolean) {
    const r = await openDialog(directory ? { directory: true } : { filters: [{ name: "World archive", extensions: ["zip"] }] });
    if (!r || Array.isArray(r)) return;
    source = r;
    const base = r.split(/[\\/]/).pop() ?? "";
    const stem = directory ? base : base.replace(/\.zip$/i, "");
    if (stem && !view.worlds.some((w) => w.name.toLowerCase() === stem.toLowerCase())) name = stem.replace(/[^A-Za-z0-9 _\-.()]/g, "_");
  }

  async function submit() {
    busy = true;
    error = null;
    try {
      if (mode === "create") {
        const v = await api.createWorld(serverId, { name: name.trim(), generation: $state.snapshot(gen), activate: activate && !view.running });
        open = false;
        app.toast("success", activate && !view.running ? `${name.trim()} is now the active world. It is generated on the next start.` : `${name.trim()} added`);
        ondone(v, name.trim());
      } else if (source) {
        const taskId = await api.importWorld(serverId, source, name.trim() || null);
        open = false;
        const t = await app.waitTask(taskId);
        if (t.state === "completed") {
          app.toast("success", `Imported ${name.trim()}`);
          ondone(null, name.trim());
        }
      }
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }
</script>

<Dialog bind:open title="Add a world" width="w-[540px]">
  <div class="mb-4">
    <Segmented
      bind:value={mode}
      items={[
        { value: "create", label: "Create new" },
        { value: "import", label: "Import existing" },
      ]}
    />
  </div>

  <Row label="Name" help="The world's folder name inside the server.">
    <Input bind:value={name} placeholder="world2" />
  </Row>

  {#if mode === "create"}
    <!-- Generation settings are fixed once the world exists, so they are grouped
         and marked as such, apart from anything that can change later. -->
    <div class="mt-3 rounded-md border border-dashed border-accent/50 bg-accent-soft/40 px-3.5 pt-2.5 pb-1">
      <div class="flex items-center gap-2 text-[12px] font-medium text-fg">
        <Sprout class="size-3.5 text-accent" /> Generation
      </div>
      <div class="mb-1 text-[11.5px] text-fg-3">Used once, when the server first loads this world. They cannot be changed afterwards.</div>
      <Row label="Seed" help="Empty picks a random seed.">
        <Input bind:value={gen.seed} placeholder="Random" class="font-mono" />
        <Button size="sm" variant="ghost" onclick={randomSeed} title="Random seed"><Dices /></Button>
      </Row>
      <Row label="World type">
        <Select bind:value={gen.levelType} items={typeItems} />
      </Row>
      <Row label="Generate structures" help="Villages, temples, strongholds and so on.">
        <Switch bind:checked={gen.structures} label="Generate structures" />
      </Row>
      <Row label="Hardcore" help="Players are banned when they die.">
        <Switch bind:checked={gen.hardcore} label="Hardcore" />
      </Row>
      {#if flat || gen.generatorSettings}
        <Row label="Generator settings" help="Advanced: JSON layers for flat worlds. Empty uses the default." stacked>
          <Input bind:value={gen.generatorSettings} class="font-mono text-[11.5px]" placeholder={'{"layers":[...],"biome":"minecraft:plains"}'} />
        </Row>
      {/if}
    </div>
  {:else}
    <Row label="Source" help="A world folder (with level.dat inside) or a .zip of one, e.g. a singleplayer save or a backup.">
      <Button size="sm" onclick={() => pick(true)}><FolderOpen /> Folder</Button>
      <Button size="sm" onclick={() => pick(false)}><FileArchive /> Zip</Button>
    </Row>
    {#if source}
      <div class="truncate rounded bg-surface-2 px-2.5 py-1.5 font-mono text-[11px] text-fg-2" title={source}>{source}</div>
    {/if}
    <p class="mt-3 text-[11.5px] text-fg-3">The original is copied, not moved. Singleplayer worlds keep their seed, terrain and game rules.</p>
  {/if}

  {#if mode === "create"}
    <Row label="Make it the active world" help={view.running ? "Stop the server to switch worlds." : "The server loads it on the next start."}>
      <Switch bind:checked={activate} disabled={view.running} label="Make it the active world" />
    </Row>
  {/if}

  {#if error}<p class="mt-3 text-[12px] text-err">{error}</p>{/if}

  {#snippet footer()}
    <Button variant="ghost" onclick={() => (open = false)}>Cancel</Button>
    <Button variant="primary" loading={busy} disabled={!name.trim() || (mode === "import" && !source)} onclick={submit}>
      {mode === "create" ? "Create world" : "Import"}
    </Button>
  {/snippet}
</Dialog>
