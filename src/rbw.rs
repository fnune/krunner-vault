use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

use serde::Deserialize;
use serde::de::IgnoredAny;
use zeroize::Zeroizing;

use crate::backend::{Backend, BoxFuture, Details, Error, Item, Kind, LockState, Result, Target};
use crate::cli::Cli;
use crate::config::RbwConfig;

const QUICK: Duration = Duration::from_secs(10);
const SYNC: Duration = Duration::from_secs(120);
const UNLOCK: Duration = Duration::from_secs(300);
const DEFAULT_VAULT: &str = "https://vault.bitwarden.com";

pub struct Rbw {
    cli: Cli,
    profile: Option<String>,
}

impl Rbw {
    pub fn new(config: &RbwConfig) -> Self {
        let mut cli = Cli::new("rbw", config.command.clone(), is_rbw_version);
        if let Some(profile) = &config.profile {
            cli = cli.env("RBW_PROFILE", profile.clone());
        }
        Rbw {
            cli,
            profile: config.profile.clone(),
        }
    }

    fn cache_dir(&self) -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CACHE_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
        Some(base.join(match &self.profile {
            Some(profile) => format!("rbw-{profile}"),
            None => "rbw".into(),
        }))
    }
}

impl Backend for Rbw {
    fn state(&self) -> BoxFuture<'_, Result<LockState>> {
        Box::pin(async move {
            let output = self.cli.run(&["unlocked"], QUICK).await?;
            Ok(lock_state(output.success, &output.stderr))
        })
    }

    fn list(&self) -> BoxFuture<'_, Result<Vec<Item>>> {
        Box::pin(async move {
            let stdout = self.cli.run_ok(&["list", "--raw"], QUICK).await?;
            parse_list(&stdout)
        })
    }

    fn protected_ids(&self) -> Result<HashSet<String>> {
        let dir = self
            .cache_dir()
            .ok_or_else(|| Error::new("cannot find rbw's cache folder: HOME is not set"))?;
        let entries =
            std::fs::read_dir(&dir).map_err(|e| Error::new(format!("{}: {e}", dir.display())))?;
        let mut ids = HashSet::new();
        let mut found = false;
        for entry in entries {
            let path = entry
                .map_err(|e| Error::new(format!("{}: {e}", dir.display())))?
                .path();
            if path.extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            let bytes = Zeroizing::new(
                std::fs::read(&path).map_err(|e| Error::new(format!("{}: {e}", path.display())))?,
            );
            ids.extend(
                parse_protected_ids(&bytes)
                    .map_err(|e| Error::new(format!("{}: {e}", path.display())))?,
            );
            found = true;
        }
        if found {
            Ok(ids)
        } else {
            Err(Error::new(format!("no rbw database in {}", dir.display())))
        }
    }

    fn details<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Details>> {
        Box::pin(async move {
            let stdout = self.cli.run_ok(&["get", "--raw", id], QUICK).await?;
            parse_details(&stdout)
        })
    }

    fn reveal<'a>(
        &'a self,
        id: &'a str,
        target: &'a Target,
    ) -> BoxFuture<'a, Result<Zeroizing<String>>> {
        Box::pin(async move {
            if *target == Target::Totp {
                let stdout = self.cli.run_ok(&["code", id], QUICK).await?;
                let code = String::from_utf8_lossy(&stdout).trim().to_string();
                return Ok(Zeroizing::new(code));
            }
            let stdout = self.cli.run_ok(&["get", "--raw", id], QUICK).await?;
            parse_reveal(&stdout, target)
        })
    }

    fn unlock(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move { self.cli.run_ok(&["unlock"], UNLOCK).await.map(drop) })
    }

    fn lock(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move { self.cli.run_ok(&["lock"], QUICK).await.map(drop) })
    }

    fn sync(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move { self.cli.run_ok(&["sync"], SYNC).await.map(drop) })
    }

    fn item_url<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move { Ok(vault_item_url(&self.settings().await?, id)) })
    }

    fn icon_service(&self) -> BoxFuture<'_, Result<String>> {
        Box::pin(async move { Ok(icon_service(&self.settings().await?)) })
    }
}

impl Rbw {
    async fn settings(&self) -> Result<RbwSettings> {
        let stdout = self.cli.run_ok(&["config", "show"], QUICK).await?;
        serde_json::from_slice(&stdout).map_err(|e| Error::new(format!("reading rbw config: {e}")))
    }
}

fn is_rbw_version(version: &str) -> bool {
    version.starts_with("rbw ")
}

fn lock_state(success: bool, stderr: &str) -> LockState {
    if success {
        LockState::Unlocked
    } else if stderr.contains("agent not running") {
        LockState::Stopped
    } else {
        LockState::Locked
    }
}

#[derive(Deserialize)]
struct ListEntry {
    id: String,
    name: Option<String>,
    user: Option<String>,
    folder: Option<String>,
    uris: Option<Vec<String>>,
    #[serde(rename = "type")]
    kind: Option<String>,
}

