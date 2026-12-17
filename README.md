# Knife

A local-first desktop app for running Minecraft servers on Windows, Linux and macOS. Create a server, configure it and start playing in a few minutes, without touching a terminal, Java flags or config files.

Knife is a modern replacement for [Fork](https://github.com/ForkGG/Fork), and it can import Fork's servers.

## Features

- **Server software:** Vanilla, Paper, Purpur, Spigot (built with BuildTools), Fabric, Forge and NeoForge, plus the Velocity, Waterfall and BungeeCord proxies. Downloads come from each project's official API and are checked against the published SHA-1, SHA-256 or MD5 when one exists.
- **Java:** finds installed runtimes, picks one that suits the Minecraft version, and downloads Eclipse Temurin when nothing suitable is installed.
- **Lifecycle:** create, import, duplicate, rename, reorder and delete servers, and run several at once. Start, graceful stop, restart and force stop. Restart after a crash (capped, and never for startup failures), start with Knife, and daily start/stop/restart schedules with in-game warnings.
- **Console:** live output with ANSI colours, command history, search (Ctrl+F) and quick commands. Shows uptime, CPU, memory and player count. When a server fails to start or crashes, Knife explains why (EULA, wrong Java, port in use, out of memory, locked world, broken mod) and suggests a fix.
- **Configuration:** graphical editors for `server.properties` (general, world, players, network, resource pack), game rules (live through commands, offline through `level.dat`), server icon, memory and JVM options. Edits keep comments, ordering and any keys Knife doesn't know about.
- **Files:** a file browser and editor with syntax highlighting for properties, YAML, JSON and TOML. Syntax is checked before saving, changes made by other programs are detected, and deleted files go to the system trash.
- **Players:** online players, kick, ban/unban (by name or IP), operators, the whitelist and game mode. Changes go through commands while the server runs and straight to the JSON files while it is stopped.
- **Plugins and mods:** search Modrinth and Hangar for content that matches the server's loader and version. Knife resolves required dependencies, refuses incompatible files, verifies downloads, and supports updates, enable/disable and removal. Local `.jar` files can be added too.
- **Modpacks:** import a Modrinth `.mrpack` (pick it or drag it onto the window). Knife works out the Minecraft version and loader, installs the right server software, and downloads the pack's server-side files in parallel, verifying each one's hash. Client-only mods are left out. Many packs mark every mod as server-side, so Knife also checks each file (including jars bundled in the pack) against Modrinth's own project data and unticks the ones Modrinth lists as client-only. Files that don't say whether they work on a server are flagged, and you can include or exclude any file before installing. `overrides/` and then `server-overrides/` are applied; `client-overrides/` is skipped. Unsafe paths, links and oversized archives are rejected. A failed or cancelled install leaves nothing behind.
- **Proxy networks:** attach Knife servers or external addresses to a Velocity/BungeeCord/Waterfall proxy and set the try order. Knife configures modern (Velocity secret) or legacy forwarding on the backends and binds them to localhost. Starting a proxy starts its backends first.
- **Fork import:** reads Fork's `entities.json` and imports servers in place, carrying over memory, Java path, startup parameters, start-with-Fork and schedules. Fork 2's database is detected, but its servers have to be imported by folder.

Everything runs locally. There are no accounts and no Knife servers. The only network traffic goes to the official download APIs, Mojang (player UUID lookups), Modrinth/Hangar (content) and, if you configure one, your update endpoint.

## Layout

```
crates/knife-core   Library with all server management (no Tauri dependency)
src-tauri           Tauri 2 shell: commands, events, window, updater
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

### Portable build

```sh
just build
```

This needs [`just`](https://github.com/casey/just). It writes `target/dist/Knife-<version>-<os>-<arch>/` and a matching `.zip`, ready to ship. On Windows and Linux the folder holds the executable and a `portable` marker, which makes Knife keep its settings, servers, Java and logs in a `data` folder beside it. Delete the marker to use the normal per-user data folder instead. In portable mode the updater is turned off; update by replacing the executable. On macOS the folder holds `Knife.app`, which uses the normal data folder. The Linux build still needs WebKitGTK installed on the system.

### Installers

```sh
npm run tauri build
```

Installers end up in `target/release/bundle/`: NSIS and MSI on Windows, `.app` and `.dmg` on macOS, AppImage, `.deb` and `.rpm` on Linux. Each platform has to be built on that platform (or in CI, see `.github/workflows/build.yml`).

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
# install and boot a real modpack:
KNIFE_E2E=1 KNIFE_E2E_MRPACK=/path/to/pack.mrpack cargo test -p knife-core --test e2e modpack -- --nocapture
# optionally exclude files, as you would by unticking them:
#   KNIFE_E2E_EXCLUDE=mods/a.jar,mods/b.jar
```

## Releases and the updater

Knife uses the Tauri updater with signed update bundles. Before the first public release:

1. **Set the update endpoint.** `plugins.updater.endpoints` in `src-tauri/tauri.conf.json` currently points to the placeholder `https://releases.invalid/knife/latest.json`, which never resolves. Replace it with the URL where you'll publish `latest.json` (for GitHub Releases, `https://github.com/<owner>/<repo>/releases/latest/download/latest.json`).
2. **Signing key.** A key pair was generated with `npx tauri signer generate -w ~/.tauri/knife.key`, and its public key is already in `tauri.conf.json`. Keep `~/.tauri/knife.key` private and out of the repository. Give it to the build as `TAURI_SIGNING_PRIVATE_KEY` (plus `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` if you set a password). If you generate a new key, update `pubkey` too.
3. Code signing for Windows (Authenticode) and macOS (Developer ID plus notarization) is separate from updater signing. Configure it in `bundle.windows` and `bundle.macOS` when you have certificates.

The bundle identifier is `app.knife.manager`. Changing it after release moves the app's data folder.

## Where things live

| | Windows | macOS | Linux |
|---|---|---|---|
| App data (settings, server list, Java, caches) | `%APPDATA%\app.knife.manager` | `~/Library/Application Support/app.knife.manager` | `~/.local/share/app.knife.manager` |
| New servers (default) | `<app data>\servers` | same | same |
| Logs | `<app data>\logs` | same | same |

Knife writes its JSON files atomically and moves corrupt files aside instead of discarding them. Imported servers stay where they are.

## Known limitations

- Spigot's own plugin site (SpigotMC/Spiget) isn't a content source because it publishes no checksums and its downloads sit behind bot protection. Install those plugins with **Add file**.
- Forge and NeoForge behind a proxy need a forwarding mod on the backend. Knife warns about this but doesn't install one.
- Fork 2 (`ForkApp`) installations are only detected.
- Quilt modpacks aren't supported, because Knife has no Quilt server type.
- The Modrinth check only knows about mods published on Modrinth. A client-only mod bundled from elsewhere can still stop a modded server from starting; Knife then names the mod in the crash message so you can disable it in Mods.
- Modded servers (Fabric, Forge, NeoForge) run on exactly the Java version Mojang ships for their Minecraft release, because many mods refuse newer Java.

## License

MIT. See [LICENSE](LICENSE).
