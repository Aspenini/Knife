# Knife

A local-first desktop app for running Minecraft servers on Windows, Linux and macOS. Create a server, configure it and start playing in a few minutes, without touching a terminal, Java flags or config files.

Knife is a modern replacement for [Fork](https://github.com/ForkGG/Fork), and it can import Fork's servers.

## Features

- **Server software:** Vanilla, Paper, Purpur, Spigot (built with BuildTools), Fabric, Forge and NeoForge, plus the Velocity, Waterfall and BungeeCord proxies. Downloads come from each project's official API and are checked against the published SHA-1, SHA-256 or MD5 when one exists.
- **Pumpkin (experimental):** [Pumpkin](https://github.com/Pumpkin-MC/Pumpkin) is a Minecraft server written in Rust. It runs as a native program, so it needs no Java and no EULA file. Knife lists Pumpkin's versioned GitHub releases (not the rolling `nightly` and `canary` builds), downloads the executable for your operating system and processor (Windows, Linux and macOS on x86-64 and ARM64; the baseline x86-64 build, not the AVX2 `v3` one), and checks it against the release's `checksums.sha256` and GitHub's own SHA-256 digest. Settings edits `pumpkin.toml` (port, bind address, MOTD, max players, difficulty, game mode, seed, world folder, view distance, whitelist, online mode, resource pack and more), keeping its comments and every key Knife doesn't show. New Pumpkin servers start with telemetry and the Bedrock listener turned off; both can be turned on under Settings, then Network. Console, start/stop, players (lists in `data/`), backups, the server icon and proxy forwarding (Velocity or BungeeCord) work as for the Java servers. Pumpkin folders can be imported.
- **Java:** finds installed runtimes, picks one that suits the Minecraft version, and downloads Eclipse Temurin when nothing suitable is installed.
- **Lifecycle:** create, import, duplicate, rename, reorder and delete servers, and run several at once. Start, graceful stop, restart and force stop. Restart after a crash (capped, and never for startup failures), start with Knife, and daily start/stop/restart/backup schedules with in-game warnings.
- **Join addresses:** click the address under a server's name to copy how players reach it: this computer, the local network, and (once you turn it on) your public address for players elsewhere, with a reminder of the port to forward. The local address is read from the system without sending anything; the public one is asked of a public IP service (ipify, with icanhazip and Amazon's checkip as fallbacks) only when that setting is on. "Test from the internet" checks port forwarding for a running server: ifconfig.co tries a TCP connection to the server's port on your public address (it only tests the address the request comes from), and Knife lists what to check if it fails: the router forward, Windows Firewall, and shared provider addresses (CGNAT).
- **Console:** live output with ANSI colours, command history, search (Ctrl+F) and quick commands. Shows uptime, CPU, memory and player count. When a server fails to start or crashes, Knife explains why (EULA, wrong Java, port in use, out of memory, locked world, broken mod) and suggests a fix.
- **Worlds:** keep several worlds per server and choose which one it loads. A new world gets its own seed, world type, structures, hardcore and flat-world settings, applied when the server first generates it. Generated worlds show the settings they were created with (read from the world itself, seed included), plus version, difficulty, spawn, dimensions and size. Each world has its own game rules, changed live through commands for the loaded world and in the world's files for the others. Worlds can be imported from a folder or a `.zip` (a singleplayer save or a backup), renamed (with Bukkit's `_nether`/`_the_end` folders) and moved to the trash.
- **Backups:** back up the whole server or chosen worlds as `.zip` files, also while it runs (saving pauses until the copy is done). Restore replaces the files only once the backup has been fully extracted, rolls back if anything fails, and by default backs up the current state first. Backups can be scheduled, and the oldest automatic ones are pruned; backups you make yourself are never deleted. Each zip carries a `knife-backup.json` describing it.
- **Configuration:** graphical editors for `server.properties` (general, world, players, network, resource pack), server icon, memory and JVM options. Edits keep comments, ordering and any keys Knife doesn't know about.
- **Files:** a file browser and editor with syntax highlighting for properties, YAML, JSON and TOML. Syntax is checked before saving, changes made by other programs are detected, and deleted files go to the system trash.
- **Players:** online players, kick, ban/unban (by name or IP), operators, the whitelist and game mode. Changes go through commands while the server runs and straight to the JSON files while it is stopped.
- **Plugins and mods:** search Modrinth and Hangar for content that matches the server's loader and version. Knife resolves required dependencies, refuses incompatible files, verifies downloads, and supports updates, enable/disable and removal. Local `.jar` files can be added too.
- **Modpacks:** import a Modrinth `.mrpack` (pick it or drag it onto the window). Knife works out the Minecraft version and loader, installs the right server software, and downloads the pack's server-side files in parallel, verifying each one's hash. Client-only mods are left out. Many packs mark every mod as server-side, so Knife also checks each file (including jars bundled in the pack) against Modrinth's own project data and unticks the ones Modrinth lists as client-only. Files that don't say whether they work on a server are flagged, and you can include or exclude any file before installing. `overrides/` and then `server-overrides/` are applied; `client-overrides/` is skipped. Unsafe paths, links and oversized archives are rejected. A failed or cancelled install leaves nothing behind.
- **Apply a modpack to an existing server:** under Mods, *Apply modpack* compares a `.mrpack` with the server and shows which mods it would change to the pack's version, which it would add, and which already match. Use it to undo mod updates so the server matches players' clients again, or to move to a new pack version. Mods the pack doesn't have are kept unless you choose to remove them, and the pack's config files are applied only if you ask. Everything is downloaded before anything on the server changes, replaced jars go to the trash, and packs for another loader or Minecraft version are refused.
- **Proxy networks:** attach Knife servers or external addresses to a Velocity/BungeeCord/Waterfall proxy and set the try order. Knife configures modern (Velocity secret) or legacy forwarding on the backends and binds them to localhost. Starting a proxy starts its backends first.
- **Tray:** a tray icon shows the window, lists the servers that are running and quits Knife (asking first when servers are running). Turn on *Close button minimizes to tray* in Settings to keep Knife and its servers running in the background when the window is closed.
- **Fork import:** reads Fork's `entities.json` and imports servers in place, carrying over memory, Java path, startup parameters, start-with-Fork and schedules. Fork 2's database is detected, but its servers have to be imported by folder.

