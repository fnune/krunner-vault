use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

pub const DEFAULT_CLEAR_AFTER: Duration = Duration::from_secs(30);
const DEFAULT_FALLBACK_ICON: &str = "dialog-password";

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub clipboard: ClipboardConfig,
    pub sources: Vec<SourceConfig>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipboardConfig {
    pub clear_after: Option<Duration>,
    pub clear_on_paste: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SourceConfig {
    pub name: String,
    pub trigger: Option<String>,
    pub fallback_icon: String,
    pub website_icons: WebsiteIcons,
    pub backend: BackendConfig,
}

#[derive(Debug, Clone, PartialEq)]
pub enum WebsiteIcons {
    Off,
    BackendDefault,
    Url(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum BackendConfig {
    Rbw(RbwConfig),
    OnePassword(OnePasswordConfig),
}

#[derive(Debug, Clone, PartialEq)]
pub struct RbwConfig {
    pub executable: PathBuf,
    pub profile: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OnePasswordConfig {
    pub executable: PathBuf,
    pub app_executable: PathBuf,
    pub account: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConfigError(String);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Default for Config {
    fn default() -> Self {
        parse("").expect("the empty configuration is valid")
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    #[serde(default)]
    clipboard: RawClipboard,
    #[serde(default)]
    executables: RawExecutables,
    #[serde(default, rename = "source")]
    sources: Option<Vec<RawSource>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawClipboard {
    #[serde(default = "default_clear_after_seconds")]
    clear_after_seconds: u64,
    #[serde(default = "yes")]
    clear_on_paste: bool,
}

impl Default for RawClipboard {
    fn default() -> Self {
        RawClipboard {
            clear_after_seconds: default_clear_after_seconds(),
            clear_on_paste: true,
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawExecutables {
    rbw: Option<String>,
    op: Option<String>,
    #[serde(rename = "1password")]
    onepassword: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "backend", rename_all = "lowercase")]
enum RawSource {
    Rbw(RawRbwSource),
    #[serde(rename = "1password")]
    OnePassword(RawOnePasswordSource),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRbwSource {
    #[serde(flatten)]
    common: RawCommon,
    profile: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawOnePasswordSource {
    #[serde(flatten)]
    common: RawCommon,
    account: Option<String>,
}

#[derive(Deserialize)]
struct RawCommon {
    name: String,
    trigger: Option<String>,
    fallback_icon: Option<String>,
    website_icons: Option<RawWebsiteIcons>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawWebsiteIcons {
    Enabled(bool),
    Url(String),
}

fn default_clear_after_seconds() -> u64 {
    DEFAULT_CLEAR_AFTER.as_secs()
}

fn yes() -> bool {
    true
}

pub fn path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("krunner-vault").join("config.toml"))
}

pub fn load(path: &Path) -> Result<Config, ConfigError> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text).map_err(|e| ConfigError(format!("{}: {e}", path.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(ConfigError(format!("reading {}: {e}", path.display()))),
    }
}

pub fn parse(text: &str) -> Result<Config, ConfigError> {
    let raw: RawConfig = toml::from_str(text).map_err(|e| ConfigError(e.message().to_string()))?;
    let executables = Executables {
        rbw: executable("rbw", raw.executables.rbw)?,
        op: executable("op", raw.executables.op)?,
        onepassword: executable("1password", raw.executables.onepassword)?,
    };
    let sources = match raw.sources {
        None => vec![SourceConfig {
            name: "Bitwarden".into(),
            trigger: Some("bw".into()),
            fallback_icon: DEFAULT_FALLBACK_ICON.into(),
            website_icons: WebsiteIcons::BackendDefault,
            backend: BackendConfig::Rbw(RbwConfig {
                executable: executables.rbw.clone(),
                profile: None,
            }),
        }],
        Some(sources) => sources
            .into_iter()
            .map(|source| source_from_raw(source, &executables))
            .collect::<Result<Vec<_>, _>>()?,
    };
    validate(&sources)?;
    Ok(Config {
        clipboard: ClipboardConfig {
            clear_after: match raw.clipboard.clear_after_seconds {
                0 => None,
                seconds => Some(Duration::from_secs(seconds)),
            },
            clear_on_paste: raw.clipboard.clear_on_paste,
        },
        sources,
    })
}

struct Executables {
    rbw: PathBuf,
    op: PathBuf,
    onepassword: PathBuf,
}

fn executable(key: &str, value: Option<String>) -> Result<PathBuf, ConfigError> {
    let Some(value) = value else {
        return Ok(PathBuf::from(key));
    };
    let bare_name =
        !value.is_empty() && !value.contains('/') && !value.contains(char::is_whitespace);
    if value.starts_with('/') || bare_name {
        Ok(PathBuf::from(value))
    } else {
        Err(ConfigError(format!(
            "executables.{key} = \"{value}\" must be a program name found in PATH or an absolute path"
        )))
    }
}

fn source_from_raw(raw: RawSource, executables: &Executables) -> Result<SourceConfig, ConfigError> {
    let (common, backend) = match raw {
        RawSource::Rbw(s) => {
            let profile = not_empty(&s.common.name, "profile", s.profile)?;
            (
                s.common,
                BackendConfig::Rbw(RbwConfig {
                    executable: executables.rbw.clone(),
                    profile,
                }),
            )
        }
        RawSource::OnePassword(s) => {
            let account = not_empty(&s.common.name, "account", s.account)?;
            (
                s.common,
                BackendConfig::OnePassword(OnePasswordConfig {
                    executable: executables.op.clone(),
                    app_executable: executables.onepassword.clone(),
                    account,
                }),
            )
        }
    };
    let name = common.name;
    Ok(SourceConfig {
        trigger: trigger(&name, common.trigger)?,
        fallback_icon: not_empty(&name, "fallback_icon", common.fallback_icon)?
            .unwrap_or_else(|| DEFAULT_FALLBACK_ICON.into()),
        website_icons: website_icons(&name, common.website_icons)?,
        backend,
        name,
    })
}

fn not_empty(name: &str, key: &str, value: Option<String>) -> Result<Option<String>, ConfigError> {
    match value {
        Some(v) if v.is_empty() => Err(ConfigError(format!(
            "source \"{name}\": {key} is empty; leave it out instead"
        ))),
        other => Ok(other),
    }
}

fn trigger(name: &str, trigger: Option<String>) -> Result<Option<String>, ConfigError> {
    match not_empty(name, "trigger", trigger)? {
        Some(t) if t.chars().any(char::is_whitespace) => Err(ConfigError(format!(
            "source \"{name}\": trigger \"{t}\" must be one word"
        ))),
        other => Ok(other.map(|t| t.to_lowercase())),
    }
}

fn website_icons(name: &str, value: Option<RawWebsiteIcons>) -> Result<WebsiteIcons, ConfigError> {
    match value {
        None | Some(RawWebsiteIcons::Enabled(true)) => Ok(WebsiteIcons::BackendDefault),
        Some(RawWebsiteIcons::Enabled(false)) => Ok(WebsiteIcons::Off),
        Some(RawWebsiteIcons::Url(url))
            if url.starts_with("https://") && url.contains("{host}") =>
        {
            Ok(WebsiteIcons::Url(url))
        }
        Some(RawWebsiteIcons::Url(url)) => Err(ConfigError(format!(
            "source \"{name}\": website_icons \"{url}\" must be true, false, or an https URL containing {{host}}"
        ))),
    }
}

fn validate(sources: &[SourceConfig]) -> Result<(), ConfigError> {
    if sources.is_empty() {
        return Err(ConfigError("no [[source]] is configured".into()));
    }
    let mut names = HashSet::new();
    let mut triggers = HashSet::new();
    for source in sources {
        if source.name.trim().is_empty() {
            return Err(ConfigError("a source has an empty name".into()));
        }
        if !names.insert(source.name.as_str()) {
            return Err(ConfigError(format!(
                "two sources are named \"{}\"",
                source.name
            )));
        }
        if let Some(trigger) = &source.trigger
            && !triggers.insert(trigger.as_str())
        {
            return Err(ConfigError(format!(
                "two sources use the trigger \"{trigger}\""
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(extra: &str) -> Result<Config, ConfigError> {
        parse(&format!(
            "[[source]]\nname = \"A\"\nbackend = \"rbw\"\n{extra}\n"
        ))
    }

    #[test]
    fn empty_file_gives_one_bitwarden_source_with_bw_trigger() {
        let config = parse("").unwrap();
        assert_eq!(config.sources.len(), 1);
        assert_eq!(config.sources[0].name, "Bitwarden");
        assert_eq!(config.sources[0].trigger.as_deref(), Some("bw"));
        assert_eq!(
            config.sources[0].website_icons,
            WebsiteIcons::BackendDefault
        );
    }

    #[test]
    fn zero_seconds_disables_timed_clearing() {
        let config = parse("[clipboard]\nclear_after_seconds = 0\n").unwrap();
        assert_eq!(config.clipboard.clear_after, None);
        assert!(config.clipboard.clear_on_paste);
    }

    #[test]
    fn parses_several_rbw_sources_and_a_1password_source() {
        let config = parse(
            r#"
            [[source]]
            name = "Personal"
            backend = "rbw"
            trigger = "BW"

            [[source]]
            name = "Work"
            backend = "rbw"
            profile = "work"

            [[source]]
            name = "1Password"
            backend = "1password"
            trigger = "1p"
            account = "my.1password.com"
            "#,
        )
        .unwrap();
        assert_eq!(config.sources[0].trigger.as_deref(), Some("bw"));
        assert_eq!(config.sources[1].trigger, None);
        let BackendConfig::Rbw(work) = &config.sources[1].backend else {
            panic!("expected an rbw source");
        };
        assert_eq!(work.profile.as_deref(), Some("work"));
        assert_eq!(work.executable, PathBuf::from("rbw"));
        let BackendConfig::OnePassword(op) = &config.sources[2].backend else {
            panic!("expected a 1Password source");
        };
        assert_eq!(op.executable, PathBuf::from("op"));
        assert_eq!(op.app_executable, PathBuf::from("1password"));
        assert_eq!(op.account.as_deref(), Some("my.1password.com"));
    }

    #[test]
    fn executables_are_shared_by_every_source_of_a_backend() {
        let config = parse(
            "[executables]\nrbw = \"/nix/bin/rbw\"\n1password = \"/opt/1Password/1password\"\n\
             [[source]]\nname = \"A\"\nbackend = \"rbw\"\ntrigger = \"a\"\n\
             [[source]]\nname = \"B\"\nbackend = \"rbw\"\ntrigger = \"b\"\nprofile = \"b\"\n\
             [[source]]\nname = \"C\"\nbackend = \"1password\"\n",
        )
        .unwrap();
        for source in &config.sources[..2] {
            let BackendConfig::Rbw(rbw) = &source.backend else {
                panic!("expected an rbw source");
            };
            assert_eq!(rbw.executable, PathBuf::from("/nix/bin/rbw"));
        }
        let BackendConfig::OnePassword(op) = &config.sources[2].backend else {
            panic!("expected a 1Password source");
        };
        assert_eq!(op.executable, PathBuf::from("op"));
        assert_eq!(op.app_executable, PathBuf::from("/opt/1Password/1password"));
    }

    #[test]
    fn executables_are_program_names_or_absolute_paths() {
        let with = |value: &str| parse(&format!("[executables]\nrbw = \"{value}\"\n"));
        assert!(with("rbw").is_ok());
        assert!(with("/usr/bin/rbw").is_ok());
        assert!(with("~/bin/rbw").is_err());
        assert!(with("bin/rbw").is_err());
        assert!(with("rbw --flag").is_err());
        assert!(with("").is_err());
    }

    #[test]
    fn website_icons_are_on_off_or_a_url() {
        let icons = |extra: &str| source(extra).map(|c| c.sources[0].website_icons.clone());
        assert_eq!(icons(""), Ok(WebsiteIcons::BackendDefault));
        assert_eq!(
            icons("website_icons = true"),
            Ok(WebsiteIcons::BackendDefault)
        );
        assert_eq!(icons("website_icons = false"), Ok(WebsiteIcons::Off));
        assert_eq!(
            icons("website_icons = \"https://vw.example/icons/{host}/icon.png\""),
            Ok(WebsiteIcons::Url(
                "https://vw.example/icons/{host}/icon.png".into()
            ))
        );
        assert!(icons("website_icons = \"http://vw.example/{host}.png\"").is_err());
        assert!(icons("website_icons = \"https://vw.example/icon.png\"").is_err());
    }

    #[test]
    fn empty_values_are_rejected_in_favour_of_leaving_the_key_out() {
        assert!(source("trigger = \"\"").is_err());
        assert!(source("profile = \"\"").is_err());
        assert!(source("fallback_icon = \"\"").is_err());
        assert_eq!(
            source("fallback_icon = \"lock\"").unwrap().sources[0].fallback_icon,
            "lock"
        );
    }

    #[test]
    fn unknown_keys_are_rejected() {
        assert!(parse("[clipboard]\nclear_after = 3\n").is_err());
        assert!(parse("[icons]\nwebsites = false\n").is_err());
        assert!(parse("[executables]\nkeepassxc = \"x\"\n").is_err());
        assert!(source("colour = 1").is_err());
        assert!(source("command = \"rbw\"").is_err());
        assert!(source("account = \"x\"").is_err());
    }

    #[test]
    fn unknown_backend_is_rejected() {
        assert!(parse("[[source]]\nname = \"A\"\nbackend = \"keepass\"\n").is_err());
    }

    #[test]
    fn duplicate_names_and_triggers_are_rejected() {
        let twice = |a: &str, b: &str| {
            format!(
                "[[source]]\nname = \"{a}\"\nbackend = \"rbw\"\ntrigger = \"x\"\n\
                 [[source]]\nname = \"{b}\"\nbackend = \"rbw\"\ntrigger = \"y\"\n"
            )
        };
        assert!(parse(&twice("A", "A")).is_err());
        let same_trigger = "[[source]]\nname = \"A\"\nbackend = \"rbw\"\ntrigger = \"x\"\n\
                            [[source]]\nname = \"B\"\nbackend = \"rbw\"\ntrigger = \"x\"\n";
        assert!(parse(same_trigger).is_err());
    }

    #[test]
    fn trigger_with_spaces_is_rejected() {
        assert!(source("trigger = \"b w\"").is_err());
    }
}
