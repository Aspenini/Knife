import { listen } from "@tauri-apps/api/event";
import { api, errorText, KnifeError } from "./api";
import type {
  AppInfo,
  AppSettings,
  ConsoleLine,
  KindInfo,
  KnifeEvent,
  RuntimeSnapshot,
  ServerConfig,
  ServerStats,
  TaskSnapshot,
  Theme,
} from "./types";

export type ViewName = "console" | "settings" | "players" | "content" | "worlds" | "backups" | "files" | "network";
export type DialogName = "create" | "import" | "appSettings" | "quit" | null;

export interface Toast {
  id: number;
  kind: "error" | "info" | "success";
  text: string;
  hint?: string | null;
}

type ConsoleListener = (lines: ConsoleLine[] | null) => void;

class Store {
  ready = $state(false);
  info = $state<AppInfo | null>(null);
  servers = $state<ServerConfig[]>([]);
  runtimes = $state<Record<string, RuntimeSnapshot>>({});
  stats = $state<Record<string, ServerStats>>({});
  tasks = $state<Record<string, TaskSnapshot>>({});
  settings = $state<AppSettings | null>(null);
  kinds = $state<KindInfo[]>([]);
  selectedId = $state<string | null>(null);
  view = $state<ViewName>("console");
  dialog = $state<DialogName>(null);
  /** Which tab the create dialog opens on. */
  createMode = $state<"server" | "modpack">("server");
  eulaFor = $state<string | null>(null);
  toasts = $state<Toast[]>([]);
  /** Bumped when a server's player lists change on disk. */
  playersRev = $state<Record<string, number>>({});
  darkMode = $state(true);

  private consoleListeners = new Map<string, Set<ConsoleListener>>();
  private toastSeq = 0;

  get selected(): ServerConfig | null {
    return this.servers.find((s) => s.id === this.selectedId) ?? null;
  }

  kindInfo(kind: string): KindInfo | undefined {
    return this.kinds.find((k) => k.kind === kind);
  }

  runtime(id: string): RuntimeSnapshot | undefined {
    return this.runtimes[id];
  }

  async init() {
    const [info, settings, kinds, servers, runtimes, tasks] = await Promise.all([
      api.appInfo(),
      api.settings(),
      api.kinds(),
      api.servers(),
      api.runtimes(),
      api.tasks(),
    ]);
    this.info = info;
    this.settings = settings;
    this.kinds = kinds;
    this.servers = servers;
    this.runtimes = Object.fromEntries(runtimes.map((r) => [r.id, r]));
    this.tasks = Object.fromEntries(tasks.map((t) => [t.id, t]));
    this.applyTheme(settings.theme);
    const last = localStorage.getItem("knife-selected");
    this.selectedId = servers.find((s) => s.id === last)?.id ?? servers[0]?.id ?? null;

    await listen<KnifeEvent>("knife://event", (e) => this.onEvent(e.payload));
    await listen("knife://resync", () => this.resync());
    await listen("knife://close-requested", () => (this.dialog = "quit"));
    // A running server picked from the tray menu.
    await listen<string>("knife://select-server", (e) => {
      if (this.servers.some((s) => s.id === e.payload)) this.select(e.payload);
    });
    matchMedia("(prefers-color-scheme: dark)").addEventListener("change", () => {
      if (this.settings?.theme === "system") this.applyTheme("system");
    });
    this.ready = true;
  }

  async resync() {
    const [servers, runtimes, tasks] = await Promise.all([api.servers(), api.runtimes(), api.tasks()]);
    this.servers = servers;
    this.runtimes = Object.fromEntries(runtimes.map((r) => [r.id, r]));
    this.tasks = Object.fromEntries(tasks.map((t) => [t.id, t]));
    for (const set of this.consoleListeners.values()) for (const l of set) l(null);
  }

