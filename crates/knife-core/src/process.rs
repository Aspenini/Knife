//! Process spawning helpers.

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Prevent a console window from flashing up on Windows.
pub fn hide_window_std(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

pub fn hide_window(cmd: &mut tokio::process::Command) {
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// Run an installer-style process, streaming its output into a callback, with cancellation.
pub async fn run_streaming(
    mut cmd: tokio::process::Command,
    task: &crate::tasks::TaskHandle,
    mut on_line: impl FnMut(&str),
) -> crate::error::Result<std::process::ExitStatus> {
    use tokio::io::{AsyncBufReadExt, BufReader};
    hide_window(&mut cmd);
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn()?;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let mut out = BufReader::new(stdout).lines();
    let mut err = BufReader::new(stderr).lines();
    let (mut out_done, mut err_done) = (false, false);
    while !(out_done && err_done) {
        tokio::select! {
            l = out.next_line(), if !out_done => match l? { Some(l) => on_line(&l), None => out_done = true },
            l = err.next_line(), if !err_done => match l? { Some(l) => on_line(&l), None => err_done = true },
            _ = task.token().cancelled() => {
                let _ = child.kill().await;
                return Err(crate::error::Error::Cancelled);
            }
        }
    }
    Ok(child.wait().await?)
}
