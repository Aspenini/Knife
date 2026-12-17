<script lang="ts">
  import { onMount } from "svelte";
  import { Terminal } from "@xterm/xterm";
  import { FitAddon } from "@xterm/addon-fit";
  import { SearchAddon } from "@xterm/addon-search";
  import { WebLinksAddon } from "@xterm/addon-web-links";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import "@xterm/xterm/css/xterm.css";
  import { Search, Eraser, ArrowDown, ChevronUp, ChevronDown, X, Zap, CircleAlert, Play, CornerDownLeft } from "@lucide/svelte";
  import { app } from "../state.svelte";
  import { api } from "../api";
  import IconButton from "../ui/IconButton.svelte";
  import Button from "../ui/Button.svelte";
  import Menu, { type MenuItem } from "../ui/Menu.svelte";
  import type { ConsoleLine, ServerConfig } from "../types";

  let { server }: { server: ServerConfig } = $props();

  let host: HTMLDivElement;
  let term: Terminal;
  let fit: FitAddon;
  let search: SearchAddon;
  let command = $state("");
  let input: HTMLInputElement | undefined = $state();
  let searchOpen = $state(false);
  let searchQuery = $state("");
  let searchInput: HTMLInputElement | undefined = $state();
  let searchResult = $state<{ index: number; count: number } | null>(null);
  let atBottom = $state(true);
  let lineCount = $state(0);

  const rt = $derived(app.runtimes[server.id]);
  const status = $derived(rt?.status ?? "stopped");
  const running = $derived(status === "running" || status === "starting");
  const isProxy = $derived(app.kindInfo(server.kind)?.proxy ?? false);
  const diagnosis = $derived(status === "crashed" ? rt?.lastExit?.diagnosis : null);

  // Command history per server
  const historyKey = $derived(`knife-history-${server.id}`);
  let history: string[] = [];
  let historyIndex = -1;
  let draft = "";

  function cssVar(name: string) {
    return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  }

  function theme() {
    const dark = app.darkMode;
    return {
      background: cssVar("--console-bg"),
      foreground: cssVar("--text"),
      cursor: "transparent",
      cursorAccent: "transparent",
      selectionBackground: dark ? "#8d7dff40" : "#5847e630",
      black: dark ? "#1d1d22" : "#3a3a42",
      red: dark ? "#f2555a" : "#c9353b",
      green: dark ? "#3ecf8e" : "#11875a",
      yellow: dark ? "#f2b544" : "#a36d00",
      blue: dark ? "#6aa6ff" : "#2f62c9",
      magenta: dark ? "#c08cff" : "#8a3fd1",
      cyan: dark ? "#4fc9d9" : "#11808f",
      white: dark ? "#d0d0d8" : "#55555f",
      brightBlack: dark ? "#686873" : "#8a8a94",
      brightRed: dark ? "#ff7b7f" : "#d93b41",
      brightGreen: dark ? "#6ee7b0" : "#18a46b",
      brightYellow: dark ? "#ffd27a" : "#b07d0a",
      brightBlue: dark ? "#93bfff" : "#3c74e0",
      brightMagenta: dark ? "#d7b3ff" : "#9d55e0",
      brightCyan: dark ? "#7fdce8" : "#1797a8",
      brightWhite: dark ? "#ffffff" : "#121216",
    };
  }

  const ESC = "\x1b[";
  function colorize(l: ConsoleLine): string {
    if (l.system) return `${ESC}38;2;141;125;255m${l.text}${ESC}0m`;
    if (l.text.includes("\x1b")) return l.text;
    // Servers that do not emit colour: tint by log level.
    let t = l.text;
    const m = /^(\[[^\]]*\])(.*)$/.exec(t);
    let prefix = "";
    if (m) {
      prefix = `${ESC}90m${m[1]}${ESC}0m`;
      t = m[2];
    }
    if (/\b(ERROR|SEVERE|FATAL)\b|Exception|^\s+at /.test(l.text)) t = `${ESC}31m${t}${ESC}0m`;
    else if (/\bWARN(ING)?\b/.test(l.text)) t = `${ESC}33m${t}${ESC}0m`;
    return prefix + t;
  }

  function write(lines: ConsoleLine[]) {
    if (!lines.length) return;
    term.write(lines.map(colorize).join("\r\n") + "\r\n");
    lineCount += lines.length;
  }

  async function load() {
    term.reset();
    lineCount = 0;
    const lines = await api.console(server.id);
    write(lines);
    term.scrollToBottom();
  }

  onMount(() => {
    term = new Terminal({
      fontFamily: cssVar("--font-mono") || "monospace",
      fontSize: 12.5,
      lineHeight: 1.35,
      scrollback: Math.max(2000, app.settings?.consoleHistory ?? 5000),
      disableStdin: true,
      cursorBlink: false,
      convertEol: true,
      allowProposedApi: true,
      theme: theme(),
    });
    fit = new FitAddon();
    search = new SearchAddon();
    term.loadAddon(fit);
    term.loadAddon(search);
    term.loadAddon(new WebLinksAddon((_e, uri) => openUrl(uri)));
    term.open(host);
    fit.fit();
    search.onDidChangeResults((r) => (searchResult = r.resultCount ? { index: r.resultIndex + 1, count: r.resultCount } : { index: 0, count: 0 }));
    term.onScroll(() => {
      const b = term.buffer.active;
      atBottom = b.viewportY >= b.baseY - 1;
    });
    term.attachCustomKeyEventHandler((e) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "c" && term.hasSelection()) {
        navigator.clipboard.writeText(term.getSelection());
        return false;
      }
      return true;
    });
    const ro = new ResizeObserver(() => {
      try {
        fit.fit();
      } catch {
        /* element hidden */
      }
    });
    ro.observe(host);
    return () => {
      ro.disconnect();
      term.dispose();
    };
  });

  // (Re)attach to the selected server's console.
  $effect(() => {
    const id = server.id;
    if (!term) return;
    history = JSON.parse(localStorage.getItem(`knife-history-${id}`) ?? "[]");
    historyIndex = -1;
    load();
    const off = app.onConsole(id, (lines) => {
      if (lines === null) load();
      else if (lines.length === 0) {
        term.reset();
        lineCount = 0;
      } else {
        const follow = atBottom;
        write(lines);
        if (follow) term.scrollToBottom();
      }
    });
    return off;
  });

  $effect(() => {
    void app.darkMode;
    if (term) term.options.theme = theme();
  });

  async function submit() {
    const cmd = command.trim();
    if (!cmd) return;
    try {
      await api.sendCommand(server.id, cmd);
      if (history[history.length - 1] !== cmd) history.push(cmd);
      history = history.slice(-200);
      localStorage.setItem(historyKey, JSON.stringify(history));
      command = "";
      historyIndex = -1;
      term.scrollToBottom();
    } catch (e) {
      app.fail(e);
    }
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === "Enter") {
      submit();
    } else if (e.key === "ArrowUp") {
      if (!history.length) return;
      if (historyIndex === -1) {
        draft = command;
        historyIndex = history.length - 1;
      } else historyIndex = Math.max(0, historyIndex - 1);
      command = history[historyIndex];
      e.preventDefault();
    } else if (e.key === "ArrowDown") {
      if (historyIndex === -1) return;
      historyIndex++;
      if (historyIndex >= history.length) {
        historyIndex = -1;
        command = draft;
      } else command = history[historyIndex];
      e.preventDefault();
    }
  }

  const searchOpts = $derived({
    decorations: {
      matchBackground: app.darkMode ? "#f2b54433" : "#c98a1230",
      activeMatchBackground: app.darkMode ? "#f2b544aa" : "#c98a1288",
      matchOverviewRuler: "#f2b544",
      activeMatchColorOverviewRuler: "#f2b544",
    },
  });

  function find(next = true) {
    if (!searchQuery) {
      search.clearDecorations();
      searchResult = null;
      return;
    }
    if (next) search.findNext(searchQuery, searchOpts);
    else search.findPrevious(searchQuery, searchOpts);
  }

  function toggleSearch() {
    searchOpen = !searchOpen;
    if (searchOpen) setTimeout(() => searchInput?.focus(), 0);
    else {
      search.clearDecorations();
      searchResult = null;
      input?.focus();
    }
  }

  function onWindowKey(e: KeyboardEvent) {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f") {
      e.preventDefault();
      if (!searchOpen) toggleSearch();
      else searchInput?.focus();
    }
  }

  const quick = $derived.by<MenuItem[]>(() => {
    const send = (c: string) => () => api.sendCommand(server.id, c).catch((e) => app.fail(e));
    if (isProxy)
      return server.kind === "velocity"
        ? [
            { label: "List players", onSelect: send("glist all") },
            { label: "Reload configuration", onSelect: send("velocity reload") },
          ]
        : [
            { label: "List players", onSelect: send("glist") },
            { label: "Reload configuration", onSelect: send("greload") },
          ];
    return [
      { label: "Save worlds", onSelect: send("save-all") },
      { label: "List players", onSelect: send("list") },
      "separator",
      { label: "Set time to day", onSelect: send("time set day") },
      { label: "Set time to night", onSelect: send("time set night") },
      { label: "Clear weather", onSelect: send("weather clear") },
      { label: "Start rain", onSelect: send("weather rain") },
      "separator",
      { label: "Difficulty: Peaceful", onSelect: send("difficulty peaceful") },
      { label: "Difficulty: Normal", onSelect: send("difficulty normal") },
      { label: "Difficulty: Hard", onSelect: send("difficulty hard") },
    ];
  });
