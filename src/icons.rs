use std::collections::HashMap;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::process::Command;

const CURL: &str = match option_env!("KRUNNER_VAULT_CURL") {
    Some(path) => path,
    None => "curl",
};
const FETCH_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_BYTES: usize = 256 * 1024;

pub trait Icons: Send + Sync {
    fn lookup(&self, host: &str) -> Option<String>;
}

pub struct NoIcons;

impl Icons for NoIcons {
    fn lookup(&self, _: &str) -> Option<String> {
        None
    }
}

#[derive(Clone)]
enum Slot {
    Pending,
    Ready(PathBuf),
    Missing,
}

pub struct Websites {
    service: String,
    dir: PathBuf,
    slots: Arc<Mutex<HashMap<String, Slot>>>,
}

impl Websites {
    pub fn new(service: &str) -> Option<Self> {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty())?;
        let dir = PathBuf::from(runtime).join("krunner-vault").join("icons");
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .ok()?;
        Some(Websites {
            service: service.trim_end_matches('/').to_string(),
            dir,
            slots: Arc::new(Mutex::new(HashMap::new())),
        })
    }
}

impl Icons for Websites {
    fn lookup(&self, host: &str) -> Option<String> {
        let mut slots = self.slots.lock().expect("icon cache lock");
        match slots.get(host) {
            Some(Slot::Ready(path)) => return Some(path.to_string_lossy().into_owned()),
            Some(Slot::Pending | Slot::Missing) => return None,
            None => {}
        }
        slots.insert(host.to_string(), Slot::Pending);
        drop(slots);
        let url = format!("{}/{host}/icon.png", self.service);
        let dir = self.dir.clone();
        let host = host.to_string();
        let slots = self.slots.clone();
        tokio::spawn(async move {
            let slot = match fetch(&url)
                .await
                .and_then(|bytes| store(&dir, &host, &bytes))
            {
                Some(path) => Slot::Ready(path),
                None => Slot::Missing,
            };
            slots.lock().expect("icon cache lock").insert(host, slot);
        });
        None
    }
}

async fn fetch(url: &str) -> Option<Vec<u8>> {
    let child = Command::new(CURL)
        .args([
            "--silent",
            "--fail",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
        ])
        .args(["--max-time", &FETCH_TIMEOUT.as_secs().to_string()])
        .args(["--max-filesize", &MAX_BYTES.to_string()])
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let output = tokio::time::timeout(
        FETCH_TIMEOUT + Duration::from_secs(1),
        child.wait_with_output(),
    )
    .await
    .ok()?
    .ok()?;
    (output.status.success() && output.stdout.len() <= MAX_BYTES).then_some(output.stdout)
}

pub fn image_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(&[0, 0, 1, 0]) {
        Some("ico")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if bytes.starts_with(b"GIF8") {
        Some("gif")
    } else if bytes.len() > 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

pub fn file_stem(host: &str) -> Option<String> {
    let valid = !host.is_empty()
        && !host.starts_with('.')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    valid.then(|| host.to_string())
}

fn store(dir: &std::path::Path, host: &str, bytes: &[u8]) -> Option<PathBuf> {
    let extension = image_extension(bytes)?;
    let path = dir.join(format!("{}.{extension}", file_stem(host)?));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&path)
        .ok()?;
    std::io::Write::write_all(&mut file, bytes).ok()?;
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_image_formats_by_content() {
        assert_eq!(image_extension(b"\x89PNG\r\n\x1a\nrest"), Some("png"));
        assert_eq!(image_extension(&[0, 0, 1, 0, 1]), Some("ico"));
        assert_eq!(image_extension(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(image_extension(b"<html>not an icon</html>"), None);
    }

    #[test]
    fn file_names_only_come_from_plain_host_names() {
        assert_eq!(file_stem("github.com"), Some("github.com".into()));
        assert_eq!(file_stem("../etc"), None);
        assert_eq!(file_stem(".hidden"), None);
        assert_eq!(file_stem("a/b"), None);
    }
}
