<script lang="ts">
  import { UserPlus, X, Shield, ShieldOff, Ban, LogOut, Gamepad2, MoreHorizontal, ListPlus } from "@lucide/svelte";
  import { app } from "../state.svelte";
  import { api } from "../api";
  import type { ListEntry, ListKind, PlayersView, ServerConfig } from "../types";
  import Segmented from "../ui/Segmented.svelte";
  import Input from "../ui/Input.svelte";
  import Button from "../ui/Button.svelte";
  import IconButton from "../ui/IconButton.svelte";
  import Switch from "../ui/Switch.svelte";
  import Menu, { type MenuItem } from "../ui/Menu.svelte";
  import { confirm } from "../ui/confirm.svelte";
  import { relative } from "../format";

  let { server }: { server: ServerConfig } = $props();

  type Tab = "online" | "ops" | "whitelist" | "bans";
  let tab = $state<Tab>("online");
  let data = $state<PlayersView | null>(null);
  let name = $state("");
  let reason = $state("");
  let banIp = $state(false);
  let adding = $state(false);
  const proxy = $derived(app.kindInfo(server.kind)?.proxy ?? false);
  const rt = $derived(app.runtimes[server.id]);
  const online = $derived(rt?.players ?? []);
  const running = $derived(rt?.status === "running");

  async function load() {
    try {
      data = await api.players(server.id);
    } catch (e) {
      app.fail(e);
    }
  }

  $effect(() => {
    void server.id;
    void app.playersRev[server.id];
    void rt?.status;
    load();
  });

  const isOp = (n: string) => data?.ops.some((o) => o.name?.toLowerCase() === n.toLowerCase()) ?? false;
  const isWhitelisted = (n: string) => data?.whitelist.some((o) => o.name?.toLowerCase() === n.toLowerCase()) ?? false;

  async function change(list: ListKind, add: boolean, key: string, why?: string) {
    try {
      await api.changePlayerList(server.id, list, add, key, why ?? null);
      if (!running) await load();
    } catch (e) {
      app.fail(e);
    }
  }

  async function addEntry() {
    const key = name.trim();
    if (!key) return;
    adding = true;
    const list: ListKind = tab === "ops" ? "ops" : tab === "whitelist" ? "whitelist" : banIp ? "bannedIps" : "bannedPlayers";
    await change(list, true, key, tab === "bans" ? reason : undefined);
    adding = false;
    name = "";
    reason = "";
  }

  async function kick(player: string) {
    try {
      await api.playerAction(server.id, player, { type: "kick" });
    } catch (e) {
      app.fail(e);
    }
  }

  async function ban(player: string) {
    const r = await confirm({ title: `Ban ${player}?`, body: `${player} is disconnected and cannot join again until unbanned.`, confirm: "Ban", danger: true });
    if (r.ok) change("bannedPlayers", true, player);
  }

  function menu(player: string): MenuItem[] {
    const gm = (mode: string) => () => api.playerAction(server.id, player, { type: "gamemode", mode }).catch((e) => app.fail(e));
    return [
      { label: "Survival", icon: Gamepad2, onSelect: gm("survival") },
      { label: "Creative", icon: Gamepad2, onSelect: gm("creative") },
      { label: "Adventure", icon: Gamepad2, onSelect: gm("adventure") },
      { label: "Spectator", icon: Gamepad2, onSelect: gm("spectator") },
      "separator",
      isWhitelisted(player)
        ? { label: "Remove from whitelist", icon: X, onSelect: () => change("whitelist", false, player) }
        : { label: "Add to whitelist", icon: ListPlus, onSelect: () => change("whitelist", true, player) },
      "separator",
      { label: "Kick", icon: LogOut, onSelect: () => kick(player) },
      { label: "Ban", icon: Ban, onSelect: () => ban(player), danger: true },
    ];
  }

  async function setWhitelist(on: boolean) {
    try {
      await api.updateProperties(server.id, { "white-list": on ? "true" : "false" });
      if (running) await api.sendCommand(server.id, on ? "whitelist on" : "whitelist off");
      await load();
    } catch (e) {
      app.fail(e);
    }
  }

  const tabs = $derived(
    proxy
      ? [{ value: "online" as Tab, label: `Online${online.length ? ` (${online.length})` : ""}` }]
      : [
          { value: "online" as Tab, label: `Online${online.length ? ` (${online.length})` : ""}` },
          { value: "ops" as Tab, label: "Operators" },
          { value: "whitelist" as Tab, label: "Whitelist" },
          { value: "bans" as Tab, label: "Bans" },
        ],
  );

  const listRows = $derived.by<{ entry: ListEntry; list: ListKind }[]>(() => {
    if (!data) return [];
    if (tab === "ops") return data.ops.map((entry) => ({ entry, list: "ops" }));
    if (tab === "whitelist") return data.whitelist.map((entry) => ({ entry, list: "whitelist" }));
    if (tab === "bans")
      return [...data.banned.map((entry) => ({ entry, list: "bannedPlayers" as ListKind })), ...data.bannedIps.map((entry) => ({ entry, list: "bannedIps" as ListKind }))];
    return [];
  });
</script>

