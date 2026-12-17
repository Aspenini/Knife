<script lang="ts">
  import { Play, Square, RotateCw, Skull, Copy as CopyIcon } from "@lucide/svelte";
  import { app, type ViewName } from "../state.svelte";
  import { api } from "../api";
  import Button from "../ui/Button.svelte";
  import IconButton from "../ui/IconButton.svelte";
  import StatusDot from "./StatusDot.svelte";
  import KindIcon from "./KindIcon.svelte";
  import { bytes, duration } from "../format";
  import { confirm } from "../ui/confirm.svelte";
  import type { ServerConfig } from "../types";
  import { onMount } from "svelte";

  let { server }: { server: ServerConfig } = $props();

  const rt = $derived(app.runtimes[server.id]);
  const status = $derived(rt?.status ?? "stopped");
  const stats = $derived(app.stats[server.id]);
  const info = $derived(app.kindInfo(server.kind));
  const active = $derived(status === "running" || status === "starting" || status === "stopping");
  const busy = $derived(Object.values(app.tasks).some((t) => t.serverId === server.id && t.state === "running"));
  let now = $state(Date.now());
  let address = $state<string | null>(null);
  let pending = $state(false);

  onMount(() => {
    const t = setInterval(() => (now = Date.now()), 1000);
    return () => clearInterval(t);
  });

  $effect(() => {
    const id = server.id;
    void status;
    api.overview(id).then((o) => (address = o.address)).catch(() => (address = null));
  });

  const tabs = $derived.by(() => {
    const t: { value: ViewName; label: string }[] = [{ value: "console", label: "Console" }];
    if (info?.proxy) t.push({ value: "network", label: "Network" });
    t.push({ value: "players", label: "Players" });
    if (info?.content) t.push({ value: "content", label: info.content === "mods" ? "Mods" : "Plugins" });
    if (!info?.proxy) t.push({ value: "worlds", label: "Worlds" });
    t.push({ value: "backups", label: "Backups" }, { value: "files", label: "Files" }, { value: "settings", label: "Settings" });
    return t;
  });

  async function act(fn: () => Promise<void>) {
    pending = true;
    try {
      await fn();
    } finally {
      pending = false;
    }
  }

  async function kill() {
    const r = await confirm({
      title: "Force stop?",
      body: "The process is terminated immediately. Unsaved world changes since the last autosave are lost.",
      confirm: "Force stop",
      danger: true,
    });
    if (r.ok) api.kill(server.id).catch((e) => app.fail(e));
  }

  function copyAddress() {
    if (!address) return;
    navigator.clipboard.writeText(address);
    app.toast("info", `Copied ${address}`);
  }

  const statusLabel = $derived(
    { stopped: "Stopped", starting: "Starting", running: "Running", stopping: "Stopping", crashed: "Crashed" }[status],
  );
</script>

<div class="shrink-0 border-b border-line bg-surface">
  <div class="flex h-14 items-center gap-3 px-5">
    <KindIcon kind={server.kind} class="size-8 text-[12px]" />
    <div class="min-w-0">
      <div class="flex items-center gap-2">
        <h1 class="truncate text-[14px] font-semibold">{server.name}</h1>
      </div>
      <div class="flex items-center gap-1.5 text-[11.5px] text-fg-3">
        <StatusDot {status} />
        <span class={status === "crashed" ? "text-err" : status === "running" ? "text-ok" : ""}>{statusLabel}</span>
        <span>·</span>
        <span>{info?.name} {server.version === "latest" ? "" : server.version}</span>
        {#if address}
          <span>·</span>
          <button class="group inline-flex items-center gap-1 hover:text-fg" title="Copy address" onclick={copyAddress}>
            {address}<CopyIcon class="size-3 opacity-0 group-hover:opacity-100" />
          </button>
        {/if}
      </div>
    </div>

    <div class="ml-auto flex items-center gap-5">
      {#if active && rt}
        <div class="flex items-center gap-5 text-[11.5px] tabular-nums">
          <div class="text-right">
            <div class="text-fg-3">Players</div>
            <div class="font-medium">{rt.playerCount ?? rt.players.length}{rt.maxPlayers ? ` / ${rt.maxPlayers}` : ""}</div>
          </div>
          <div class="w-[52px] text-right">
            <div class="text-fg-3">CPU</div>
            <div class="font-medium">{stats ? `${stats.cpu.toFixed(0)}%` : "–"}</div>
          </div>
          <div class="w-[64px] text-right">
            <div class="text-fg-3">Memory</div>
            <div class="font-medium">{stats ? bytes(stats.memoryBytes) : "–"}</div>
          </div>
          <div class="w-[56px] text-right">
            <div class="text-fg-3">Uptime</div>
            <div class="font-medium">{rt.startedAt ? duration(now - new Date(rt.startedAt).getTime()) : "–"}</div>
          </div>
        </div>
      {/if}

      <div class="flex items-center gap-1.5">
        {#if active}
          {#if status === "stopping"}
            <IconButton label="Force stop" onclick={kill}><Skull /></IconButton>
          {/if}
          <Button size="md" variant="secondary" disabled={status === "stopping" || pending} onclick={() => act(() => app.restart(server.id))}>
            <RotateCw /> Restart
          </Button>
          <Button size="md" variant="secondary" disabled={status === "stopping"} onclick={() => act(() => app.stop(server.id))}>
            <Square /> Stop
          </Button>
        {:else}
          <Button size="md" variant="primary" class="min-w-[84px]" loading={pending} disabled={busy} onclick={() => act(() => app.start(server.id))}>
            {#if !pending}<Play />{/if} Start
          </Button>
        {/if}
      </div>
    </div>
  </div>

  <nav class="flex h-9 items-end gap-0.5 px-4">
    {#each tabs as t (t.value)}
      <button
        onclick={() => (app.view = t.value)}
        class="relative h-9 px-2.5 text-[12.5px] transition-colors duration-100 {app.view === t.value ? 'text-fg' : 'text-fg-3 hover:text-fg-2'}"
      >
        {t.label}
        {#if app.view === t.value}<span class="absolute right-2 bottom-0 left-2 h-[2px] rounded-full bg-accent"></span>{/if}
      </button>
    {/each}
  </nav>
</div>