Everything runs locally. There are no accounts and no Knife servers. The only network traffic goes to the official download APIs, Mojang (player UUID lookups), Modrinth/Hangar (content) and GitHub (checking for a new Knife release, which you can turn off in Settings).

## Layout

```
crates/knife-core   Library with all server management (no Tauri dependency)
src-tauri           Tauri 2 shell: commands, events, window
src                 Svelte 5 + TypeScript UI (Tailwind CSS, Bits UI, xterm.js, CodeMirror)
```

The Tauri crate only translates between the UI and `knife-core`. Any other front end (a CLI, a test harness) can drive `knife_core::Knife` directly.

## Building

### Prerequisites

| | |
|---|---|
| Rust | stable, 1.85 or newer (`rustup`) |
| Node.js | 20 or newer |
| Windows | Microsoft C++ Build Tools, WebView2 (preinstalled on Windows 10/11) |
| macOS | Xcode Command Line Tools |
| Linux | `libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev` (Debian/Ubuntu names) |

Java is not needed to build Knife. Knife downloads Java itself at runtime.

### Develop

```sh
npm install
npm run tauri dev
```

### Release build

```sh
just build
```

This needs [`just`](https://github.com/casey/just). It writes `target/dist/Knife-<version>-<os>-<arch>/` and a matching `.zip`, ready to ship, and on Windows also `Knife-<version>-windows-<arch>-setup.exe`.

The installer installs for the current user, without an administrator prompt, into `%LOCALAPPDATA%\Knife`, and adds a Start menu shortcut. The installed app keeps its data in the normal per-user data folder (see [Where things live](#where-things-live)). Running a newer installer over it keeps servers and settings. Uninstalling keeps the data unless you tick "Delete the application data"; if servers are stored in the data folder, the uninstaller then asks again before deleting them. The first build downloads NSIS into Tauri's cache.

In the portable copy, on Windows and Linux, the folder holds the executable and a `portable` marker, which makes Knife keep its settings, servers, Java and logs in a `data` folder beside it. Delete the marker to use the normal per-user data folder instead. To update a portable copy, copy the new zip's files over the folder; the `data` folder is kept. On macOS the folder holds `Knife.app`, which uses the normal data folder. The Linux build still needs WebKitGTK installed on the system.

### Installers

```sh
npm run tauri build
```

Installers end up in `target/release/bundle/`: NSIS and MSI on Windows, `.app` and `.dmg` on macOS, AppImage, `.deb` and `.rpm` on Linux. Each platform has to be built on that platform.

> `cargo check` or `cargo build` on `src-tauri` alone needs a `dist/` folder. Run `npm run build` once first.

### Tests

```sh
cargo test -p knife-core          # unit tests (offline)
npm run check                     # TypeScript / Svelte type checks
```

The end-to-end test downloads real server software and Java. It creates a server, refuses to start before the EULA is accepted, edits properties (and checks that unknown keys and comments survive), starts the server, pings it, sends commands, changes game rules live and offline, stops it gracefully and deletes it.

```sh
KNIFE_E2E=1 cargo test -p knife-core --test e2e -- --nocapture
# pick the software:
KNIFE_E2E=1 KNIFE_E2E_KIND=fabric KNIFE_E2E_VERSION=1.21.4 cargo test -p knife-core --test e2e -- --nocapture
# a proxy network (Velocity by default; KNIFE_E2E_PROXY=bungeecord or waterfall),
# with a player logging in through the proxy to a Paper backend:
KNIFE_E2E=1 cargo test -p knife-core --test e2e_network -- --nocapture
# several worlds and backups on one server (Paper by default; KNIFE_E2E_KIND to change):
KNIFE_E2E=1 cargo test -p knife-core --test e2e_worlds -- --nocapture
# download Pumpkin for this computer from GitHub, configure it, boot it and stop it:
KNIFE_E2E=1 cargo test -p knife-core --test e2e_pumpkin -- --nocapture
# install a popular Hangar plugin on Paper and check that it loads:
KNIFE_E2E=1 cargo test -p knife-core --test e2e_content -- --nocapture
# install and boot a real modpack:
KNIFE_E2E=1 KNIFE_E2E_MRPACK=/path/to/pack.mrpack cargo test -p knife-core --test e2e modpack -- --nocapture
# apply a pack to an existing server (real Modrinth files, no server boot):
KNIFE_E2E=1 cargo test -p knife-core --test e2e_apply_modpack -- --nocapture
# optionally exclude files, as you would by unticking them:
#   KNIFE_E2E_EXCLUDE=mods/a.jar,mods/b.jar
```

## Releases and updates

Knife doesn't update itself, so there's no updater and no signing key. On launch (and from Settings → About) it asks GitHub for the latest published release of `Aspenini/Knife` and, if it's newer, links to the release page. Users download the new installer or portable zip from there. Installing over an existing copy keeps all servers and settings.

To release:

1. Set the new version in `src-tauri/tauri.conf.json`, in `[workspace.package]` in the root `Cargo.toml` (the update check compares against this one) and in `package.json`.
2. Build on each platform with `just build` (the portable zip, plus the installer on Windows, in `target/dist/`). For macOS `.dmg` or Linux AppImage, `.deb` and `.rpm` packages, run `npm run tauri build` (in `target/release/bundle/`).
3. Create a GitHub release tagged `v<version>`, upload the files and publish it. Drafts and pre-releases are ignored by the update check.

If you fork Knife, change `LATEST_RELEASE_API` in `crates/knife-core/src/release.rs` to your repository.

Code signing for Windows (Authenticode) and macOS (Developer ID plus notarization) is optional. Without it, Windows SmartScreen and macOS Gatekeeper warn users the first time they open Knife. Configure it in `bundle.windows` and `bundle.macOS` if you get certificates.

The bundle identifier is `com.aspenini.knife`. Changing it after release moves the app's data folder.

## Where things live

| | Windows | macOS | Linux |
|---|---|---|---|
| App data (settings, server list, Java, caches) | `%APPDATA%\com.aspenini.knife` | `~/Library/Application Support/com.aspenini.knife` | `~/.local/share/com.aspenini.knife` |
| New servers (default) | `<app data>\servers` | same | same |
| Backups (default; can be changed in Settings) | `<app data>\backups\<server id>` | same | same |
| Logs | `<app data>\logs` | same | same |

Knife writes its JSON files atomically and moves corrupt files aside instead of discarding them. Imported servers stay where they are.

## Known limitations

- Spigot's own plugin site (SpigotMC/Spiget) isn't a content source because it publishes no checksums and its downloads sit behind bot protection. Install those plugins with **Add file**.
- Forge and NeoForge behind a proxy need a forwarding mod on the backend. Knife warns about this but doesn't install one.
- Fork 2 (`ForkApp`) installations are only detected.
- Quilt modpacks aren't supported, because Knife has no Quilt server type.
- The Modrinth check only knows about mods published on Modrinth. A client-only mod bundled from elsewhere can still stop a modded server from starting; Knife then names the mod in the crash message so you can disable it in Mods.
- Modded servers (Fabric, Forge, NeoForge) run on exactly the Java version Mojang ships for their Minecraft release, because many mods refuse newer Java.
- Pumpkin is early software: many vanilla features are missing, and each release supports one Minecraft version (the tag `0.3.0+26.4-26.70` is Pumpkin 0.3.0 for Java Edition 26.4). It can't run Bukkit/Paper plugins or mods. Its own plugins (`.wasm` on any system, or a native `.dll`/`.so`/`.dylib` built for yours) aren't listed on Modrinth or Hangar, so the Plugins tab has no Browse or update check: add plugin files there, and switch them off or remove them. Knife checks that a file really is WebAssembly or a library for this system, and switches plugins off with Pumpkin's own `.deactivated` suffix. It can't tell which Pumpkin version a plugin was built for, and a mismatched native plugin can crash the server. There is no Worlds tab either: choose the world folder and seed under Settings, then World, and use Files for anything else. Game rules are changed with the `gamerule` command. Pumpkin's releases have no build for Intel Macs since 0.2.0, so Knife offers no versions there, and the musl Linux builds aren't used.

## License

MIT. See [LICENSE](LICENSE).
