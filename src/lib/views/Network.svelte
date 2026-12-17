<script lang="ts">
  import { untrack } from "svelte";
  import { Plus, Trash2, ArrowUp, ArrowDown, Eye, EyeOff, Copy, Globe, TriangleAlert } from "@lucide/svelte";
  import { app } from "../state.svelte";
  import { api } from "../api";
  import type { ForwardingMode, NetworkMember, NetworkView, ServerConfig } from "../types";
  import Button from "../ui/Button.svelte";
  import IconButton from "../ui/IconButton.svelte";
  import Input from "../ui/Input.svelte";
  import Select from "../ui/Select.svelte";
  import Switch from "../ui/Switch.svelte";
  import Segmented from "../ui/Segmented.svelte";
  import Row from "../ui/Row.svelte";
  import KindIcon from "../components/KindIcon.svelte";
  import StatusDot from "../components/StatusDot.svelte";

  let { server }: { server: ServerConfig } = $props();

  let view = $state<NetworkView | null>(null);
  let members = $state<NetworkMember[]>([]);
  let forwarding = $state<ForwardingMode>("modern");
  let manageBackends = $state(true);
  let port = $state<number | null>(null);
  let saving = $state(false);
  let warnings = $state<string[]>([]);
  let secret = $state<string | null>(null);
  let addId = $state("");
  let extName = $state("");
  let extAddress = $state("");

  const isVelocity = $derived(server.kind === "velocity");
  const candidates = $derived(
    app.servers.filter((s) => !app.kindInfo(s.kind)?.proxy && !members.some((m) => m.serverId === s.id)),
  );
  const snapshot = $derived(JSON.stringify({ members, forwarding, manageBackends }));
  let saved = $state("");
  const dirty = $derived(view !== null && snapshot !== saved);

  async function load() {
    try {
      const v = await api.network(server.id);
      view = v;
      members = v.settings.members.map((m) => ({ ...m }));
      forwarding = v.settings.forwarding;
      manageBackends = v.settings.manageBackends;
      port = v.port;
      saved = JSON.stringify({ members, forwarding, manageBackends });
      secret = null;
    } catch (e) {
      app.fail(e);
    }
  }

  $effect(() => {
    void server.id;
    untrack(() => {
      warnings = [];
      load();
    });
  });

  function slug(name: string) {
    const s = name.toLowerCase().replace(/[^a-z0-9_-]+/g, "-").replace(/^-+|-+$/g, "");
    let out = s || "server";
    let n = 2;
    while (members.some((m) => m.name === out)) out = `${s}-${n++}`;
    return out;
  }

  function addServer(id: string) {
    const s = app.servers.find((x) => x.id === id);
    if (!s) return;
    members = [...members, { name: slug(s.name), serverId: s.id, address: null }];
    addId = "";
  }

  function addExternal() {
    if (!extName.trim() || !extAddress.trim()) return;
    members = [...members, { name: slug(extName), serverId: null, address: extAddress.trim() }];
    extName = "";
    extAddress = "";
  }

  function move(i: number, d: number) {
    const next = [...members];
    [next[i], next[i + d]] = [next[i + d], next[i]];
    members = next;
  }

  async function apply() {
    saving = true;
    try {
      warnings = await api.setNetwork(server.id, { members, forwarding, manageBackends });
      await load();
      const running = members.some((m) => m.serverId && app.runtimes[m.serverId]?.status === "running");
      const proxyRunning = app.runtimes[server.id]?.status === "running";
      app.toast("success", running || proxyRunning ? "Network saved. Restart the proxy and its servers to apply." : "Network saved");
    } catch (e) {
      app.fail(e);
    } finally {
      saving = false;
    }
  }

  async function savePort() {
    if (!port || port === view?.port) return;
    try {
      await api.setProxyPort(server.id, port);
      await load();
    } catch (e) {
      app.fail(e);
    }
  }

  async function toggleSecret() {
    if (secret) return (secret = null);
    try {
      secret = await api.forwardingSecret(server.id);
    } catch (e) {
      app.fail(e);
    }
  }

  function memberView(m: NetworkMember) {
    return view?.members.find((v) => v.name === m.name && v.serverId === m.serverId);
  }
</script>

