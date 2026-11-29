use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use serde::Deserialize;
use tokio::process::Command;
use zeroize::Zeroizing;

use crate::backend::{Backend, BoxFuture, Details, Error, Item, Kind, LockState, Result, Target};
use crate::cli::Cli;
use crate::config::OnePasswordConfig;

const QUICK: Duration = Duration::from_secs(15);
const LIST: Duration = Duration::from_secs(60);
const UNLOCK: Duration = Duration::from_secs(300);
const APP_START: Duration = Duration::from_secs(30);
const APP_POLL: Duration = Duration::from_secs(1);
const ICONS: &str = "https://c.1password.com/richicons/images/login/120/{host}.png";

pub struct OnePassword {
    cli: Cli,
    app: PathBuf,
}

impl OnePassword {
    pub fn new(config: &OnePasswordConfig) -> Self {
        let mut cli = Cli::new("op", config.executable.clone(), is_op_version);
        if let Some(account) = &config.account {
            cli = cli.arg("--account").arg(account.clone());
        }
        OnePassword {
            cli,
            app: config.app_executable.clone(),
        }
    }

    async fn whoami(&self) -> Result<Session> {
        let output = self.cli.run(&["whoami"], QUICK).await?;
        Ok(session(output.success, &output.stderr))
    }

    fn start_app(&self) -> Result<()> {
        let mut child = Command::new(&self.app)
            .arg("--silent")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(|e| Error::new(format!("starting {}: {e}", self.app.display())))?;
        tokio::spawn(async move {
            let _ = child.wait().await;
        });
        Ok(())
    }

    async fn wait_for_app(&self) -> Result<()> {
        let deadline = tokio::time::Instant::now() + APP_START;
        while tokio::time::Instant::now() < deadline {
            tokio::time::sleep(APP_POLL).await;
            if self.whoami().await? != Session::NoApp {
                return Ok(());
            }
        }
        Err(Error::new(format!(
            "the 1Password app did not start within {}s",
            APP_START.as_secs()
        )))
    }
}

impl Backend for OnePassword {
    fn state(&self) -> BoxFuture<'_, Result<LockState>> {
        Box::pin(async move {
            Ok(match self.whoami().await? {
                Session::SignedIn => LockState::Unlocked,
                Session::SignedOut | Session::NoApp => LockState::Locked,
            })
        })
    }

    fn list(&self) -> BoxFuture<'_, Result<Vec<Item>>> {
        Box::pin(async move {
            let stdout = self
                .cli
                .run_ok(&["item", "list", "--format", "json"], LIST)
                .await?;
            parse_list(&stdout)
        })
    }

    fn protected_ids(&self) -> Result<HashSet<String>> {
        Ok(HashSet::new())
    }

    fn details<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Details>> {
        Box::pin(async move {
            let (vault, item) = split_id(id)?;
            let stdout = self
                .cli
                .run_ok(
                    &["item", "get", item, "--vault", vault, "--format", "json"],
                    QUICK,
                )
                .await?;
            parse_details(&stdout)
        })
    }

    fn reveal<'a>(
        &'a self,
        id: &'a str,
        target: &'a Target,
    ) -> BoxFuture<'a, Result<Zeroizing<String>>> {
        Box::pin(async move {
            let (vault, item) = split_id(id)?;
            let stdout = match target {
                Target::Totp => {
                    self.cli
                        .run_ok(&["item", "get", item, "--vault", vault, "--otp"], QUICK)
                        .await?
                }
                Target::Password | Target::Username => {
                    let reference = secret_reference(vault, item, target);
                    self.cli
                        .run_ok(&["read", "--no-newline", &reference], QUICK)
                        .await?
                }
            };
            let value = Zeroizing::new(String::from_utf8_lossy(&stdout).trim().to_string());
            if value.is_empty() {
                Err(Error::new(format!(
                    "the item has no {}",
                    target_label(target)
                )))
            } else {
                Ok(value)
            }
        })
    }

    fn unlock(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            if self.whoami().await? == Session::NoApp {
                self.start_app()?;
                self.wait_for_app().await?;
            }
            self.cli.run_ok(&["signin"], UNLOCK).await.map(drop)
        })
    }

    fn lock(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move { self.cli.run_ok(&["signout"], QUICK).await.map(drop) })
    }

    fn sync(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async { Ok(()) })
    }

    fn item_url<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            let (vault, item) = split_id(id)?;
            let stdout = self
                .cli
                .run_ok(&["whoami", "--format", "json"], QUICK)
                .await?;
            let account: Account = serde_json::from_slice(&stdout)
                .map_err(|e| Error::new(format!("reading op whoami: {e}")))?;
            Ok(item_link(&account, vault, item))
        })
    }

    fn icon_service(&self) -> BoxFuture<'_, Result<String>> {
        Box::pin(async { Ok(ICONS.into()) })
    }
}

