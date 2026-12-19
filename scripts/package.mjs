// Build ready-to-ship copies of Knife into target/dist:
//   target/dist/Knife-<version>-<os>-<arch>/            the portable folder
//   target/dist/Knife-<version>-<os>-<arch>.zip         the same, zipped
//   target/dist/Knife-<version>-windows-<arch>-setup.exe the installer (Windows only)
//
// The portable copy keeps its data next to it; the installed app uses the normal
// per-user data folder. Run with `just build` (or `node scripts/package.mjs`).

import { execFileSync, execSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync, chmodSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const conf = JSON.parse(readFileSync(join(root, "src-tauri", "tauri.conf.json"), "utf8"));
const version = conf.version;
const platform = process.platform;
const os = { win32: "windows", darwin: "macos", linux: "linux" }[platform] ?? platform;
const arch = { x64: "x64", arm64: "arm64" }[process.arch] ?? process.arch;
const name = `Knife-${version}-${os}-${arch}`;
const distDir = join(root, "target", "dist");
const outDir = join(distDir, name);
const zipPath = join(distDir, `${name}.zip`);
const setupPath = join(distDir, `${name}-setup.exe`);
function run(cmd, args, opts = {}) {
  console.log(`> ${cmd} ${args.join(" ")}`);
  execFileSync(cmd, args, { cwd: root, stdio: "inherit", ...opts });
}

// npm is a script shim on Windows, so it runs through the shell (fixed arguments only).
function npm(args) {
  const line = `npm ${args.join(" ")}`;
  console.log(`> ${line}`);
  execSync(line, { cwd: root, stdio: "inherit" });
}

// 1. Dependencies and a release build. The frontend is built by Tauri's
//    beforeBuildCommand and embedded in the executable.
if (!existsSync(join(root, "node_modules"))) npm(["ci"]);
// macOS ships as an .app bundle and Windows also gets an NSIS installer (Tauri fetches
// NSIS itself on first use). On Linux the executable is the whole app.
const bundleArgs = { darwin: ["--bundles", "app"], win32: ["--bundles", "nsis"] }[platform] ?? ["--no-bundle"];
npm(["run", "tauri", "--", "build", ...bundleArgs]);

// 2. Assemble the folder.
rmSync(outDir, { recursive: true, force: true });
rmSync(zipPath, { force: true });
rmSync(setupPath, { force: true });
mkdirSync(outDir, { recursive: true });

const release = join(root, "target", "release");
if (platform === "darwin") {
  const app = join(release, "bundle", "macos", "Knife.app");
  if (!existsSync(app)) throw new Error(`Build output not found: ${app}`);
  cpSync(app, join(outDir, "Knife.app"), { recursive: true, verbatimSymlinks: true });
} else {
  const exe = join(release, platform === "win32" ? "knife.exe" : "knife");
  if (!existsSync(exe)) throw new Error(`Build output not found: ${exe}`);
  const dest = join(outDir, platform === "win32" ? "Knife.exe" : "knife");
  cpSync(exe, dest);
  if (platform !== "win32") chmodSync(dest, 0o755);
  // The marker keeps settings, servers, Java and logs in ./data next to the app.
  // (A macOS .app cannot write inside itself, so it uses the normal data folder.)
  writeFileSync(
    join(outDir, "portable"),
    "This file makes Knife portable: its settings, servers, Java runtimes and logs are kept in the\n" +
      "\"data\" folder next to it. Delete this file to use the normal per-user data folder instead.\n",
  );
}
for (const f of ["README.md", "LICENSE"]) cpSync(join(root, f), join(outDir, f));

// 3. Zip it, with the folder at the top level of the archive.
if (platform === "win32") {
  // Windows' own bsdtar writes zip archives (Git's GNU tar on PATH cannot).
  const tar = join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe");
  run(tar, ["-a", "-c", "-f", zipPath, "-C", distDir, name]);
} else if (platform === "darwin") {
  run("ditto", ["-c", "-k", "--sequesterRsrc", "--keepParent", outDir, zipPath]);
} else {
  run("zip", ["-r", "-y", "-q", zipPath, name], { cwd: distDir });
}

// 4. The installer, renamed to match the portable files.
if (platform === "win32") {
  const nsisDir = join(release, "bundle", "nsis");
  const built = existsSync(nsisDir) ? readdirSync(nsisDir).find((f) => f.startsWith(`${conf.productName}_${version}_`) && f.endsWith("-setup.exe")) : undefined;
  if (!built) throw new Error(`Installer not found in ${nsisDir}`);
  cpSync(join(nsisDir, built), setupPath);
}

console.log(`\nBuild ready:\n  ${outDir}\n  ${zipPath}${platform === "win32" ? `\n  ${setupPath}` : ""}`);
