import { invoke } from "@tauri-apps/api/core";
import type * as T from "./types";

/** Error thrown by backend commands. */
export class KnifeError extends Error {
  code: string;
  hint: string | null;
  constructor(info: T.ErrorInfo) {
    super(info.message);
    this.code = info.code;
    this.hint = info.hint;
  }
}

async function call<R>(cmd: string, args?: Record<string, unknown>): Promise<R> {
  try {
    return await invoke<R>(cmd, args);
  } catch (e) {
    if (e && typeof e === "object" && "message" in e && "code" in e) throw new KnifeError(e as T.ErrorInfo);
    throw new KnifeError({ code: "other", message: String(e), hint: null });
  }
}

export const api = {
  appInfo: () => call<T.AppInfo>("app_info"),
  settings: () => call<T.AppSettings>("get_settings"),
  updateSettings: (settings: T.AppSettings) => call<T.AppSettings>("update_settings", { settings }),
  kinds: () => call<T.KindInfo[]>("list_kinds"),
  gameVersions: (kind: T.ServerKind) => call<T.GameVersion[]>("game_versions", { kind }),
  loaderVersions: (kind: T.ServerKind, game: string) => call<T.LoaderVersion[]>("loader_versions", { kind, game }),
  javaRuntimes: (refresh = false) => call<T.JavaRuntime[]>("java_runtimes", { refresh }),
  downloadJava: (major: number) => call<string>("download_java", { major }),
  removeJava: (path: string) => call<void>("remove_java", { path }),
  suggestPort: (kind: T.ServerKind) => call<number>("suggest_port", { kind }),

  servers: () => call<T.ServerConfig[]>("list_servers"),
  createServer: (request: {
    name: string;
    kind: T.ServerKind;
    version: string;
    loader: string | null;
    memoryMb: number;
    port: number | null;
    acceptEula: boolean;
    java?: T.JavaChoice | null;
    location?: string | null;
  }) => call<[string, string]>("create_server", { request }),
  inspectModpack: (path: string) => call<T.ModpackPreview>("inspect_modpack", { path }),
  createFromModpack: (request: {
    path: string;
    name: string;
    memoryMb: number;
    port: number | null;
    acceptEula: boolean;
    java: T.JavaChoice | null;
    location: string | null;
    excluded: string[];
  }) => call<[string, string]>("create_from_modpack", { request }),
  detectDirectory: (path: string) => call<T.Detected>("detect_directory", { path }),
  importServer: (request: {
    path: string;
    name: string;
    kind: T.ServerKind;
    version: string;
    build: string | null;
    launch: T.LaunchTarget | null;
    installSoftware: boolean;
    memoryMb: number | null;
  }) => call<[string, string | null]>("import_server", { request }),
  forkInstallation: () =>
    call<{ dataDir: string | null; entries: T.ForkEntry[]; fork2Detected: boolean }>("fork_installation"),
  importFork: (names: string[]) => call<string[]>("import_fork", { names }),
  renameServer: (id: string, name: string) => call<T.ServerConfig>("rename_server", { id, name }),
  updateServer: (
    id: string,
    patch: Partial<Pick<T.ServerConfig, "jvm" | "serverArgs" | "autoStart" | "restartOnCrash" | "schedule">>,
  ) => call<T.ServerConfig>("update_server", { id, patch }),
  duplicateServer: (id: string, name: string) => call<[string, string]>("duplicate_server", { id, name }),
  deleteServer: (id: string, deleteFiles: boolean) => call<void>("delete_server", { id, deleteFiles }),
  reorderServers: (ids: string[]) => call<void>("reorder_servers", { ids }),
  changeSoftware: (id: string, version: string, loader: string | null) =>
    call<string>("change_software", { id, version, loader }),
  overview: (id: string) => call<T.Overview>("server_overview", { id }),
  publicIp: (refresh = false) => call<string>("public_ip", { refresh }),
  checkPortForward: (id: string) => call<T.PortCheck>("check_port_forward", { id }),

  start: (id: string) => call<void>("start_server", { id }),
  stop: (id: string) => call<void>("stop_server", { id }),
  restart: (id: string) => call<void>("restart_server", { id }),
  kill: (id: string) => call<void>("kill_server", { id }),
  sendCommand: (id: string, command: string) => call<void>("send_command", { id, command }),
  console: (id: string) => call<T.ConsoleLine[]>("get_console", { id }),
  clearConsole: (id: string) => call<void>("clear_console", { id }),
  runtimes: () => call<T.RuntimeSnapshot[]>("runtimes"),
  acceptEula: (id: string) => call<void>("accept_eula", { id }),
  quit: () => call<void>("quit_app"),
  checkForUpdate: () => call<T.KnifeRelease | null>("check_for_update"),

  properties: (id: string) => call<T.PropertiesView>("get_properties", { id }),
  updateProperties: (id: string, changes: Record<string, string>) =>
    call<Record<string, string>>("update_properties", { id, changes }),
  gameRules: (id: string) => call<T.GameRulesView>("get_game_rules", { id }),
  worldGameRules: (id: string, world: string | null) => call<T.GameRulesView>("get_world_game_rules", { id, world }),
  setWorldGameRules: (id: string, world: string | null, changes: Record<string, string>) => call<void>("set_world_game_rules", { id, world, changes }),
  worlds: (id: string) => call<T.WorldsView>("get_worlds", { id }),
  createWorld: (id: string, request: { name: string; generation: T.Generation; activate: boolean }) => call<T.WorldsView>("create_world", { id, request }),
  updatePendingWorld: (id: string, name: string, generation: T.Generation) => call<T.WorldsView>("update_pending_world", { id, name, generation }),
  setActiveWorld: (id: string, name: string) => call<T.WorldsView>("set_active_world", { id, name }),
  renameWorld: (id: string, name: string, newName: string) => call<T.WorldsView>("rename_world", { id, name, newName }),
  deleteWorld: (id: string, name: string) => call<T.WorldsView>("delete_world", { id, name }),
  importWorld: (id: string, source: string, name: string | null) => call<string>("import_world", { id, source, name }),
  backups: (id: string) => call<T.BackupsView>("get_backups", { id }),
  createBackup: (id: string, request: { scope: T.BackupScope; note: string }) => call<string>("create_backup", { id, request }),
  restoreBackup: (id: string, backupId: string, safetyBackup: boolean) => call<string>("restore_backup", { id, backupId, safetyBackup }),
  deleteBackup: (id: string, backupId: string) => call<T.BackupsView>("delete_backup", { id, backupId }),
  setBackupSettings: (id: string, settings: T.BackupSettings) => call<T.BackupsView>("set_backup_settings", { id, settings }),
  setGameRules: (id: string, changes: Record<string, string>) => call<void>("set_game_rules", { id, changes }),
  icon: (id: string) => call<string | null>("get_icon", { id }),
  setIcon: (id: string, path: string) => call<void>("set_icon", { id, path }),
  removeIcon: (id: string) => call<void>("remove_icon", { id }),
  resourcePackSha1: (url: string) => call<string>("resource_pack_sha1", { url }),

  players: (id: string) => call<T.PlayersView>("get_players", { id }),
  changePlayerList: (id: string, list: T.ListKind, add: boolean, key: string, reason?: string | null) =>
    call<void>("change_player_list", { id, list, add, key, reason: reason ?? null }),
  playerAction: (
    id: string,
    player: string,
    action: { type: "kick"; reason?: string | null } | { type: "gamemode"; mode: string } | { type: "message"; text: string },
  ) => call<void>("player_action", { id, player, action }),

  contentProviders: (id: string) => call<T.Provider[]>("content_providers", { id }),
  installedContent: (id: string) => call<T.InstalledItem[]>("installed_content", { id }),
  searchContent: (id: string, provider: T.Provider, query: string, sort: T.SearchSort, offset: number) =>
    call<T.SearchPage>("search_content", { id, provider, query, sort, offset }),
  contentVersions: (id: string, provider: T.Provider, project: string) =>
    call<T.ContentVersion[]>("content_versions", { id, provider, project }),
  planContentInstall: (id: string, version: T.ContentVersion, title: string, iconUrl: string | null) =>
    call<T.InstallPlan>("plan_content_install", { id, version, title, iconUrl }),
  executeContentPlan: (planId: string) => call<string>("execute_content_plan", { planId }),
  checkContentUpdates: (id: string) => call<T.UpdateInfo[]>("check_content_updates", { id }),
  planContentUpdate: (id: string, update: T.UpdateInfo) => call<T.InstallPlan>("plan_content_update", { id, update }),
  setContentEnabled: (id: string, key: string, enabled: boolean) =>
    call<void>("set_content_enabled", { id, key, enabled }),
  removeContent: (id: string, key: string) => call<void>("remove_content", { id, key }),
  addLocalContent: (id: string, paths: string[]) => call<string[]>("add_local_content", { id, paths }),
  previewApplyModpack: (id: string, path: string) => call<T.ApplyPreview>("preview_apply_modpack", { id, path }),
  applyModpack: (id: string, request: { path: string; excluded: string[]; overrides: boolean; removeExtra: boolean }) =>
    call<string>("apply_modpack", { id, request }),

  network: (id: string) => call<T.NetworkView>("get_network", { id }),
  setNetwork: (id: string, settings: T.NetworkSettings) => call<string[]>("set_network", { id, settings }),
  setProxyPort: (id: string, port: number) => call<void>("set_proxy_port", { id, port }),
  forwardingSecret: (id: string) => call<string | null>("forwarding_secret", { id }),

  listFiles: (id: string, path: string) => call<T.FileEntry[]>("list_files", { id, path }),
  readFile: (id: string, path: string) => call<T.TextFile>("read_file", { id, path }),
  writeFile: (id: string, path: string, content: string, expectedModified: string | null, force: boolean) =>
    call<{ saved: boolean; syntaxError: string | null; modified: string | null }>("write_file", {
      id,
      path,
      content,
      expectedModified,
      force,
    }),
  createFile: (id: string, parent: string, name: string, dir: boolean) =>
    call<string>("create_file", { id, parent, name, dir }),
  renameFile: (id: string, path: string, name: string) => call<string>("rename_file", { id, path, name }),
  deleteFiles: (id: string, paths: string[]) => call<void>("delete_files", { id, paths }),
  importFiles: (id: string, parent: string, sources: string[]) =>
    call<string[]>("import_files", { id, parent, sources }),
  absolutePath: (id: string, path: string) => call<string>("absolute_path", { id, path }),

  tasks: () => call<T.TaskSnapshot[]>("list_tasks"),
  cancelTask: (id: string) => call<boolean>("cancel_task", { id }),
  dismissTask: (id: string) => call<void>("dismiss_task", { id }),
};

export function errorText(e: unknown): string {
  if (e instanceof KnifeError) return e.hint ? `${e.message} ${e.hint}` : e.message;
  if (e instanceof Error) return e.message;
  return String(e);
}