<div class="h-full overflow-y-auto">
  <div class="mx-auto max-w-[760px] px-6 py-5">
    <div class="mb-2 flex items-center justify-between">
      <span class="text-[12px] text-fg-3">Servers, in the order players are sent to them</span>
    </div>
    <div class="overflow-hidden rounded-md border border-line">
      {#each members as m, i (m.name + (m.serverId ?? m.address))}
        {@const s = m.serverId ? app.servers.find((x) => x.id === m.serverId) : null}
        {@const rt = m.serverId ? app.runtimes[m.serverId] : null}
        <div class="flex h-12 items-center gap-3 border-b border-line bg-surface px-3 last:border-b-0">
          {#if s}
            <KindIcon kind={s.kind} class="size-6" />
          {:else}
            <span class="inline-flex size-6 items-center justify-center rounded bg-surface-3 text-fg-3"><Globe class="size-3.5" /></span>
          {/if}
          <div class="w-[150px] shrink-0">
            <Input
              value={m.name}
              class="h-7"
              aria-label="Name on the proxy"
              onchange={(e) => (members[i].name = (e.currentTarget as HTMLInputElement).value.trim())}
            />
          </div>
          <div class="min-w-0 flex-1 text-[12px]">
            {#if s}
              <div class="flex items-center gap-1.5 truncate">
                <StatusDot status={rt?.status ?? "stopped"} />
                <span class="truncate text-fg">{s.name}</span>
                <span class="text-fg-3">{s.version}</span>
              </div>
              <div class="truncate text-[11px] text-fg-3">{memberView(m)?.address ?? ""}</div>
            {:else if s === undefined && m.serverId}
              <span class="text-err">Server was removed</span>
            {:else}
              <Input value={m.address ?? ""} class="h-7 font-mono" aria-label="Address" onchange={(e) => (members[i].address = (e.currentTarget as HTMLInputElement).value.trim())} />
            {/if}
          </div>
          {#if i === 0}<span class="shrink-0 rounded-sm border border-accent/30 px-1.5 text-[10.5px] text-accent">Default</span>{/if}
          <div class="flex shrink-0">
            <IconButton size="sm" label="Move up" disabled={i === 0} onclick={() => move(i, -1)}><ArrowUp /></IconButton>
            <IconButton size="sm" label="Move down" disabled={i === members.length - 1} onclick={() => move(i, 1)}><ArrowDown /></IconButton>
            <IconButton size="sm" label="Remove from network" onclick={() => (members = members.filter((_, j) => j !== i))}><Trash2 /></IconButton>
          </div>
        </div>
      {:else}
        <div class="px-4 py-8 text-center text-[12px] text-fg-3">Add servers to route players through this proxy</div>
      {/each}
    </div>

    <div class="mt-3 flex flex-wrap items-center gap-2">
      <div class="w-[260px]">
        <Select
          bind:value={addId}
          placeholder={candidates.length ? "Add a Knife server" : "No other servers to add"}
          disabled={!candidates.length}
          items={candidates.map((s) => ({ value: s.id, label: `${s.name}`, hint: `${app.kindInfo(s.kind)?.name ?? s.kind} ${s.version}` }))}
          onchange={addServer}
        />
      </div>
      <span class="text-[12px] text-fg-3">or</span>
      <Input bind:value={extName} placeholder="Name" class="w-[120px]" />
      <Input bind:value={extAddress} placeholder="host:port" class="w-[160px] font-mono" />
      <Button size="md" disabled={!extName.trim() || !extAddress.trim()} onclick={addExternal}><Plus /> Add address</Button>
    </div>

    {#if view?.external.length}
      <div class="mt-3 text-[11.5px] text-fg-3">
        Kept from the proxy configuration: {view.external.map((e) => `${e.name} (${e.address})`).join(", ")}
      </div>
    {/if}

    <div class="mt-6 rounded-md border border-line bg-surface px-4">
      <Row label="Player forwarding" help={forwarding === "modern" ? "Secure forwarding with a shared secret. Requires Paper 1.13+ or a forwarding mod." : forwarding === "legacy" ? "BungeeCord-style forwarding. Works with Spigot and Paper. Keep backends unreachable from the internet." : "Backends see players as offline. Not recommended."}>
        <Segmented
          bind:value={forwarding}
          items={isVelocity
            ? [
                { value: "modern", label: "Modern" },
                { value: "legacy", label: "Legacy" },
                { value: "none", label: "None" },
              ]
            : [
                { value: "legacy", label: "Enabled" },
                { value: "none", label: "Disabled" },
              ]}
        />
      </Row>
      <Row label="Configure backend servers" help="Sets online mode, forwarding and binds Knife servers to this computer so they are only reachable through the proxy.">
        <Switch bind:checked={manageBackends} label="Configure backend servers" />
      </Row>
      <Row label="Proxy port">
        <div class="w-[110px]">
          <Input type="number" min="1" max="65535" bind:value={port} onblur={savePort} onkeydown={(e) => e.key === "Enter" && savePort()} />
        </div>
      </Row>
      {#if isVelocity && view?.hasSecret}
        <Row label="Forwarding secret" help="Backends that are not managed by Knife need this value in their forwarding configuration.">
          <div class="flex items-center gap-1">
            {#if secret}<code class="selectable max-w-[220px] truncate rounded bg-surface-2 px-2 py-1 font-mono text-[11.5px]">{secret}</code>{/if}
            <IconButton size="sm" label={secret ? "Hide" : "Reveal"} onclick={toggleSecret}>{#if secret}<EyeOff />{:else}<Eye />{/if}</IconButton>
            {#if secret}
              <IconButton size="sm" label="Copy" onclick={() => navigator.clipboard.writeText(secret!)}><Copy /></IconButton>
            {/if}
          </div>
        </Row>
      {/if}
    </div>

    {#each warnings as w (w)}
      <div class="mt-3 flex gap-2 rounded border border-warn/30 bg-warn/[0.07] px-3 py-2 text-[12px] text-fg-2">
        <TriangleAlert class="mt-px size-3.5 shrink-0 text-warn" />{w}
      </div>
    {/each}

    <div class="mt-5 flex justify-end gap-2">
      {#if dirty}<Button variant="ghost" onclick={load}>Discard</Button>{/if}
      <Button variant="primary" disabled={!dirty} loading={saving} onclick={apply}>Apply</Button>
    </div>
  </div>
</div>