  private onEvent(ev: KnifeEvent) {
    switch (ev.type) {
      case "console": {
        const set = this.consoleListeners.get(ev.id);
        if (set) for (const l of set) l(ev.lines);
        break;
      }
      case "consoleCleared": {
        const set = this.consoleListeners.get(ev.id);
        if (set) for (const l of set) l([]);
        break;
      }
      case "runtime": {
        const { type: _t, ...snap } = ev;
        const prev = this.runtimes[snap.id];
        this.runtimes[snap.id] = snap;
        if (snap.status === "crashed" && prev?.status !== "crashed") {
          const name = this.servers.find((s) => s.id === snap.id)?.name ?? "A server";
          const d = snap.lastExit?.diagnosis;
          this.toast("error", `${name}: ${d?.title ?? "stopped unexpectedly"}`, d?.hint);
        }
        if (snap.status !== "running" && snap.status !== "starting") delete this.stats[snap.id];
        break;
      }
      case "stats":
        for (const s of ev.stats) this.stats[s.id] = s;
        break;
      case "task": {
        const { type: _t, ...task } = ev;
        const prev = this.tasks[task.id];
        this.tasks[task.id] = task;
        if (task.state === "failed" && prev?.state !== "failed" && task.error) {
          this.toast("error", `${task.title} failed: ${task.error.message}`, task.error.hint);
        }
        if (task.state === "completed" && prev?.state === "running") {
          // Finished tasks fade from the list after a moment.
          setTimeout(() => this.dismissTask(task.id), 4000);
        }
        break;
      }
      case "serverUpdated": {
        const { type: _t, ...cfg } = ev;
        const idx = this.servers.findIndex((s) => s.id === cfg.id);
        if (idx >= 0) this.servers[idx] = cfg;
        else {
          this.servers = [...this.servers, cfg];
        }
        break;
      }
      case "serverRemoved":
        this.servers = this.servers.filter((s) => s.id !== ev.id);
        delete this.runtimes[ev.id];
        if (this.selectedId === ev.id) this.select(this.servers[0]?.id ?? null);
        break;
      case "playersChanged":
        this.playersRev[ev.id] = (this.playersRev[ev.id] ?? 0) + 1;
        break;
    }
  }

  onConsole(id: string, listener: ConsoleListener): () => void {
    let set = this.consoleListeners.get(id);
    if (!set) this.consoleListeners.set(id, (set = new Set()));
    set.add(listener);
    return () => set!.delete(listener);
  }

  select(id: string | null) {
    this.selectedId = id;
    if (id) localStorage.setItem("knife-selected", id);
    const s = this.servers.find((x) => x.id === id);
    if (s && this.view === "network" && !this.kindInfo(s.kind)?.proxy) this.view = "console";
    if (s && this.view === "content" && !this.kindInfo(s.kind)?.content) this.view = "console";
    if (s && this.view === "worlds" && !this.kindInfo(s.kind)?.worlds) this.view = "console";
  }

  applyTheme(theme: Theme) {
    localStorage.setItem("knife-theme", theme);
    const dark = theme === "dark" || (theme === "system" && matchMedia("(prefers-color-scheme: dark)").matches);
    this.darkMode = dark;
    document.documentElement.classList.toggle("dark", dark);
  }

  async saveSettings(next: AppSettings) {
    this.settings = await api.updateSettings(next);
    this.applyTheme(this.settings.theme);
  }

  toast(kind: Toast["kind"], text: string, hint?: string | null) {
    const id = ++this.toastSeq;
    this.toasts = [...this.toasts, { id, kind, text, hint }];
    setTimeout(() => this.closeToast(id), kind === "error" ? 9000 : 3500);
  }

  closeToast(id: number) {
    this.toasts = this.toasts.filter((t) => t.id !== id);
  }

  fail(e: unknown) {
    if (e instanceof KnifeError) this.toast("error", e.message, e.hint);
    else this.toast("error", errorText(e));
  }

  async dismissTask(id: string) {
    await api.dismissTask(id).catch(() => {});
    delete this.tasks[id];
  }

  /** Start a server, asking for the EULA first when needed. */
  async start(id: string) {
    try {
      await api.start(id);
    } catch (e) {
      if (e instanceof KnifeError && e.code === "eula_not_accepted") this.eulaFor = id;
      else this.fail(e);
    }
  }

  async stop(id: string) {
    try {
      await api.stop(id);
    } catch (e) {
      this.fail(e);
    }
  }

  async restart(id: string) {
    try {
      await api.restart(id);
    } catch (e) {
      if (e instanceof KnifeError && e.code === "eula_not_accepted") this.eulaFor = id;
      else this.fail(e);
    }
  }

  /** Wait for a task to finish; resolves with its final state. */
  waitTask(id: string): Promise<TaskSnapshot> {
    return new Promise((resolve) => {
      const check = () => {
        const t = this.tasks[id];
        if (t && t.state !== "running") resolve(t);
        else setTimeout(check, 150);
      };
      check();
    });
  }
}

export const app = new Store();
