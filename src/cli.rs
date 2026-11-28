use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;
use tokio::sync::OnceCell;
use zeroize::Zeroizing;

use crate::backend::{Error, Result};

const VERSION_TIMEOUT: Duration = Duration::from_secs(10);

pub struct Cli {
    name: &'static str,
    command: PathBuf,
    args: Vec<String>,
    env: Vec<(&'static str, String)>,
    identity: fn(&str) -> bool,
    verified: OnceCell<Result<()>>,
}

pub struct Output {
    pub success: bool,
    pub stdout: Zeroizing<Vec<u8>>,
    pub stderr: String,
}

impl Cli {
    pub fn new(name: &'static str, command: PathBuf, identity: fn(&str) -> bool) -> Self {
        Cli {
            name,
            command,
            args: Vec::new(),
            env: Vec::new(),
            identity,
            verified: OnceCell::new(),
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
        self.verified.get_or_init(|| self.verify()).await.clone()?;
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

    async fn verify(&self) -> Result<()> {
        let child = Command::new(&self.command)
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| Error::new(format!("starting {}: {e}", self.command.display())))?;
        let output = tokio::time::timeout(VERSION_TIMEOUT, child.wait_with_output())
            .await
            .map_err(|_| {
                Error::new(format!(
                    "{} --version did not finish",
                    self.command.display()
                ))
            })?
            .map_err(|e| Error::new(format!("running {}: {e}", self.command.display())))?;
        let version = String::from_utf8_lossy(&output.stdout);
        if output.status.success() && (self.identity)(version.trim()) {
            Ok(())
        } else {
            Err(Error::new(format!(
                "{} is not {}: --version printed \"{}\"",
                self.command.display(),
                self.name,
                version.trim()
            )))
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn script(dir: &std::path::Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn says_hello(version: &str) -> bool {
        version.starts_with("hello ")
    }

    #[tokio::test]
    async fn refuses_a_command_that_is_not_the_backend_cli() {
        let dir = tempdir("refuses");
        let other = script(&dir, "other", "echo 2.32.0");
        let cli = Cli::new("hello", other.clone(), says_hello);
        let error = cli.run(&["list"], VERSION_TIMEOUT).await.err().unwrap();
        assert_eq!(
            error.to_string(),
            format!(
                "{} is not hello: --version printed \"2.32.0\"",
                other.display()
            )
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn checks_the_version_once_then_runs_commands() {
        let dir = tempdir("checks-once");
        let log = dir.join("log");
        let hello = script(
            &dir,
            "hello",
            &format!(
                "echo \"$@\" >>'{}'\n[ \"$1\" = --version ] && echo 'hello 1.0' || echo ran",
                log.display()
            ),
        );
        let cli = Cli::new("hello", hello, says_hello);
        for _ in 0..2 {
            let output = cli.run_ok(&["list"], VERSION_TIMEOUT).await.unwrap();
            assert_eq!(String::from_utf8_lossy(&output).trim(), "ran");
        }
        assert_eq!(
            std::fs::read_to_string(log).unwrap(),
            "--version\nlist\nlist\n"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn tempdir(test: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("krunner-vault-cli-{}-{test}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}