fn parse_list(bytes: &[u8]) -> Result<Vec<Item>> {
    let entries: Vec<ListEntry> =
        serde_json::from_slice(bytes).map_err(|e| Error::new(format!("reading rbw list: {e}")))?;
    Ok(entries
        .into_iter()
        .map(|e| Item {
            name: e
                .name
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| "(no name)".into()),
            user: e.user.filter(|u| !u.is_empty()),
            folder: e.folder.filter(|f| !f.is_empty()),
            kind: kind_from(e.kind.as_deref()),
            uris: e.uris.unwrap_or_default(),
            id: e.id,
        })
        .collect())
}

fn kind_from(kind: Option<&str>) -> Kind {
    match kind {
        Some("Login") => Kind::Login,
        Some("Note") => Kind::Note,
        Some("Card") => Kind::Card,
        Some("Identity") => Kind::Identity,
        Some("SSH Key") => Kind::SshKey,
        _ => Kind::Other,
    }
}

#[derive(Deserialize)]
struct Database {
    entries: Vec<DatabaseEntry>,
}

#[derive(Deserialize)]
struct DatabaseEntry {
    id: String,
    #[serde(default)]
    master_password_reprompt: Reprompt,
}

#[derive(Deserialize, Default)]
#[serde(untagged)]
enum Reprompt {
    Number(u64),
    Flag(bool),
    #[default]
    Absent,
    Unknown(IgnoredAny),
}

impl Reprompt {
    fn is_on(&self) -> bool {
        match self {
            Reprompt::Number(n) => *n != 0,
            Reprompt::Flag(b) => *b,
            Reprompt::Absent => false,
            Reprompt::Unknown(_) => true,
        }
    }
}

fn parse_protected_ids(bytes: &[u8]) -> std::result::Result<Vec<String>, serde_json::Error> {
    let db: Database = serde_json::from_slice(bytes)?;
    Ok(db
        .entries
        .into_iter()
        .filter(|e| e.master_password_reprompt.is_on())
        .map(|e| e.id)
        .collect())
}

#[derive(Deserialize)]
struct DetailsEntry {
    data: Option<DetailsData>,
}

#[derive(Deserialize)]
struct DetailsData {
    totp: Option<IgnoredAny>,
}

fn parse_details(bytes: &[u8]) -> Result<Details> {
    let entry: DetailsEntry =
        serde_json::from_slice(bytes).map_err(|e| Error::new(format!("reading rbw entry: {e}")))?;
    Ok(Details {
        has_totp: entry.data.is_some_and(|d| d.totp.is_some()),
    })
}

#[derive(Deserialize)]
struct RevealEntry {
    data: Option<RevealData>,
}

#[derive(Deserialize)]
struct RevealData {
    username: Option<Zeroizing<String>>,
    password: Option<Zeroizing<String>>,
}

fn parse_reveal(bytes: &[u8], target: &Target) -> Result<Zeroizing<String>> {
    let entry: RevealEntry =
        serde_json::from_slice(bytes).map_err(|e| Error::new(format!("reading rbw entry: {e}")))?;
    let value = match target {
        Target::Password => entry.data.and_then(|d| d.password),
        Target::Username => entry.data.and_then(|d| d.username),
        Target::Totp => None,
    };
    value
        .filter(|v| !v.is_empty())
        .ok_or_else(|| Error::new(format!("the item has no {}", target_label(target))))
}

fn target_label(target: &Target) -> &'static str {
    match target {
        Target::Password => "password",
        Target::Username => "username",
        Target::Totp => "one-time code",
    }
}

#[derive(Deserialize)]
struct RbwSettings {
    base_url: Option<String>,
    ui_url: Option<String>,
}

fn vault_item_url(settings: &RbwSettings, id: &str) -> String {
    let base = settings
        .ui_url
        .as_deref()
        .or(settings.base_url.as_deref())
        .filter(|u| !u.is_empty())
        .unwrap_or(DEFAULT_VAULT)
        .trim_end_matches('/');
    format!("{base}/#/vault?itemId={id}")
}