fn is_op_version(version: &str) -> bool {
    !version.contains(char::is_whitespace)
        && version
            .split(['.', '-'])
            .next()
            .and_then(|major| major.parse::<u32>().ok())
            .is_some_and(|major| major >= 2)
        && version.contains('.')
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Session {
    SignedIn,
    SignedOut,
    NoApp,
}

fn session(success: bool, stderr: &str) -> Session {
    if success {
        Session::SignedIn
    } else if stderr.contains("connecting to desktop app") || stderr.contains("cannot connect") {
        Session::NoApp
    } else {
        Session::SignedOut
    }
}

fn split_id(id: &str) -> Result<(&str, &str)> {
    let valid = |part: &str| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric());
    match id.split_once('/') {
        Some((vault, item)) if valid(vault) && valid(item) => Ok((vault, item)),
        _ => Err(Error::new(format!("not a 1Password item id: {id}"))),
    }
}

fn secret_reference(vault: &str, item: &str, target: &Target) -> String {
    format!("op://{vault}/{item}/{}", target_label(target))
}

fn target_label(target: &Target) -> &'static str {
    match target {
        Target::Password => "password",
        Target::Username => "username",
        Target::Totp => "one-time code",
    }
}

#[derive(Deserialize)]
struct ListEntry {
    id: String,
    title: Option<String>,
    vault: Vault,
    category: Option<String>,
    additional_information: Option<String>,
    #[serde(default)]
    urls: Vec<Url>,
}

#[derive(Deserialize)]
struct Vault {
    id: String,
    name: Option<String>,
}

#[derive(Deserialize)]
struct Url {
    href: String,
    #[serde(default)]
    primary: bool,
}

fn parse_list(bytes: &[u8]) -> Result<Vec<Item>> {
    let entries: Vec<ListEntry> = serde_json::from_slice(bytes)
        .map_err(|e| Error::new(format!("reading op item list: {e}")))?;
    Ok(entries
        .into_iter()
        .map(|e| {
            let kind = kind(e.category.as_deref().unwrap_or_default());
            let mut urls = e.urls;
            urls.sort_by_key(|u| !u.primary);
            Item {
                id: format!("{}/{}", e.vault.id, e.id),
                name: e
                    .title
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| "(no name)".into()),
                user: e
                    .additional_information
                    .filter(|u| !u.is_empty() && e.category.as_deref() == Some("LOGIN")),
                folder: e.vault.name.filter(|n| !n.is_empty()),
                kind,
                uris: urls.into_iter().map(|u| u.href).collect(),
            }
        })
        .collect())
}

fn kind(category: &str) -> Kind {
    match category {
        "LOGIN" | "PASSWORD" => Kind::Login,
        "SECURE_NOTE" => Kind::Note,
        "CREDIT_CARD" => Kind::Card,
        "IDENTITY" => Kind::Identity,
        "SSH_KEY" => Kind::SshKey,
        _ => Kind::Other,
    }
}

#[derive(Deserialize)]
struct FullItem {
    #[serde(default)]
    fields: Vec<Field>,
}

#[derive(Deserialize)]
struct Field {
    #[serde(rename = "type")]
    kind: Option<String>,
}

fn parse_details(bytes: &[u8]) -> Result<Details> {
    let item: FullItem = serde_json::from_slice(bytes)
        .map_err(|e| Error::new(format!("reading op item get: {e}")))?;
    Ok(Details {
        has_totp: item.fields.iter().any(|f| f.kind.as_deref() == Some("OTP")),
    })
}

#[derive(Deserialize)]
struct Account {
    url: String,
    account_uuid: String,
}

