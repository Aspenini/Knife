//! Spigot does not distribute server jars; it is compiled locally with the
//! official BuildTools.

use super::{install_error, java_cmd, Catalog, GameVersion, InstallOutcome, InstallRequest};
use crate::error::{Error, Result};
use crate::model::LaunchTarget;
use crate::process::run_streaming;
use crate::tasks::TaskHandle;
use crate::version;

const VERSIONS: &str = "https://hub.spigotmc.org/versions/";
const BUILDTOOLS: &str = "https://hub.spigotmc.org/jenkins/job/BuildTools/lastSuccessfulBuild/artifact/target/BuildTools.jar";

pub async fn versions(c: &Catalog) -> Result<Vec<GameVersion>> {
    let html = c.text(VERSIONS).await?;
    let html = html.as_str().unwrap_or_default();
    let mut out: Vec<String> = html
        .split("href=\"")
        .skip(1)
        .filter_map(|s| s.split('"').next())
        .filter_map(|s| s.strip_suffix(".json"))
        .filter(|s| s.contains('.') && s.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false))
        .filter(|s| version::at_least(s, "1.8"))
        .map(str::to_string)
        .collect();
    out.sort_by(|a, b| version::compare(b, a));
    out.dedup();
    Ok(out.into_iter().map(|id| GameVersion { stable: !version::is_prerelease(&id), id }).collect())
}

pub async fn install(c: &Catalog, req: &InstallRequest<'_>, task: &TaskHandle) -> Result<InstallOutcome> {
    let work = req.work_dir.join("buildtools");
    tokio::fs::create_dir_all(&work).await?;
    let jar = work.join("BuildTools.jar");
    task.stage("Downloading Spigot BuildTools");
    // Jenkins does not publish a checksum for BuildTools.
    c.http.download(BUILDTOOLS, &jar, None, task).await?;
    task.stage(format!("Compiling Spigot {} (this usually takes 3-10 minutes)", req.version));
    let mut cmd = java_cmd(req.java, &work);
    cmd.arg("-jar")
        .arg(&jar)
        .arg("--nogui")
        .arg("--rev")
        .arg(req.version)
        .arg("--compile")
        .arg("SPIGOT")
        .arg("--output-dir")
        .arg(req.dir)
        .arg("--final-name")
        .arg("server.jar");
    let mut log: Vec<String> = Vec::new();
    let mut steps = 0u32;
    let status = run_streaming(cmd, task, |line| {
        if log.len() > 300 {
            log.remove(0);
        }
        log.push(line.to_string());
        // BuildTools prints many progress lines; use them as a coarse progress signal.
        steps += 1;
        if steps.is_multiple_of(25) {
            task.fraction((steps as f64 / 4000.0).min(0.95));
        }
    })
    .await?;
    if !status.success() {
        let needs_git = log.iter().any(|l| l.to_ascii_lowercase().contains("git"));
        let mut err = install_error("Spigot BuildTools", &log);
        if needs_git && !cfg!(windows) {
            if let Error::Install(msg) = &mut err {
                msg.push_str("\nBuildTools needs Git. Install git with your package manager and try again.");
            }
        }
        return Err(err);
    }
    if !req.dir.join("server.jar").is_file() {
        return Err(Error::Install("BuildTools finished but did not produce a server jar".into()));
    }
    Ok(InstallOutcome { launch: LaunchTarget::default(), build: None })
}
