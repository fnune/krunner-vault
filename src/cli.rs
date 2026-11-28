use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;
use zeroize::Zeroizing;

use crate::backend::{Error, Result};

pub struct Cli {
    name: &'static str,
    command: PathBuf,
    args: Vec<String>,
    env: Vec<(&'static str, String)>,
}

pub struct Output {
    pub success: bool,
    pub stdout: Zeroizing<Vec<u8>>,
    pub stderr: String,
}

impl Cli {
    pub fn new(name: &'static str, command: PathBuf) -> Self {
        Cli {
            name,
            command,
            args: Vec::new(),
            env: Vec::new(),
        }
    }

    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    pub fn env(mut self, key: &'static str, value: impl Into<String>) -> Self {
        self.env.push((key, value.into()));
        self
    }

    pub async fn run(&self, args: &[&str], timeout: Duration) -> Result<Output> {
        let label = format!("{} {}", self.name, args.first().unwrap_or(&""));
        let child = Command::new(&self.command)
            .args(&self.args)
            .args(args)
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| Error::new(format!("starting {}: {e}", self.command.display())))?;
        let output = tokio::time::timeout(timeout, child.wait_with_output())
            .await
            .map_err(|_| {
                Error::new(format!(
                    "{label} did not finish within {}s",
                    timeout.as_secs()
                ))
            })?
            .map_err(|e| Error::new(format!("running {label}: {e}")))?;
        Ok(Output {
            success: output.status.success(),
            stdout: Zeroizing::new(output.stdout),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        })
    }

    pub async fn run_ok(&self, args: &[&str], timeout: Duration) -> Result<Zeroizing<Vec<u8>>> {
        let output = self.run(args, timeout).await?;
        let label = format!("{} {}", self.name, args.first().unwrap_or(&""));
        if output.success {
            Ok(output.stdout)
        } else if output.stderr.is_empty() {
            Err(Error::new(format!("{label} failed")))
        } else {
            Err(Error::new(format!("{label}: {}", output.stderr)))
        }
    }
}