fn item_link(account: &Account, vault: &str, item: &str) -> String {
    let host = account
        .url
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/');
    format!(
        "https://start.1password.com/open/i?a={}&v={vault}&i={item}&h={host}",
        account.account_uuid
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_op_by_its_bare_version() {
        assert!(is_op_version("2.32.0"));
        assert!(is_op_version("2.30.0-beta.01"));
        assert!(!is_op_version("1.12.4"));
        assert!(!is_op_version("rbw 1.15.0"));
        assert!(!is_op_version("2"));
        assert!(!is_op_version(""));
    }

    #[test]
    fn tells_a_signed_out_cli_from_a_missing_app() {
        assert_eq!(session(true, ""), Session::SignedIn);
        assert_eq!(
            session(false, "[ERROR] account is not signed in"),
            Session::SignedOut
        );
        assert_eq!(
            session(
                false,
                "[ERROR] connecting to desktop app: cannot connect to 1Password app, make sure it is running"
            ),
            Session::NoApp
        );
    }

    #[test]
    fn parses_op_item_list() {
        let json = br#"[
            {"id":"item1","title":"GitHub","version":3,"vault":{"id":"vault1","name":"Personal"},
             "category":"LOGIN","additional_information":"alex@example.com",
             "urls":[{"label":"","href":"https://gist.github.com"},{"label":"website","primary":true,"href":"https://github.com"}]},
            {"id":"item2","title":"Visa","vault":{"id":"vault1","name":"Personal"},
             "category":"CREDIT_CARD","additional_information":"**** 4242"},
            {"id":"item3","title":"","vault":{"id":"vault2","name":""},"category":"PASSWORD"}
        ]"#;
        let items = parse_list(json).unwrap();
        assert_eq!(items[0].id, "vault1/item1");
        assert_eq!(items[0].kind, Kind::Login);
        assert_eq!(items[0].user.as_deref(), Some("alex@example.com"));
        assert_eq!(items[0].folder.as_deref(), Some("Personal"));
        assert_eq!(
            items[0].uris,
            vec!["https://github.com", "https://gist.github.com"]
        );
        assert_eq!(items[1].kind, Kind::Card);
        assert_eq!(items[1].user, None);
        assert_eq!(items[2].name, "(no name)");
        assert_eq!(items[2].kind, Kind::Login);
        assert_eq!(items[2].folder, None);
    }

    #[test]
    fn details_report_whether_an_otp_field_exists() {
        let with = br#"{"id":"i","fields":[
            {"id":"username","type":"STRING","purpose":"USERNAME","label":"username","value":"alex"},
            {"id":"password","type":"CONCEALED","purpose":"PASSWORD","label":"password"},
            {"id":"x","type":"OTP","label":"one-time password","totp":"123456"}]}"#;
        assert!(parse_details(with).unwrap().has_totp);
        let without =
            br#"{"id":"i","fields":[{"id":"notesPlain","type":"STRING","purpose":"NOTES"}]}"#;
        assert!(!parse_details(without).unwrap().has_totp);
        assert!(!parse_details(br#"{"id":"i"}"#).unwrap().has_totp);
    }

    #[test]
    fn item_ids_must_be_a_vault_and_an_item() {
        assert_eq!(split_id("vault1/item1").unwrap(), ("vault1", "item1"));
        assert!(split_id("item1").is_err());
        assert!(split_id("vault1/item1/password").is_err());
        assert!(split_id("vault 1/item1").is_err());
        assert!(split_id("/item1").is_err());
    }

    #[test]
    fn secret_references_name_the_vault_item_and_field() {
        assert_eq!(
            secret_reference("v", "i", &Target::Password),
            "op://v/i/password"
        );
        assert_eq!(
            secret_reference("v", "i", &Target::Username),
            "op://v/i/username"
        );
    }

    #[test]
    fn item_links_open_the_item_in_the_1password_app() {
        let account = |url: &str| Account {
            url: url.into(),
            account_uuid: "ACC".into(),
        };
        let expected = "https://start.1password.com/open/i?a=ACC&v=v&i=i&h=my.1password.com";
        assert_eq!(
            item_link(&account("https://my.1password.com"), "v", "i"),
            expected
        );
        assert_eq!(item_link(&account("my.1password.com/"), "v", "i"), expected);
    }
}
