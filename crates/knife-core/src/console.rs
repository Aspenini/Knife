//! Interpreting server log output: startup completion, players joining and
//! leaving, and diagnosing why a server failed.

use regex::Regex;
use serde::Serialize;
use std::sync::LazyLock;

static ANSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;?]*[A-Za-z]|\x1b\][^\x07]*\x07").unwrap());
static DONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Done \(\d+[.,]?\d*\s?m?s\)!").unwrap());
// Pumpkin logs `22:13:25  INFO Server is now running. Connect using port: ...`.
static PUMPKIN_READY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:\d\d:\d\d:\d\d\s+)?INFO\s+Server is now running\.").unwrap());
// `22:13:30  INFO Steve joined the game`
static PUMPKIN_JOIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:\d\d:\d\d:\d\d\s+)?INFO\s+([A-Za-z0-9_.*]{1,17}) joined the game\s*$").unwrap());
static PUMPKIN_LEAVE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:\d\d:\d\d:\d\d\s+)?INFO\s+([A-Za-z0-9_.*]{1,17}) left the game\s*$").unwrap());
static BUNGEE_LISTENING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Listening on /").unwrap());
// `[12:00:00] [Server thread/INFO]: Steve joined the game` / `[12:00:00 INFO]: Steve joined the game`
static JOIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\]: ([A-Za-z0-9_.*]{1,17}) joined the game\s*$").unwrap());
static LEAVE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\]: ([A-Za-z0-9_.*]{1,17}) left the game\s*$").unwrap());
static VELOCITY_JOIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\]: \[connected player\] ([A-Za-z0-9_.*]{1,17}) \([^)]*\) has connected").unwrap());
static VELOCITY_LEAVE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\]: \[connected player\] ([A-Za-z0-9_.*]{1,17}) \([^)]*\) has disconnected").unwrap());
static BUNGEE_JOIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\]: \[([A-Za-z0-9_.*]{1,17})\] <-> ServerConnector \[[^\]]*\] has connected").unwrap());
static BUNGEE_LEAVE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\]: \[([A-Za-z0-9_.*]{1,17})\] disconnected with").unwrap());
static MOD_FAILED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(?:Failure message:\s*)?(.+?) \([a-z0-9_.-]+\) has failed to load correctly").unwrap());
static MOD_JAVA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"requires javaVersion (\d+)").unwrap());
static CLASS_VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"class file version (\d+)(?:\.\d+)?\)").unwrap());