fn icon_service(settings: &RbwSettings) -> String {
    let base = settings
        .base_url
        .as_deref()
        .map(|u| u.trim_end_matches('/'))
        .filter(|u| !u.is_empty());
    let host = base
        .and_then(|u| u.split_once("://"))
        .map(|(_, rest)| rest.split('/').next().unwrap_or_default());
    match (base, host) {
        (Some(_), Some(host)) if host == "bitwarden.eu" || host.ends_with(".bitwarden.eu") => {
            "https://icons.bitwarden.eu/{host}/icon.png".into()
        }
        (Some(base), Some(host))
            if host != "bitwarden.com" && !host.ends_with(".bitwarden.com") =>
        {
            format!("{base}/icons/{{host}}/icon.png")
        }
        _ => "https://icons.bitwarden.net/{host}/icon.png".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_rbw_by_its_version_line() {
        assert!(is_rbw_version("rbw 1.15.0"));
        assert!(!is_rbw_version("2.32.0"));
        assert!(!is_rbw_version(""));
    }

    #[test]
    fn agent_not_running_means_stopped_not_locked() {
        assert_eq!(lock_state(true, ""), LockState::Unlocked);
        assert_eq!(
            lock_state(false, "rbw unlocked: agent not running"),
            LockState::Stopped
        );
        assert_eq!(
            lock_state(false, "rbw unlocked: agent is locked"),
            LockState::Locked
        );
    }

    #[test]
    fn parses_rbw_list_raw() {
        let json = br#"[
            {"id":"a","name":"GitHub","user":"me","folder":null,"uris":["https://github.com"],"type":"Login"},
            {"id":"b","name":"Recovery codes","user":null,"folder":"Work","uris":null,"type":"Note"},
            {"id":"c","name":"","user":"","folder":"","uris":[],"type":"SSH Key"}
        ]"#;
        let items = parse_list(json).unwrap();
        assert_eq!(items[0].kind, Kind::Login);
        assert_eq!(items[0].uris, vec!["https://github.com"]);
        assert_eq!(items[1].folder.as_deref(), Some("Work"));
        assert_eq!(items[1].kind, Kind::Note);
        assert_eq!(items[2].name, "(no name)");
        assert_eq!(items[2].user, None);
        assert_eq!(items[2].kind, Kind::SshKey);
    }

    #[test]
    fn protected_ids_come_from_the_reprompt_flag() {
        let json = br#"{"access_token":"x","entries":[
            {"id":"a","master_password_reprompt":0,"name":"enc"},
            {"id":"b","master_password_reprompt":1},
            {"id":"c"}
        ]}"#;
        assert_eq!(parse_protected_ids(json).unwrap(), vec!["b".to_string()]);
    }

    #[test]
    fn details_report_whether_a_totp_exists() {
        let json = br#"{"id":"a","folder":null,"name":"Mail",
            "data":{"username":"me","password":"pw","totp":"otpauth://x","uris":null},
            "fields":[{"name":"Thunderbird","value":"secret","type":"hidden"},{"name":" ","value":"x","type":"text"}],
            "notes":null,"history":[]}"#;
        assert!(parse_details(json).unwrap().has_totp);
    }

    #[test]
    fn secure_notes_have_null_data() {
        let json = br#"{"id":"a","folder":null,"name":"N","data":null,"fields":[],"notes":"n","history":[]}"#;
        assert_eq!(parse_details(json).unwrap(), Details::default());
        assert!(parse_reveal(json, &Target::Password).is_err());
    }

    #[test]
    fn reveals_password_and_username() {
        let json = br#"{"data":{"username":"me","password":"pw","totp":null,"uris":null},
            "fields":[{"name":"Thunderbird primary","value":"no","type":"hidden"},{"name":"Thunderbird","value":"tb","type":"hidden"}]}"#;
        assert_eq!(*parse_reveal(json, &Target::Password).unwrap(), "pw");
        assert_eq!(*parse_reveal(json, &Target::Username).unwrap(), "me");
        let no_password = br#"{"data":{"username":"me","password":null,"totp":null,"uris":null}}"#;
        assert!(parse_reveal(no_password, &Target::Password).is_err());
    }

    #[test]
    fn icons_come_from_the_server_rbw_talks_to() {
        let service = |base: Option<&str>| {
            icon_service(&RbwSettings {
                base_url: base.map(Into::into),
                ui_url: None,
            })
        };
        assert_eq!(service(None), "https://icons.bitwarden.net/{host}/icon.png");
        assert_eq!(
            service(Some("https://api.bitwarden.com")),
            "https://icons.bitwarden.net/{host}/icon.png"
        );
        assert_eq!(
            service(Some("https://vault.bitwarden.eu/")),
            "https://icons.bitwarden.eu/{host}/icon.png"
        );
        assert_eq!(
            service(Some("https://vw.example.org/")),
            "https://vw.example.org/icons/{host}/icon.png"
        );
        assert_eq!(
            service(Some("https://example.org/vaultwarden")),
            "https://example.org/vaultwarden/icons/{host}/icon.png"
        );
    }

    #[test]
    fn vault_url_prefers_ui_url_then_base_url() {
        let url = |ui: Option<&str>, base: Option<&str>| {
            vault_item_url(
                &RbwSettings {
                    ui_url: ui.map(Into::into),
                    base_url: base.map(Into::into),
                },
                "id1",
            )
        };
        assert_eq!(
            url(None, None),
            "https://vault.bitwarden.com/#/vault?itemId=id1"
        );
        assert_eq!(
            url(None, Some("https://bw.example/")),
            "https://bw.example/#/vault?itemId=id1"
        );
        assert_eq!(
            url(
                Some("https://vault.bitwarden.eu"),
                Some("https://api.bitwarden.eu")
            ),
            "https://vault.bitwarden.eu/#/vault?itemId=id1"
        );
    }
}
