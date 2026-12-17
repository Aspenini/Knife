<script lang="ts">
  import { untrack } from "svelte";
  import { open as openDialog } from "@tauri-apps/plugin-dialog";
  import { Plus, Trash2, ImageUp, RefreshCw, Hash, FolderOpen } from "@lucide/svelte";
  import { revealItemInDir } from "@tauri-apps/plugin-opener";
  import { app } from "../state.svelte";
  import { api } from "../api";
  import type { Field, GameRulesView, JavaRuntime, Overview, PropertiesView, ScheduleEntry, ServerConfig } from "../types";
  import PropField from "../components/PropField.svelte";
  import Row from "../ui/Row.svelte";
  import Input from "../ui/Input.svelte";
  import Switch from "../ui/Switch.svelte";
  import Select from "../ui/Select.svelte";
  import SearchSelect from "../ui/SearchSelect.svelte";
  import Button from "../ui/Button.svelte";
  import IconButton from "../ui/IconButton.svelte";
  import { confirm } from "../ui/confirm.svelte";
  import { memory, bytes, pad2 } from "../format";

  let { server }: { server: ServerConfig } = $props();

  type Page = "general" | "world" | "gamerules" | "players" | "network" | "resourcePack" | "java" | "automation" | "software" | "advanced";
  const info = $derived(app.kindInfo(server.kind));
  const proxy = $derived(info?.proxy ?? false);
  const pages = $derived.by(() => {
    const p: { value: Page; label: string }[] = [];
    if (!proxy)
      p.push(
        { value: "general", label: "General" },
        { value: "world", label: "World" },
        { value: "gamerules", label: "Game rules" },
        { value: "players", label: "Players" },
      );
    p.push({ value: "network", label: "Network" });
    if (!proxy) p.push({ value: "resourcePack", label: "Resource pack" });
    p.push(
      { value: "java", label: "Java & memory" },
      { value: "automation", label: "Automation" },
      { value: "software", label: "Software" },
      { value: "advanced", label: "Advanced" },
    );
    return p;
  });
  let page = $state<Page>("general");
  $effect(() => {
    if (!pages.some((p) => p.value === page)) page = pages[0].value;
  });

  // ---- server.properties --------------------------------------------------
  let propsView = $state<PropertiesView | null>(null);
  let edits = $state<Record<string, string>>({});
  let saving = $state(false);
  let overview = $state<Overview | null>(null);
  let icon = $state<string | null>(null);

  async function loadProps() {
    if (proxy) {
      propsView = null;
      return;
    }
    try {
      propsView = await api.properties(server.id);
      edits = {};
    } catch (e) {
      app.fail(e);
    }
  }

  async function loadOverview() {
    overview = await api.overview(server.id).catch(() => null);
    icon = await api.icon(server.id).catch(() => null);
  }

  $effect(() => {
    void server.id;
    loadProps();
    loadOverview();
    loadJvm();
  });

  function value(f: Field): string {
    return edits[f.key] ?? propsView?.values[f.key] ?? f.default;
  }

  function fieldsFor(section: Field["section"]): Field[] {
    return propsView?.fields.filter((f) => f.section === section) ?? [];
  }

  const dirtyProps = $derived(Object.keys(edits).filter((k) => edits[k] !== (propsView?.values[k] ?? propsView?.fields.find((f) => f.key === k)?.default)));

  async function saveProps() {
    saving = true;
    try {
      const changes: Record<string, string> = {};
      for (const k of dirtyProps) changes[k] = edits[k];
      const values = await api.updateProperties(server.id, changes);
      if (propsView) propsView.values = values;
      edits = {};
      const rt = app.runtimes[server.id];
      app.toast("success", rt && rt.status !== "stopped" && rt.status !== "crashed" ? "Saved. Restart the server to apply." : "Settings saved");
      loadOverview();
    } catch (e) {
      app.fail(e);
    } finally {
      saving = false;
    }
  }

  // ---- icon -----------------------------------------------------------------
  async function pickIcon() {
    const file = await openDialog({ filters: [{ name: "Images", extensions: ["png", "jpg", "jpeg", "gif", "webp", "bmp"] }] });
    if (!file) return;
    try {
      await api.setIcon(server.id, file as string);
      icon = await api.icon(server.id);
    } catch (e) {
      app.fail(e);
    }
  }

  // ---- game rules -----------------------------------------------------------
  let rules = $state<GameRulesView | null>(null);
  let ruleEdits = $state<Record<string, string>>({});
  let ruleFilter = $state("");
  async function loadRules() {
    try {
      rules = await api.gameRules(server.id);
      ruleEdits = {};
    } catch (e) {
      app.fail(e);
    }
  }
  $effect(() => {
    if (page === "gamerules") {
      void server.id;
      void app.runtimes[server.id]?.status;
      loadRules();
    }
  });
  async function applyRules() {
    try {
      await api.setGameRules(server.id, ruleEdits);
      app.toast("success", "Game rules updated");
      if (rules?.running) {
        for (const [k, v] of Object.entries(ruleEdits)) {
          const r = rules.rules.find((x) => x.name === k);
          if (r) r.value = v;
        }
        ruleEdits = {};
      } else await loadRules();
    } catch (e) {
      app.fail(e);
    }
  }

  // ---- resource pack sha1 ---------------------------------------------------
  let hashing = $state(false);
  async function computeSha1() {
    const url = value(propsView!.fields.find((f) => f.key === "resource-pack")!);
    if (!url) return app.toast("error", "Enter the resource pack URL first");
    hashing = true;
    try {
      edits["resource-pack-sha1"] = await api.resourcePackSha1(url);
    } catch (e) {
      app.fail(e);
    } finally {
      hashing = false;
    }
  }

  // ---- proxy port -----------------------------------------------------------
  let proxyPort = $state("");
  $effect(() => {
    if (proxy && overview?.port) proxyPort = String(overview.port);
  });
  async function saveProxyPort() {
    try {
      await api.setProxyPort(server.id, Number(proxyPort));
      app.toast("success", "Port saved");
      loadOverview();
    } catch (e) {
      app.fail(e);
    }
  }

  // ---- java & memory ----------------------------------------------------------
  let runtimes = $state<JavaRuntime[]>([]);
  let jvm = $state(untrack(() => structuredClone($state.snapshot(server.jvm))));
  let jvmArgs = $state("");
  let serverArgs = $state("");
  let autoStart = $state(false);
  let restartOnCrash = $state(false);
  let schedule = $state<ScheduleEntry[]>([]);

  function loadJvm() {
    jvm = structuredClone($state.snapshot(server.jvm));
    jvmArgs = server.jvm.extraArgs.join(" ");
    serverArgs = server.serverArgs.join(" ");
    autoStart = server.autoStart;
    restartOnCrash = server.restartOnCrash;
    schedule = structuredClone($state.snapshot(server.schedule));
    api.javaRuntimes().then((r) => (runtimes = r));
  }

  const totalMb = $derived(Math.floor((app.info?.totalMemory ?? 0) / 1048576) || 16384);
  const maxSlider = $derived(Math.max(1024, Math.floor((totalMb * 0.85) / 256) * 256));
  const javaValue = $derived(jvm.java.mode === "auto" ? "auto" : jvm.java.path);
  const javaItems = $derived([
    { value: "auto", label: "Automatic", hint: overview?.java ? `Java ${overview.java.major}` : overview?.javaRequirement ? `needs ${overview.javaRequirement.min}` : "" },
    ...runtimes.map((r) => ({ value: r.path, label: `Java ${r.version}`, hint: r.managed ? "Knife" : (r.vendor ?? "") })),
    ...(jvm.java.mode === "custom" && !runtimes.some((r) => jvm.java.mode === "custom" && r.path === jvm.java.path)
      ? [{ value: jvm.java.path, label: jvm.java.path }]
      : []),
  ]);

  function splitArgs(s: string): string[] {
    return s.match(/(?:[^\s"]+|"[^"]*")+/g)?.map((a) => a.replace(/^"(.*)"$/, "$1")) ?? [];
  }

  const dirtyServer = $derived(
    JSON.stringify($state.snapshot(jvm)) !==
      JSON.stringify({ ...server.jvm, extraArgs: jvm.extraArgs }) ||
      jvmArgs !== server.jvm.extraArgs.join(" ") ||
      serverArgs !== server.serverArgs.join(" ") ||
      autoStart !== server.autoStart ||
      restartOnCrash !== server.restartOnCrash ||
      JSON.stringify($state.snapshot(schedule)) !== JSON.stringify(server.schedule),
  );

  async function saveServer() {
    saving = true;
    try {
      await api.updateServer(server.id, {
        jvm: { ...$state.snapshot(jvm), extraArgs: splitArgs(jvmArgs) },
        serverArgs: splitArgs(serverArgs),
        autoStart,
        restartOnCrash,
        schedule: $state.snapshot(schedule),
      });
      app.toast("success", "Settings saved");
      loadOverview();
    } catch (e) {
      app.fail(e);
    } finally {
      saving = false;
    }
  }

  async function browseJava() {
    const file = await openDialog({ title: "Select the java executable" });
    if (file) jvm.java = { mode: "custom", path: file as string };
  }

  // ---- software -----------------------------------------------------------------
  let versions = $state<{ value: string; label: string; dim?: boolean }[]>([]);
  let loaders = $state<{ value: string; label: string; hint?: string }[]>([]);
  let newVersion = $state("");
  let newLoader = $state("");
  let loadingVersions = $state(false);

  $effect(() => {
    if (page !== "software" || server.kind === "bungeecord") return;
    loadingVersions = true;
    newVersion = server.version;
    api
      .gameVersions(server.kind)
      .then((v) => (versions = v.filter((x) => x.stable || app.settings?.showSnapshots || x.id === server.version).map((x) => ({ value: x.id, label: x.id, dim: !x.stable }))))
      .catch((e) => app.fail(e))
      .finally(() => (loadingVersions = false));
  });

  $effect(() => {
    if (page !== "software" || !info?.hasLoaderVersions || !newVersion) return;
    api.loaderVersions(server.kind, newVersion).then((l) => {
      loaders = l.map((x) => ({ value: x.id, label: x.id, hint: x.recommended ? "recommended" : x.stable ? "" : "beta" }));
      newLoader = newVersion === server.version && server.build ? server.build : (l.find((x) => x.recommended) ?? l[0])?.id ?? "";
    });
  });

  async function changeSoftware() {
    const downgrade = newVersion !== server.version;
    const r = await confirm({
      title: newVersion === server.version ? "Reinstall server software?" : `Switch to ${newVersion}?`,
      body: downgrade
        ? "The server software is replaced. Worlds are kept, but changing versions can make a world or its plugins incompatible. Back up the world folder first if unsure."
        : "The server software is downloaded again and replaced. Worlds, settings and plugins are kept.",
      confirm: "Continue",
    });
    if (!r.ok) return;
    try {
      await api.changeSoftware(server.id, newVersion, info?.hasLoaderVersions ? newLoader || null : null);
    } catch (e) {
      app.fail(e);
    }
  }

  async function removeServer() {
    const r = await confirm({
      title: `Remove ${server.name}?`,
      body: "The server is removed from Knife. Its folder stays on disk unless you choose to move it to the trash.",
      confirm: "Remove",
      danger: true,
      option: "Also move the server folder to the trash",
    });
    if (r.ok) api.deleteServer(server.id, r.option).catch((e) => app.fail(e));
  }

  function addSchedule() {
    schedule.push({ id: crypto.randomUUID(), enabled: true, action: "restart", hour: 4, minute: 0 });
  }

  const dirty = $derived(dirtyProps.length > 0 || dirtyServer);
  const filteredRules = $derived(
    (rules?.rules ?? []).filter((r) => !ruleFilter || r.label.toLowerCase().includes(ruleFilter.toLowerCase()) || r.name.toLowerCase().includes(ruleFilter.toLowerCase())),
  );
</script>

<div class="flex h-full min-h-0">
  <nav class="w-[176px] shrink-0 space-y-px overflow-y-auto border-r border-line p-2">
    {#each pages as p (p.value)}
      <button
        onclick={() => (page = p.value)}
        class="flex h-7 w-full items-center rounded px-2.5 text-left text-[12.5px] transition-colors duration-100 {page === p.value
          ? 'bg-surface-3 text-fg'
          : 'text-fg-3 hover:bg-surface-2 hover:text-fg-2'}">{p.label}</button
      >
    {/each}
  </nav>

  <div class="relative flex min-w-0 flex-1 flex-col">
    <div class="min-h-0 flex-1 overflow-y-auto">
      <div class="anim-fade mx-auto max-w-[720px] px-8 py-6" >
        {#if ["general", "world", "players", "resourcePack"].includes(page) || (page === "network" && !proxy)}
          {#if !propsView}
            <div class="text-fg-3">Loading...</div>
          {:else}
            {#if !propsView.exists}
              <div class="mb-4 rounded border border-line bg-surface-2 px-3 py-2 text-[12px] text-fg-2">
                The server creates its full configuration on first start. Values set here are used when it does.
              </div>
            {/if}
            {#if page === "general"}
              <Row label="Server icon" help="Shown in the multiplayer server list. Any image is resized to 64×64.">
                {#if icon}<img src={icon} alt="" class="size-10 rounded border border-line [image-rendering:pixelated]" />{/if}
                <Button size="sm" onclick={pickIcon}><ImageUp /> {icon ? "Change" : "Choose image"}</Button>
                {#if icon}
                  <IconButton label="Remove icon" onclick={async () => { await api.removeIcon(server.id); icon = null; }}><Trash2 /></IconButton>
                {/if}
              </Row>
            {/if}
            {#each fieldsFor(page as Field["section"]) as f (f.key)}
              <PropField field={f} bind:value={() => value(f), (v) => (edits[f.key] = v)} />
            {/each}
            {#if page === "resourcePack"}
              <div class="mt-3 flex justify-end">
                <Button size="sm" loading={hashing} onclick={computeSha1}><Hash /> Compute SHA-1 from URL</Button>
              </div>
            {/if}
          {/if}
        {:else if page === "network" && proxy}
          <Row label="Port" help="Players connect to the proxy on this port.">
            <Input bind:value={proxyPort} class="w-[120px] text-right tabular-nums" />
            <Button size="sm" disabled={proxyPort === String(overview?.port ?? "")} onclick={saveProxyPort}>Save</Button>
          </Row>
          <p class="mt-4 text-[12px] text-fg-3">Backend servers and forwarding are configured in the Network tab.</p>
        {:else if page === "gamerules"}
          {#if !rules}
            <div class="text-fg-3">Loading...</div>
          {:else if !rules.available}
            <div class="rounded border border-line bg-surface-2 px-4 py-6 text-center text-[12.5px] text-fg-2">
              Game rules appear here once the world "{rules.world}" has been generated. Start the server once.
            </div>
          {:else}
            <div class="mb-2 flex items-center gap-2">
              <Input bind:value={ruleFilter} placeholder="Filter game rules" />
            </div>
            {#if !rules.running && app.runtimes[server.id]?.status && app.runtimes[server.id]?.status !== "stopped" && app.runtimes[server.id]?.status !== "crashed"}
              <p class="mb-2 text-[12px] text-warn">Wait for the server to finish starting.</p>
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
        {:else if page === "java"}
          <Row label="Memory" help="Maximum memory the server may use. Leave room for your operating system.">
            <div class="flex w-full items-center gap-3">
              <input
                type="range"
                min="512"
                max={maxSlider}
                step="256"
                bind:value={jvm.maxMemoryMb}
                class="h-1 flex-1 accent-[var(--accent)]"
              />
              <span class="w-[62px] text-right text-[12.5px] tabular-nums">{memory(jvm.maxMemoryMb)}</span>
            </div>
          </Row>
          <Row label="Initial memory" help="Memory reserved at startup.">
            <Select
              value={String(jvm.minMemoryMb)}
              items={[512, 1024, 2048, 4096, 8192].filter((m) => m <= jvm.maxMemoryMb).map((m) => ({ value: String(m), label: memory(m) }))}
              onchange={(v) => (jvm.minMemoryMb = Number(v))}
            />
          </Row>
          <Row label="Java runtime" help={overview?.javaRequirement ? `This version needs Java ${overview.javaRequirement.min}${overview.javaRequirement.max && overview.javaRequirement.max !== overview.javaRequirement.min ? `–${overview.javaRequirement.max}` : overview.javaRequirement.max ? "" : " or newer"}.` : null}>
            <Select value={javaValue} items={javaItems} onchange={(v) => (jvm.java = v === "auto" ? { mode: "auto" } : { mode: "custom", path: v })} />
            <IconButton label="Browse for Java" onclick={browseJava}><FolderOpen /></IconButton>
          </Row>
          <Row label="Optimized garbage collection" help="Recommended G1 settings that reduce lag spikes.">
            <Switch bind:checked={jvm.optimizedFlags} label="Optimized garbage collection" />
          </Row>
          <Row label="Additional JVM arguments" help="Advanced. Separated by spaces." stacked>
            <Input bind:value={jvmArgs} class="font-mono" placeholder="-Dexample=true" />
          </Row>
          <Row label="Server arguments" help="Passed to the server after the jar." stacked>
            <Input bind:value={serverArgs} class="font-mono" placeholder="--forceUpgrade" />
          </Row>
        {:else if page === "automation"}
          <Row label="Start with Knife" help="Start this server when Knife opens.">
            <Switch bind:checked={autoStart} label="Start with Knife" />
          </Row>
          <Row label="Restart after a crash" help="Up to three automatic restarts within ten minutes.">
            <Switch bind:checked={restartOnCrash} label="Restart after a crash" />
          </Row>
          <div class="mt-6 mb-2 flex items-center justify-between">
            <div>
              <div class="text-[12.5px]">Schedule</div>
              <div class="text-[11.5px] text-fg-3">Daily actions in local time. Players are warned 10 seconds before a restart or stop.</div>
            </div>
            <Button size="sm" onclick={addSchedule}><Plus /> Add</Button>
          </div>
          {#each schedule as e, i (e.id)}
            <div class="flex items-center gap-2 border-b border-line py-2">
              <Switch bind:checked={e.enabled} label="Enabled" />
              <div class="w-[130px]">
                <Select
                  bind:value={e.action}
                  items={[
                    { value: "restart", label: "Restart" },
                    { value: "stop", label: "Stop" },
                    { value: "start", label: "Start" },
                  ]}
                />
              </div>
              <span class="text-[12px] text-fg-3">at</span>
              <input
                type="time"
                value={`${pad2(e.hour)}:${pad2(e.minute)}`}
                onchange={(ev) => {
                  const [h, m] = (ev.target as HTMLInputElement).value.split(":").map(Number);
                  e.hour = h || 0;
                  e.minute = m || 0;
                }}
                class="h-8 rounded border border-line bg-surface-2 px-2 text-[12.5px] text-fg outline-none focus:border-accent [color-scheme:inherit]"
              />
              <div class="flex-1"></div>
              <IconButton label="Remove" onclick={() => schedule.splice(i, 1)}><Trash2 /></IconButton>
            </div>
          {:else}
            <div class="rounded border border-dashed border-line py-5 text-center text-[12px] text-fg-3">No scheduled actions</div>
          {/each}
        {:else if page === "software"}
          <Row label="Software">
            <span class="text-[12.5px] text-fg-2">{info?.name} {server.version}{server.build ? ` · ${server.build}` : ""}</span>
          </Row>
          {#if server.kind !== "bungeecord"}
            <Row label="Version">
              <SearchSelect bind:value={newVersion} items={versions} loading={loadingVersions} />
            </Row>
          {/if}
          {#if info?.hasLoaderVersions}
            <Row label="Loader version">
              <SearchSelect bind:value={newLoader} items={loaders} />
            </Row>
          {/if}
          <div class="mt-4 flex justify-end">
            <Button
              variant={newVersion !== server.version ? "primary" : "secondary"}
              disabled={!newVersion || Object.values(app.tasks).some((t) => t.serverId === server.id && t.state === "running")}
              onclick={changeSoftware}
            >
              <RefreshCw /> {newVersion !== server.version ? `Switch to ${newVersion}` : "Reinstall"}
            </Button>
          </div>
        {:else if page === "advanced"}
          <Row label="Folder" help={server.path}>
            <Button size="sm" onclick={() => revealItemInDir(server.path)}><FolderOpen /> Open</Button>
          </Row>
          {#if overview}
            <Row label="Disk usage"><span class="text-[12.5px] text-fg-2 tabular-nums">{bytes(overview.diskBytes)}</span></Row>
          {/if}
          <Row label="Minecraft EULA" help="Required by Mojang before a server can run.">
            {#if proxy || overview?.eulaAccepted}
              <span class="text-[12.5px] text-fg-2">{proxy ? "Not required" : "Accepted"}</span>
            {:else}
              <Button size="sm" onclick={() => (app.eulaFor = server.id)}>Review</Button>
            {/if}
          </Row>
          <Row label="Remove server" help="Remove from Knife, optionally moving its files to the trash.">
            <Button size="sm" variant="danger" onclick={removeServer}><Trash2 /> Remove</Button>
          </Row>
        {/if}
      </div>
    </div>

    {#if dirty}
      <div class="anim-up flex h-12 shrink-0 items-center justify-end gap-2 border-t border-line bg-surface px-5">
        <span class="mr-auto text-[12px] text-fg-3">Unsaved changes</span>
        <Button
          variant="ghost"
          onclick={() => {
            edits = {};
            loadJvm();
          }}>Discard</Button
        >
        <Button
          variant="primary"
          loading={saving}
          onclick={async () => {
            if (dirtyProps.length) await saveProps();
            if (dirtyServer) await saveServer();
          }}>Save</Button
        >
      </div>
    {:else if page === "gamerules" && Object.keys(ruleEdits).length}
      <div class="anim-up flex h-12 shrink-0 items-center justify-end gap-2 border-t border-line bg-surface px-5">
        <span class="mr-auto text-[12px] text-fg-3">{rules?.running ? "Applied immediately with /gamerule" : "Written to level.dat"}</span>
        <Button variant="ghost" onclick={() => (ruleEdits = {})}>Discard</Button>
        <Button variant="primary" onclick={applyRules}>Apply</Button>
      </div>
    {/if}
  </div>
</div>
