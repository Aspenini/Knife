<script lang="ts">
  import { untrack } from "svelte";
  import { ExternalLink } from "@lucide/svelte";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { app } from "../state.svelte";
  import { api } from "../api";
  import type { KindInfo, ServerKind } from "../types";
  import Dialog from "../ui/Dialog.svelte";
  import Button from "../ui/Button.svelte";
  import Input from "../ui/Input.svelte";
  import SearchSelect from "../ui/SearchSelect.svelte";
  import KindIcon from "../components/KindIcon.svelte";
  import Segmented from "../ui/Segmented.svelte";
  import ModpackForm from "./ModpackForm.svelte";
  import { memory } from "../format";

  let open = $state(true);
  let mode = $state<"server" | "modpack">(app.createMode);
  let modpackForm: ModpackForm | undefined = $state();
  let modpackReady = $state(false);
  let modpackBusy = $state(false);

  function modpackDone(serverId: string) {
    close();
    app.select(serverId);
    app.view = "console";
  }
  let kind = $state<ServerKind>("paper");
  let name = $state("");
  let nameTouched = $state(false);
  let version = $state("");
  let versions = $state<{ value: string; label: string; dim?: boolean }[]>([]);
  let loadingVersions = $state(false);
  let loader = $state("");
  let loaders = $state<{ value: string; label: string; hint?: string }[]>([]);
  let loadingLoaders = $state(false);
  let memoryMb = $state(app.settings?.defaultMemoryMb ?? 4096);
  let port = $state<number | null>(null);
  let eula = $state(false);
  let creating = $state(false);
  let error = $state<string | null>(null);

  const info = $derived(app.kindInfo(kind));
  const totalMb = $derived(Math.floor((app.info?.totalMemory ?? 8 * 1024 ** 3) / 1024 / 1024));
  const maxMb = $derived(Math.max(1024, Math.floor((totalMb * 0.85) / 512) * 512));
  const groups = $derived([
    { title: "Servers", items: app.kinds.filter((k) => !k.proxy && !k.legacy) },
    { title: "Proxies", items: app.kinds.filter((k) => k.proxy && !k.legacy) },
    { title: "Legacy", items: app.kinds.filter((k) => k.legacy) },
  ]);
  const nameTaken = $derived(app.servers.some((s) => s.name.toLowerCase() === name.trim().toLowerCase()));
  const canCreate = $derived(
    !!name.trim() && !nameTaken && !!version && (!info?.hasLoaderVersions || !!loader) && (info?.eula === false || eula) && !creating,
  );

  function defaultName(k: KindInfo | undefined, v: string) {
    const base = k ? `${k.name}${v && v !== "latest" ? ` ${v}` : ""}` : "Server";
    let n = base;
    let i = 2;
    while (app.servers.some((s) => s.name.toLowerCase() === n.toLowerCase())) n = `${base} (${i++})`;
    return n;
  }

  // Load versions whenever the type changes.
  $effect(() => {
    const k = kind;
    untrack(() => {
      version = "";
      versions = [];
      loader = "";
      loaders = [];
      loadingVersions = true;
      memoryMb = app.kindInfo(k)?.proxy ? 1024 : (app.settings?.defaultMemoryMb ?? 4096);
    });
    api.suggestPort(k).then((p) => (port = p)).catch(() => {});
    api
      .gameVersions(k)
      .then((list) => {
        if (k !== kind) return;
        const shown = list.filter((v) => v.stable || app.settings?.showSnapshots);
        versions = shown.map((v) => ({ value: v.id, label: v.id, dim: !v.stable }));
        version = (list.find((v) => v.stable) ?? list[0])?.id ?? "";
      })
      .catch((e) => {
        if (k === kind) error = e.message;
      })
      .finally(() => {
        if (k === kind) loadingVersions = false;
      });
  });

  $effect(() => {
    const k = kind;
    const v = version;
    if (!v || !app.kindInfo(k)?.hasLoaderVersions) return;
    untrack(() => {
      loadingLoaders = true;
      loader = "";
    });
    api
      .loaderVersions(k, v)
      .then((l) => {
        if (k !== kind || v !== version) return;
        loaders = l.map((x) => ({ value: x.id, label: x.id, hint: x.recommended ? "recommended" : x.stable ? "" : "beta" }));
        loader = (l.find((x) => x.recommended) ?? l.find((x) => x.stable) ?? l[0])?.id ?? "";
      })
      .catch((e) => app.fail(e))
      .finally(() => (loadingLoaders = false));
  });

  $effect(() => {
    const k = info;
    const v = version;
    if (!nameTouched) untrack(() => (name = defaultName(k, v)));
  });

  async function create() {
    if (!canCreate) return;
    creating = true;
    error = null;
    try {
      const [serverId, taskId] = await api.createServer({
        name: name.trim(),
        kind,
        version,
        loader: info?.hasLoaderVersions ? loader : null,
        memoryMb,
        port,
        acceptEula: eula,
      });
      close();
      const t = await app.waitTask(taskId);
      if (t.state === "completed") {
        app.select(serverId);
        app.view = "console";
      }
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
      creating = false;
    }
  }

  function close() {
    open = false;
    app.dialog = null;
  }
</script>

