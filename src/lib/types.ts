// Types mirroring knife-core's serialized structures.

export type ServerKind =
  | "vanilla"
  | "paper"
  | "purpur"
  | "spigot"
  | "fabric"
  | "forge"
  | "neoforge"
  | "pumpkin"
  | "velocity"
  | "waterfall"
  | "bungeecord";

export type ContentKind = "plugins" | "mods";

export interface KindInfo {
  kind: ServerKind;
  name: string;
  description: string;
  proxy: boolean;
  content: ContentKind | null;
  hasLoaderVersions: boolean;
  legacy: boolean;
  /** Runs on Java: memory and Java runtime settings apply. */
  java: boolean;
  /** Needs the Minecraft EULA accepted in eula.txt. */
  eula: boolean;
  /** Knife manages its worlds in the Worlds tab. */
  worlds: boolean;
  experimental: boolean;
}

export type LaunchTarget = { type: "jar"; file: string } | { type: "argsFile"; file: string } | { type: "native"; file: string };
export type JavaChoice = { mode: "auto" } | { mode: "custom"; path: string };
export type ScheduledAction = "start" | "stop" | "restart" | "backup";

export interface ScheduleEntry {
  id: string;
  enabled: boolean;
  action: ScheduledAction;
  hour: number;
  minute: number;
}

export interface JvmSettings {
  java: JavaChoice;
  minMemoryMb: number;
  maxMemoryMb: number;
  extraArgs: string[];
  optimizedFlags: boolean;
}

export type ForwardingMode = "none" | "legacy" | "modern";

export interface NetworkMember {
  name: string;
  serverId: string | null;
  address: string | null;
}

export interface NetworkSettings {
  members: NetworkMember[];
  forwarding: ForwardingMode;
  manageBackends: boolean;
}

export interface ServerConfig {
  id: string;
  name: string;
  path: string;
  kind: ServerKind;
  version: string;
  build: string | null;
  launch: LaunchTarget;
  jvm: JvmSettings;
  serverArgs: string[];
  autoStart: boolean;
  restartOnCrash: boolean;
  schedule: ScheduleEntry[];
  network: NetworkSettings | null;
  javaMajor: number | null;
  createdAt: string;
  imported: boolean;
  order: number;
  pendingWorlds: PendingWorld[];
  backup: BackupSettings;
}

export type Theme = "system" | "dark" | "light";

export interface AppSettings {
  theme: Theme;
  serversDir: string;
  defaultMemoryMb: number;
  consoleHistory: number;
  stopTimeoutSecs: number;
  autoDownloadJava: boolean;
  checkForUpdates: boolean;
  showSnapshots: boolean;
  /** Empty means the default, inside the Knife data folder. */
  backupsDir: string;
  /** Closing the window hides it to the tray instead of quitting. */
  closeToTray: boolean;
  publicAddress: boolean;
}

export type Status = "stopped" | "starting" | "running" | "stopping" | "crashed";

export interface Diagnosis {
  code: string;
  title: string;
  hint: string;
}

export interface ExitInfo {
  code: number | null;
  at: string;
  diagnosis: Diagnosis | null;
  forced: boolean;
}

export interface RuntimeSnapshot {
  id: string;
  status: Status;
  pid: number | null;
  startedAt: string | null;
  readyAt: string | null;
  players: string[];
  playerCount: number | null;
  maxPlayers: number | null;
  lastExit: ExitInfo | null;
  java: string | null;
}

export interface ConsoleLine {
  seq: number;
  text: string;
  system: boolean;
}

export interface ServerStats {
  id: string;
  cpu: number;
  memoryBytes: number;
}

export interface ErrorInfo {
  code: string;
  message: string;
  hint: string | null;
}

export type TaskState = "running" | "completed" | "failed" | "cancelled";

export interface TaskSnapshot {
  id: string;
  title: string;
  serverId: string | null;
  state: TaskState;
  stage: string;
  progress: number | null;
  bytesDone: number;
  bytesTotal: number | null;
  error: ErrorInfo | null;
  cancellable: boolean;
}

export type KnifeEvent =
  | { type: "console"; id: string; lines: ConsoleLine[] }
  | { type: "consoleCleared"; id: string }
  | ({ type: "runtime" } & RuntimeSnapshot)
  | { type: "stats"; stats: ServerStats[] }
  | ({ type: "task" } & TaskSnapshot)
  | ({ type: "serverUpdated" } & ServerConfig)
  | { type: "serverRemoved"; id: string }
  | { type: "playersChanged"; id: string };