pub fn strip_ansi(s: &str) -> String {
    ANSI.replace_all(s, "").into_owned()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineEvent {
    Started,
    /// The server reported that it could not start (it may not exit by itself).
    StartupFailed,
    Joined(String),
    Left(String),
}

pub fn parse_line(plain: &str) -> Option<LineEvent> {
    if plain.contains("Failed to start the minecraft server") && !plain.contains("<") {
        return Some(LineEvent::StartupFailed);
    }
    if DONE.is_match(plain) && !plain.contains("<") || BUNGEE_LISTENING.is_match(plain) || PUMPKIN_READY.is_match(plain) {
        return Some(LineEvent::Started);
    }
    for (re, join) in [(&JOIN, true), (&LEAVE, false), (&VELOCITY_JOIN, true), (&VELOCITY_LEAVE, false), (&BUNGEE_JOIN, true), (&BUNGEE_LEAVE, false), (&PUMPKIN_JOIN, true), (&PUMPKIN_LEAVE, false)] {
        if let Some(c) = re.captures(plain) {
            let name = c[1].to_string();
            return Some(if join { LineEvent::Joined(name) } else { LineEvent::Left(name) });
        }
    }
    None
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Diagnosis {
    pub code: String,
    pub title: String,
    pub hint: String,
}

fn d(code: &str, title: &str, hint: impl Into<String>) -> Diagnosis {
    Diagnosis { code: code.into(), title: title.into(), hint: hint.into() }
}

/// Explain why a server stopped unexpectedly, based on its last output.
pub fn diagnose(lines: &[String], exit_code: Option<i32>) -> Diagnosis {
    let text: Vec<String> = lines.iter().map(|l| strip_ansi(l)).collect();
    let has = |needle: &str| text.iter().any(|l| l.contains(needle));
    if has("You need to agree to the EULA") {
        return d("eula", "The Minecraft EULA has not been accepted", "Start the server again from Knife and accept the EULA when asked.");
    }
    if let Some(cap) = text.iter().find_map(|l| CLASS_VERSION.captures(l)) {
        if let Ok(v) = cap[1].parse::<u32>() {
            let java = v.saturating_sub(44);
            return d(
                "java_version",
                &format!("This server needs Java {java} or newer"),
                format!("Open Settings, then Java, and choose Automatic or a Java {java} runtime."),
            );
        }
    }
    if let Some(cap) = text.iter().find_map(|l| MOD_JAVA.captures(l)) {
        let java = &cap[1];
        return d(
            "java_version",
            &format!("A mod needs Java {java}"),
            format!("Open Settings, then Java & memory, and choose Automatic or a Java {java} runtime."),
        );
    }
    if has("for invalid dist DEDICATED_SERVER") || has("Environment type CLIENT is not supported") {
        let name = text.iter().find_map(|l| MOD_FAILED.captures(l)).map(|c| c[1].trim().to_string());
        return d(
            "client_mod",
            &match &name {
                Some(n) => format!("{n} is a client-only mod"),
                None => "A client-only mod is installed".to_string(),
            },
            "Client-only mods cannot run on a server. Disable or remove it in Mods, then start again.",
        );
    }
    if let Some(cap) = text.iter().find_map(|l| MOD_FAILED.captures(l)) {
        return d(
            "mod_conflict",
            &format!("{} failed to load", cap[1].trim()),
            "Check the console for the cause, then update, disable or remove the mod in Mods.",
        );
    }
    if has("UnsupportedClassVersionError") || has("Unsupported Java detected") || has("requires running the server with Java") {
        return d("java_version", "The selected Java version is not supported", "Open Settings, then Java, and choose Automatic so Knife picks a compatible runtime.");
    }
    if has("FAILED TO BIND TO PORT") || has("Address already in use") || has("Only one usage of each socket address") || has("BindException") {
        return d("port_in_use", "The server port is already in use", "Another server or program is using this port. Stop it, or change the port in Settings, then Network.");
    }
    if has("Could not reserve enough space for") || has("Invalid maximum heap size") || has("Invalid initial heap size") {
        return d("memory_reserve", "Java could not reserve the configured memory", "Lower the memory in Settings, then Java. 32-bit Java cannot use more than about 1.5 GB.");
    }
    if has("java.lang.OutOfMemoryError") {
        return d("out_of_memory", "The server ran out of memory", "Increase the maximum memory in Settings, then Java, or remove heavy plugins or mods.");
    }
    if has("session.lock: already locked") || has("The directory is already locked") || has("Failed to check session lock") {
        return d("world_locked", "The world is in use by another process", "Another server is using this world folder. Stop it and try again.");
    }
    if has("Unable to access jarfile") || has("Invalid or corrupt jarfile") || has("Error: Could not find or load main class") || has("Error opening zip file") {
        return d("missing_jar", "The server software is missing or damaged", "Reinstall the server software from Settings, then Software.");
    }
    if has("Incompatible mods found") || has("Incompatible mod set") || has("Missing or unsupported mandatory dependencies") || has("requires version") && has("mod") {
        return d("mod_conflict", "A mod is missing a dependency or is incompatible", "Check the console for the mod named in the error, then update or remove it in Mods.");
    }
    if has("Could not load 'plugins") || has("Error occurred while enabling") {
        return d("plugin_error", "A plugin failed to load", "Check the console for the plugin named in the error, then update or disable it in Plugins.");
    }
    if has("Exception in server tick loop") || has("Encountered an unexpected exception") || has("---- Minecraft Crash Report ----") {
        return d("crash_report", "The server crashed", "A crash report was written to the crash-reports folder. Open it from Files for details.");
    }
    match exit_code {
        Some(code) => d("exit_code", &format!("The server exited unexpectedly (code {code})"), "Review the last console lines for the cause."),
        None => d("terminated", "The server process was terminated", "The process was ended by the operating system or another program."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_events() {
        assert_eq!(parse_line("[12:00:01] [Server thread/INFO]: Done (3.456s)! For help, type \"help\""), Some(LineEvent::Started));
        assert_eq!(parse_line("[12:00:01 INFO]: Done (12,3s)! For help, type \"help\""), Some(LineEvent::Started));
        assert_eq!(parse_line("[12:00:01 INFO]: Done (1.23s)!"), Some(LineEvent::Started));
        let neo = vec![
            "\t- Cobblemon (cobblemon) is missing a feature it requires to run".to_string(),
            "\t  It requires javaVersion 21 or above, and below 21.999999 but 25.0.4.1 is available".to_string(),
        ];
        assert_eq!(parse_line("[20:12:08] [main/ERROR] [net.minecraft.server.Main/FATAL]: Failed to start the minecraft server"), Some(LineEvent::StartupFailed));
        let forge = vec![
            "\tCIT Resewn (citresewn) has failed to load correctly".to_string(),
            "java.lang.RuntimeException: Attempted to load class net/minecraft/client/gui/screens/Screen for invalid dist DEDICATED_SERVER".to_string(),
        ];
        let d = diagnose(&forge, Some(1));
        assert_eq!(d.code, "client_mod");
        assert!(d.title.contains("CIT Resewn"));
        let d = diagnose(&forge[..1], Some(1));
        assert_eq!(d.code, "mod_conflict");
        let d = diagnose(&["\tFailure message: CIT Resewn (citresewn) has failed to load correctly".to_string()], Some(1));
        assert_eq!(d.title, "CIT Resewn failed to load");
        let d = diagnose(&neo, Some(0));
        assert_eq!(d.code, "java_version");
        assert!(d.title.contains("Java 21"));
        assert_eq!(parse_line("[12:00:00] [Server thread/INFO]: Steve joined the game"), Some(LineEvent::Joined("Steve".into())));
        assert_eq!(parse_line("[12:00:00 INFO]: Alex_2 left the game"), Some(LineEvent::Left("Alex_2".into())));
        // Chat cannot spoof join messages.
        assert_eq!(parse_line("[12:00:00 INFO]: <Steve> Bob joined the game"), None);
        // Pumpkin
        assert_eq!(parse_line("22:13:25  INFO Server is now running. Connect using port: Java Edition: 0.0.0.0:25999"), Some(LineEvent::Started));
        assert_eq!(parse_line("22:13:30  INFO Steve joined the game"), Some(LineEvent::Joined("Steve".into())));
        assert_eq!(parse_line("INFO Alex_2 left the game"), Some(LineEvent::Left("Alex_2".into())));
        assert_eq!(parse_line("22:13:30  INFO <Steve> Server is now running."), None);
        assert_eq!(parse_line("22:13:30  INFO <Steve> Bob joined the game"), None);
        assert_eq!(parse_line("[12:00:00 INFO]: [connected player] Steve (/127.0.0.1:5000) has connected"), Some(LineEvent::Joined("Steve".into())));
        assert_eq!(strip_ansi("\x1b[33;1mWARN\x1b[m text"), "WARN text");
    }

    #[test]
    fn diagnoses() {
        let l = |s: &str| vec![s.to_string()];
        assert_eq!(diagnose(&l("java.lang.UnsupportedClassVersionError: net/minecraft/server/Main has been compiled by a more recent version of the Java Runtime (class file version 65.0), this version of the Java Runtime only recognizes class file versions up to 52.0"), Some(1)).title, "This server needs Java 21 or newer");
        assert_eq!(diagnose(&l("**** FAILED TO BIND TO PORT!"), Some(1)).code, "port_in_use");
        assert_eq!(diagnose(&l("[ServerMain/WARN]: You need to agree to the EULA in order to run the server."), Some(0)).code, "eula");
        assert_eq!(diagnose(&[], Some(3)).code, "exit_code");
    }
}
