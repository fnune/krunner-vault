use std::collections::HashMap;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::backend::Item;

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub items: Vec<Item>,
    pub totp: HashMap<String, bool>,
}

pub fn dir() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty())?;
    Some(PathBuf::from(runtime).join("krunner-vault").join("index"))
}

pub fn file(dir: &Path, source: &str) -> PathBuf {
    let name: String = source.bytes().map(|b| format!("{b:02x}")).collect();
    dir.join(format!("{name}.json"))
}

pub fn load(path: &Path) -> Option<Saved> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

pub fn store(path: &Path, saved: &Saved) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let partial = path.with_extension("partial");
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&partial)?;
    out.write_all(&serde_json::to_vec(saved).map_err(std::io::Error::other)?)?;
    out.sync_all()?;
    std::fs::rename(partial, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Kind;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn stores_and_loads_the_last_list_readable_only_by_the_user() {
        let dir = std::env::temp_dir().join(format!("krunner-vault-saved-{}", std::process::id()));
        let path = file(&dir, "1Password");
        let saved = Saved {
            items: vec![Item {
                id: "v/i".into(),
                name: "GitHub".into(),
                user: Some("alex".into()),
                folder: None,
                kind: Kind::Login,
                uris: vec!["https://github.com".into()],
            }],
            totp: HashMap::from([("v/i".to_string(), true)]),
        };
        store(&path, &saved).unwrap();
        assert_eq!(load(&path), Some(saved));
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn file_names_come_from_the_source_name_only() {
        let dir = Path::new("/run/x");
        assert_eq!(file(dir, "1P"), dir.join("3150.json"));
        assert_eq!(file(dir, "../a"), dir.join("2e2e2f61.json"));
    }
}