export interface GameVersion {
  id: string;
  stable: boolean;
}

export interface LoaderVersion {
  id: string;
  stable: boolean;
  recommended: boolean;
}

export interface JavaRuntime {
  path: string;
  major: number;
  version: string;
  vendor: string | null;
  managed: boolean;
}

export interface JavaRequirement {
  min: number;
  max: number | null;
}

export interface Overview {
  id: string;
  port: number | null;
  address: string;
  lanAddress: string | null;
  diskBytes: number;
  eulaAccepted: boolean;
  java: JavaRuntime | null;
  javaRequirement: JavaRequirement | null;
  hasIcon: boolean;
}

export type FieldType =
  | { type: "bool" }
  | { type: "int"; min: number; max: number }
  | { type: "text"; maxLen: number | null }
  | { type: "secret" }
  | { type: "choice"; options: { value: string; label: string }[]; allowCustom: boolean };

export type Field = FieldType & {
  key: string;
  label: string;
  section: "general" | "world" | "generation" | "players" | "network" | "resourcePack";
  default: string;
  help: string | null;
};

export interface PropertiesView {
  exists: boolean;
  values: Record<string, string>;
  fields: Field[];
  secretKeys: string[];
}

export interface GameRuleItem {
  name: string;
  label: string;
  value: string;
  boolean: boolean;
}

export interface GameRulesView {
  available: boolean;
  running: boolean;
  world: string;
  rules: GameRuleItem[];
}

export interface ListEntry {
  uuid: string | null;
  name: string | null;
  ip: string | null;
  level: number | null;
  reason: string | null;
  created: string | null;
  expires: string | null;
  source: string | null;
}

export interface PlayersView {
  online: string[];
  ops: ListEntry[];
  whitelist: ListEntry[];
  banned: ListEntry[];
  bannedIps: ListEntry[];
  known: { name: string; uuid: string }[];
  onlineMode: boolean;
  whitelistEnabled: boolean;
  running: boolean;
}

export type ListKind = "ops" | "whitelist" | "bannedPlayers" | "bannedIps";

export type Provider = "modrinth" | "hangar";
export interface KnifeRelease {
  version: string;
  /** Release page with the downloads. */
  url: string;
  notes: string | null;
  publishedAt: string | null;
}

export type SearchSort = "relevance" | "downloads" | "updated";

export interface JarMeta {
  id: string | null;
  name: string | null;
  version: string | null;
  authors: string[];
  description: string | null;
  platform: string | null;
}

export interface SourceRef {
  provider: Provider;
  projectId: string;
  versionId: string;
  versionNumber: string;
  title: string;
  iconUrl: string | null;
}

export interface InstalledItem {
  key: string;
  path: string;
  enabled: boolean;
  size: number;
  meta: JarMeta;
  source: SourceRef | null;
}

export interface ProjectHit {
  provider: Provider;
  id: string;
  slug: string;
  title: string;
  description: string;
  author: string;
  iconUrl: string | null;
  downloads: number;
  updated: string | null;
  url: string;
}

export interface SearchPage {
  hits: ProjectHit[];
  total: number;
}

export interface ContentVersion {
  provider: Provider;
  projectId: string;
  id: string;
  name: string;
  versionNumber: string;
  gameVersions: string[];
  loaders: string[];
  channel: string;
  published: string;
  file: { url: string; filename: string; size: number; checksum: { algorithm: string; value: string } | null };
  sha1: string | null;
  dependencies: {
    projectId: string | null;
    versionId: string | null;
    name: string | null;
    kind: "required" | "optional" | "incompatible";
    externalUrl: string | null;
  }[];
}

export interface InstallPlan {
  id: string;
  serverId: string;
  items: { title: string; iconUrl: string | null; version: ContentVersion; requested: boolean; replaces: string | null }[];
  problems: string[];
  notes: string[];
}

export interface UpdateInfo {
  key: string;
  title: string;
  current: string | null;
  latest: ContentVersion;
  iconUrl: string | null;
}

export interface FileEntry {
  name: string;
  path: string;
  dir: boolean;
  size: number;
  modified: string | null;
}

export interface TextFile {
  content: string;
  modified: string | null;
}

export interface Detected {
  path: string;
  name: string;
  kind: ServerKind | null;
  version: string | null;
  build: string | null;
  launch: LaunchTarget | null;
  port: number | null;
  looksLikeServer: boolean;
}