</script>

<svelte:window onkeydown={onWindowKey} />

<div class="flex h-full min-h-0 flex-col">
  {#if diagnosis}
    <div class="anim-up flex shrink-0 items-start gap-3 border-b border-err/25 bg-err/[0.07] px-5 py-3">
      <CircleAlert class="mt-0.5 size-4 shrink-0 text-err" />
      <div class="selectable min-w-0 flex-1">
        <div class="text-[12.5px] font-medium text-fg">{diagnosis.title}</div>
        <div class="mt-0.5 text-[12px] text-fg-2">{diagnosis.hint}</div>
      </div>
      {#if ["java_version", "memory_reserve", "out_of_memory", "port_in_use", "missing_jar"].includes(diagnosis.code)}
        <Button size="sm" onclick={() => (app.view = "settings")}>Open settings</Button>
      {/if}
      <Button size="sm" variant="primary" onclick={() => app.start(server.id)}><Play /> Start again</Button>
    </div>
  {/if}

  <div class="relative min-h-0 flex-1 bg-[var(--console-bg)]">
    <div bind:this={host} class="absolute inset-0"></div>

    {#if lineCount === 0 && status === "stopped"}
      <div class="pointer-events-none absolute inset-0 flex flex-col items-center justify-center gap-3 text-fg-3">
        <div class="text-[12.5px]">The server is stopped</div>
        <div class="pointer-events-auto"><Button variant="primary" onclick={() => app.start(server.id)}><Play /> Start server</Button></div>
      </div>
    {/if}

    <div class="absolute top-2 right-3 flex items-center gap-0.5 rounded border border-line bg-surface/90 p-0.5 shadow-sm backdrop-blur">
      {#if searchOpen}
        <div class="flex items-center gap-1 pr-1 pl-2">
          <input
            bind:this={searchInput}
            bind:value={searchQuery}
            oninput={() => find(true)}
            onkeydown={(e) => {
              if (e.key === "Enter") find(!e.shiftKey);
              if (e.key === "Escape") toggleSearch();
            }}
            placeholder="Search output"
            spellcheck="false"
            class="h-6 w-44 bg-transparent text-[12px] outline-none placeholder:text-fg-3"
          />
          <span class="w-12 text-right text-[11px] text-fg-3 tabular-nums">
            {searchResult ? (searchResult.count ? `${searchResult.index}/${searchResult.count}` : "0") : ""}
          </span>
          <IconButton size="sm" label="Previous match" onclick={() => find(false)}><ChevronUp /></IconButton>
          <IconButton size="sm" label="Next match" onclick={() => find(true)}><ChevronDown /></IconButton>
          <IconButton size="sm" label="Close search" onclick={toggleSearch}><X /></IconButton>
        </div>
      {:else}
        <IconButton size="sm" label="Search (Ctrl+F)" onclick={toggleSearch}><Search /></IconButton>
      {/if}
      <IconButton size="sm" label="Clear console" onclick={() => api.clearConsole(server.id)}><Eraser /></IconButton>
    </div>

    {#if !atBottom}
      <button
        class="anim-up absolute right-4 bottom-3 inline-flex h-7 items-center gap-1.5 rounded-full border border-line-strong bg-surface px-3 text-[11.5px] text-fg-2 shadow-[var(--shadow)] hover:text-fg"
        onclick={() => {
          term.scrollToBottom();
          atBottom = true;
        }}><ArrowDown class="size-3.5" /> Latest output</button
      >
    {/if}
  </div>

  <div class="flex h-11 shrink-0 items-center gap-2 border-t border-line bg-surface px-3">
    <span class="pl-1 font-mono text-[13px] text-fg-3">&gt;</span>
    <input
      bind:this={input}
      bind:value={command}
      onkeydown={onKey}
      disabled={!running}
      placeholder={running ? "Enter a command" : "Start the server to send commands"}
      spellcheck="false"
      autocomplete="off"
      class="h-full min-w-0 flex-1 bg-transparent font-mono text-[12.5px] outline-none placeholder:font-sans placeholder:text-fg-3 disabled:opacity-60"
    />
    {#if command && running}
      <IconButton size="sm" label="Send" onclick={submit}><CornerDownLeft /></IconButton>
    {/if}
    <Menu items={quick}>
      {#snippet trigger(props)}
        <Button {...props} size="sm" variant="ghost" disabled={status !== "running"}><Zap /> Quick actions</Button>
      {/snippet}
    </Menu>
  </div>
</div>
