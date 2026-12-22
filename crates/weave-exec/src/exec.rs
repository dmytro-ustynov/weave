//! `ext.exec`: run a program or a shell command on the machine running
//! Weave. Off unless the operator turns it on (`--allow-exec`), because a
//! shared scenario could otherwise run anything.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;

use crate::StepError;

pub struct Command {
    /// Program and arguments, or one shell line.
    pub program: Option<(String, Vec<String>)>,
    pub shell: Option<String>,
    pub cwd: std::path::PathBuf,
    pub env: Vec<(String, String)>,
    pub stdin: Option<String>,
    pub timeout: Duration,
}

fn err(e: impl std::fmt::Display) -> StepError {
    StepError::Net(format!("exec: {e}"))
}

/// `sh -c <line>`, or `cmd /S /C "<line>"` on Windows.
#[cfg(not(windows))]
fn shell(line: &str) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new("sh");
    cmd.arg("-c").arg(line);
    cmd
}

#[cfg(windows)]
fn shell(line: &str) -> tokio::process::Command {
    // cmd.exe does its own parsing: pass the line verbatim instead of letting
    // Rust escape quotes in it the way C programs expect.
    let comspec = std::env::var_os("ComSpec").unwrap_or_else(|| "cmd.exe".into());
    let mut cmd = tokio::process::Command::new(comspec);
    cmd.raw_arg(format!("/D /S /C \"{line}\""));
    cmd
}

pub async fn run(c: Command) -> Result<Value, StepError> {
    let mut cmd = match (&c.program, &c.shell) {
        (Some((prog, args)), _) => {
            let mut cmd = tokio::process::Command::new(prog);
            cmd.args(args);
            cmd
        }
        (None, Some(line)) => shell(line),
        (None, None) => return Err(StepError::Params("give 'command' or 'shell'".into())),
    };
    if !Path::new(&c.cwd).is_dir() {
        weave_schema::private_fs::create_dir_all(&c.cwd).map_err(err)?;
    }
    cmd.current_dir(&c.cwd)
        .envs(c.env.iter().map(|(k, v)| (k, v)))
        .stdin(if c.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(err)?;
    if let (Some(text), Some(mut pipe)) = (c.stdin, child.stdin.take()) {
        tokio::spawn(async move {
            let _ = pipe.write_all(text.as_bytes()).await;
        });
    }
    let out = tokio::time::timeout(c.timeout, child.wait_with_output())
        .await
        .map_err(|_| {
            err(format!(
                "still running after {}s, stopped",
                c.timeout.as_secs()
            ))
        })?
        .map_err(err)?;
    let text = |b: &[u8]| {
        let s = String::from_utf8_lossy(b);
        s.strip_suffix('\n').unwrap_or(&s).to_owned()
    };
    Ok(json!({
        "code": out.status.code(),
        "stdout": text(&out.stdout),
        "stderr": text(&out.stderr),
    }))
}