export interface ForkEntry {
  name: string;
  path: string;
  exists: boolean;
  kind: ServerKind | null;
  version: string | null;
  maxRamMb: number | null;
  javaPath: string | null;
  startupParameters: string | null;
  startWithFork: boolean;
  schedule: ScheduleEntry[];
  isNetwork: boolean;
}

export interface NetworkMemberView {
  name: string;
  serverId: string | null;
  address: string;
  serverName: string | null;
  kind: ServerKind | null;
}

export interface NetworkView {
  settings: NetworkSettings;
  members: NetworkMemberView[];
  external: { name: string; address: string }[];
  port: number | null;
  hasSecret: boolean;
}

export interface AppInfo {
  version: string;
  platform: string;
  dataDir: string;
  logDir: string;
  totalMemory: number;
  portable: boolean;
}

export type ServerSupport = "required" | "optional" | "unsupported" | "unknown";

export interface PackFile {
  path: string;
  size: number;
  server: ServerSupport;
  included: boolean;
  problem: string | null;
  untrustedHosts: string[];
  sha1: string | null;
  title: string | null;
  clientOnlyOnModrinth: boolean;
  bundled: boolean;
}

export interface OverrideSummary {
  files: number;
  bytes: number;
  jars: number;
}

export interface ModpackPreview {
  path: string;
  name: string;
  versionId: string;
  summary: string | null;
  minecraft: string;
  kind: ServerKind;
  loader: string | null;
  files: PackFile[];
  overrides: OverrideSummary;
  serverOverrides: OverrideSummary;
  clientOverrideFiles: number;
  warnings: string[];
  javaRequirement: JavaRequirement;
}

// -- worlds ------------------------------------------------------------------

/** Settings used once, when a world is first generated. */
export interface Generation {
  seed: string;
  levelType: string;
  structures: boolean;
  hardcore: boolean;
  generatorSettings: string;
}

export interface PendingWorld {
  name: string;
  generation: Generation;
  createdAt: string;
}

export interface WorldInfo {
  name: string;
  active: boolean;
  /** The server has created this world (it has a level.dat). */
  generated: boolean;
  /** Read from the world when generated, otherwise what will be used. */
  generation: Generation | null;
  size: number;
  minecraftVersion: string | null;
  lastPlayed: string | null;
  created: string | null;
  difficulty: string | null;
  spawn: [number, number, number] | null;
  dimensions: string[];
  folders: string[];
}

export interface WorldsView {
  worlds: WorldInfo[];
  active: string;
  running: boolean;
  levelTypes: { value: string; label: string }[];
  defaults: Generation;
}

// -- backups -----------------------------------------------------------------

export type BackupScope = { type: "full" } | { type: "worlds"; names: string[] };
export type BackupReason = "manual" | "scheduled" | "beforeRestore";
export type ScheduledScope = "full" | "activeWorld";

export interface BackupSettings {
  keep: number;
  scheduledScope: ScheduledScope;
}

export interface BackupInfo {
  id: string;
  serverId: string;
  serverName: string;
  createdAt: string;
  scope: BackupScope;
  reason: BackupReason;
  note: string;
  kind: ServerKind;
  version: string;
  entries: string[];
  files: number;
  originalBytes: number;
  size: number;
  path: string;
}

export interface BackupsView {
  backups: BackupInfo[];
  dir: string;
  settings: BackupSettings;
  running: boolean;
  totalBytes: number;
}

/** Applying a modpack to an existing server: how a pack file compares with what is installed. */
export type ApplyAction = "add" | "replace" | "unchanged";

export interface ApplyItem {
  path: string;
  title: string | null;
  size: number;
  server: ServerSupport;
  bundled: boolean;
  action: ApplyAction;
  replaces: string[];
  currentVersion: string | null;
  packVersion: string | null;
  included: boolean;
  problem: string | null;
  clientOnlyOnModrinth: boolean;
}

export interface ExtraItem {
  key: string;
  title: string;
  version: string | null;
}

export interface ApplyPreview {
  name: string;
  versionId: string;
  minecraft: string;
  kind: ServerKind;
  loader: string | null;
  items: ApplyItem[];
  extra: ExtraItem[];
  configFiles: number;
  warnings: string[];
  blocked: string | null;
}

/** Result of testing a server's port from the internet. */
export interface PortCheck {
  ip: string;
  port: number;
  reachable: boolean;
}