<div class="flex h-full min-h-0 flex-col">
  <div class="flex h-12 shrink-0 items-center gap-3 border-b border-line px-5">
    <Segmented bind:value={tab} items={tabs} />
    {#if tab === "whitelist" && data}
      <label class="ml-2 flex items-center gap-2 text-[12px] text-fg-2">
        <Switch checked={data.whitelistEnabled} label="Whitelist enabled" onchange={setWhitelist} />
        Only whitelisted players can join
      </label>
    {/if}
    {#if !running && tab !== "online"}
      <span class="ml-auto text-[11.5px] text-fg-3">Changes are written to the server files</span>
    {/if}
  </div>

  {#if tab !== "online" && !proxy}
    <form
      class="flex shrink-0 items-center gap-2 border-b border-line px-5 py-3"
      onsubmit={(e) => {
        e.preventDefault();
        addEntry();
      }}
    >
      <div class="w-[220px]">
        <Input bind:value={name} placeholder={tab === "bans" && banIp ? "IP address" : "Player name"} list="known-players" />
      </div>
      {#if tab === "bans"}
        <Input bind:value={reason} placeholder="Reason (optional)" />
        <label class="flex shrink-0 items-center gap-1.5 text-[12px] text-fg-2">
          <input type="checkbox" bind:checked={banIp} class="accent-[var(--accent)]" /> IP ban
        </label>
      {/if}
      <Button type="submit" variant="primary" loading={adding} disabled={!name.trim()}>
        <UserPlus />{tab === "ops" ? "Make operator" : tab === "whitelist" ? "Add" : "Ban"}
      </Button>
      <datalist id="known-players">
        {#each data?.known ?? [] as k (k.uuid)}<option value={k.name}></option>{/each}
      </datalist>
    </form>
  {/if}

  <div class="min-h-0 flex-1 overflow-y-auto">
    {#if tab === "online"}
      {#if !running}
        <div class="flex h-full items-center justify-center text-[12.5px] text-fg-3">Start the server to see who is online</div>
      {:else if online.length === 0}
        <div class="flex h-full items-center justify-center text-[12.5px] text-fg-3">Nobody is online</div>
      {:else}
        {#each online as p (p)}
          <div class="group flex h-12 items-center gap-3 border-b border-line px-5 hover:bg-surface-2">
            <span class="inline-flex size-7 items-center justify-center rounded bg-surface-3 text-[11px] font-semibold text-fg-2">{p.slice(0, 2).toUpperCase()}</span>
            <span class="flex-1 text-[12.5px]">{p}</span>
            {#if isOp(p)}<span class="rounded-sm border border-accent/30 px-1.5 text-[10.5px] text-accent">OP</span>{/if}
            {#if !proxy}
              <div class="flex items-center gap-1 opacity-70 group-hover:opacity-100">
                {#if isOp(p)}
                  <Button size="sm" variant="ghost" onclick={() => change("ops", false, p)}><ShieldOff /> Remove operator</Button>
                {:else}
                  <Button size="sm" variant="ghost" onclick={() => change("ops", true, p)}><Shield /> Make operator</Button>
                {/if}
                <Button size="sm" variant="ghost" onclick={() => kick(p)}><LogOut /> Kick</Button>
                <Menu items={menu(p)}>
                  {#snippet trigger(props)}
                    <IconButton {...props} label="More actions"><MoreHorizontal /></IconButton>
                  {/snippet}
                </Menu>
              </div>
            {/if}
          </div>
        {/each}
      {/if}
    {:else if listRows.length === 0}
      <div class="flex h-full items-center justify-center text-[12.5px] text-fg-3">
        {tab === "ops" ? "No operators" : tab === "whitelist" ? "The whitelist is empty" : "Nobody is banned"}
      </div>
    {:else}
      {#each listRows as { entry, list } (list + (entry.uuid ?? entry.ip ?? entry.name))}
        <div class="group flex min-h-12 items-center gap-3 border-b border-line px-5 py-2 hover:bg-surface-2">
          <span class="inline-flex size-7 shrink-0 items-center justify-center rounded bg-surface-3 text-[11px] font-semibold text-fg-2">
            {(entry.name ?? entry.ip ?? "?").slice(0, 2).toUpperCase()}
          </span>
          <div class="min-w-0 flex-1">
            <div class="selectable text-[12.5px]">{entry.name ?? entry.ip}</div>
            <div class="truncate text-[11px] text-fg-3">
              {#if list === "ops"}Level {entry.level ?? 4}{/if}
              {#if list === "bannedPlayers" || list === "bannedIps"}
                {list === "bannedIps" ? "IP ban" : "Banned"}{entry.reason ? ` · ${entry.reason}` : ""}{entry.created ? ` · ${relative(entry.created.replace(" ", "T").replace(/ ([+-]\d{2})(\d{2})$/, "$1:$2"))}` : ""}
              {/if}
              {#if list === "whitelist" && entry.uuid}<span class="selectable font-mono">{entry.uuid}</span>{/if}
            </div>
          </div>
          {#if online.includes(entry.name ?? "")}<span class="text-[11px] text-ok">online</span>{/if}
          <Button size="sm" variant="ghost" class="opacity-70 group-hover:opacity-100" onclick={() => change(list, false, entry.name ?? entry.ip ?? "")}>
            {list === "ops" ? "Remove" : list === "whitelist" ? "Remove" : "Unban"}
          </Button>
        </div>
      {/each}
    {/if}
  </div>
</div>