<Dialog bind:open title="New server" width="w-[640px]" onclose={() => (app.dialog = null)}>
  <div class="mb-4">
    <Segmented
      bind:value={mode}
      items={[
        { value: "server", label: "Server" },
        { value: "modpack", label: "Import modpack" },
      ]}
    />
  </div>
  {#if mode === "modpack"}
    <ModpackForm bind:this={modpackForm} bind:ready={modpackReady} bind:busy={modpackBusy} onfinished={modpackDone} />
  {:else}
  <div class="space-y-5">
    {#each groups as g (g.title)}
      {#if g.items.length}
        <div>
          <div class="mb-1.5 text-[11.5px] text-fg-3">{g.title}</div>
          <div class="grid grid-cols-3 gap-1.5">
            {#each g.items as k (k.kind)}
              <button
                onclick={() => (kind = k.kind)}
                class="flex items-start gap-2.5 rounded border p-2.5 text-left transition-colors duration-100 {kind === k.kind
                  ? 'border-accent bg-accent-soft'
                  : 'border-line bg-surface-2 hover:border-line-strong'}"
              >
                <KindIcon kind={k.kind} class="size-7 shrink-0" />
                <div class="min-w-0">
                  <div class="text-[12.5px] font-medium">{k.name}</div>
                  <div class="line-clamp-2 text-[11px] leading-snug text-fg-3">{k.description}</div>
                </div>
              </button>
            {/each}
          </div>
        </div>
      {/if}
    {/each}

    <div class="grid grid-cols-2 gap-x-4 gap-y-3">
      <label class="block">
        <span class="mb-1 block text-[12px] text-fg-3">Name</span>
        <Input bind:value={name} invalid={nameTaken} oninput={() => (nameTouched = true)} />
      </label>
      <div>
        <span class="mb-1 block text-[12px] text-fg-3">{kind === "bungeecord" ? "Build" : info?.proxy || info?.java === false ? "Version" : "Minecraft version"}</span>
        <SearchSelect bind:value={version} items={versions} loading={loadingVersions} placeholder="Select a version" disabled={kind === "bungeecord"} />
      </div>
      {#if info?.hasLoaderVersions}
        <div>
          <span class="mb-1 block text-[12px] text-fg-3">{kind === "fabric" ? "Fabric loader" : `${info.name} version`}</span>
          <SearchSelect bind:value={loader} items={loaders} loading={loadingLoaders} placeholder="Select" />
        </div>
      {/if}
      <label class="block">
        <span class="mb-1 block text-[12px] text-fg-3">Port</span>
        <Input type="number" min="1" max="65535" bind:value={port} />
      </label>
      {#if info?.java ?? true}
        <div class="col-span-2">
          <div class="mb-1 flex justify-between text-[12px]">
            <span class="text-fg-3">Memory</span>
            <span class="tabular-nums">{memory(memoryMb)}</span>
          </div>
          <input type="range" min="512" max={maxMb} step="512" bind:value={memoryMb} class="w-full accent-[var(--accent)]" />
        </div>
      {/if}
    </div>

    {#if kind === "spigot"}
      <div class="text-[12px] text-fg-3">Spigot is compiled from source with BuildTools on first setup. This takes a few minutes.</div>
    {/if}

    {#if kind === "pumpkin"}
      <div class="text-[12px] text-fg-3">
        Pumpkin is a native server in early development: it needs no Java, but many vanilla features are missing and Java plugins and mods do not
        run on it. Knife downloads the release for this computer from
        <button type="button" class="inline-flex items-center gap-0.5 text-accent hover:underline" onclick={() => openUrl("https://github.com/Pumpkin-MC/Pumpkin")}>
          Pumpkin's GitHub <ExternalLink class="size-3" />
        </button>
        and verifies its checksum.
      </div>
    {/if}

    {#if info?.eula !== false}
      <label class="flex cursor-pointer items-start gap-2.5 rounded border border-line bg-surface-2 p-3 text-[12.5px]">
        <input type="checkbox" bind:checked={eula} class="mt-0.5 accent-[var(--accent)]" />
        <span class="text-fg-2">
          I agree to the
          <button type="button" class="inline-flex items-center gap-0.5 text-accent hover:underline" onclick={() => openUrl("https://aka.ms/MinecraftEULA")}>
            Minecraft End User License Agreement <ExternalLink class="size-3" />
          </button>
          . Servers cannot start until it is accepted.
        </span>
      </label>
    {/if}

    {#if error}<div class="text-[12px] text-err">{error}</div>{/if}
  </div>
  {/if}
  {#snippet footer()}
    {#if mode === "modpack"}
      {#if modpackBusy}
        <Button variant="ghost" onclick={() => modpackForm?.cancel()}>Cancel installation</Button>
        <Button onclick={close}>Continue in background</Button>
      {:else}
        <Button variant="ghost" onclick={close}>Cancel</Button>
        <Button variant="primary" disabled={!modpackReady} onclick={() => modpackForm?.install()}>Install modpack</Button>
      {/if}
    {:else}
      <Button variant="ghost" onclick={close}>Cancel</Button>
      <Button variant="primary" disabled={!canCreate} loading={creating} onclick={create}>Create server</Button>
    {/if}
  {/snippet}
</Dialog>
