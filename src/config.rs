use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

pub const DEFAULT_CLEAR_AFTER: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub clipboard: ClipboardConfig,
    pub icons: IconsConfig,
    pub sources: Vec<SourceConfig>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipboardConfig {
    pub clear_after: Option<Duration>,
    pub clear_on_paste: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IconsConfig {
    pub websites: bool,
    pub service: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SourceConfig {
    pub name: String,
    pub trigger: Option<String>,
    pub icon: String,
    pub backend: BackendConfig,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BackendConfig {
    Rbw(RbwConfig),
}

#[derive(Debug, Clone, PartialEq)]
pub struct RbwConfig {
    pub command: PathBuf,
    pub profile: Option<String>,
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
        Config {
            clipboard: ClipboardConfig {
                clear_after: Some(DEFAULT_CLEAR_AFTER),
                clear_on_paste: true,
            },
            icons: IconsConfig {
                websites: true,
                service: DEFAULT_ICON_SERVICE.into(),
            },
            sources: vec![SourceConfig {
                name: "Bitwarden".into(),
                trigger: Some("bw".into()),
                icon: DEFAULT_ICON.into(),
                backend: BackendConfig::Rbw(RbwConfig {
                    command: PathBuf::from("rbw"),
                    profile: None,
                }),
            }],
        }
    }
}

const DEFAULT_ICON: &str = "dialog-password";
const DEFAULT_ICON_SERVICE: &str = "https://icons.bitwarden.net";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    #[serde(default)]
    clipboard: RawClipboard,
    #[serde(default)]
    icons: RawIcons,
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawIcons {
    #[serde(default = "yes")]
    websites: bool,
    #[serde(default = "default_icon_service")]
    service: String,
}

impl Default for RawIcons {
    fn default() -> Self {
        RawIcons {
            websites: true,
            service: default_icon_service(),
        }
    }
}

fn default_icon_service() -> String {
    DEFAULT_ICON_SERVICE.into()
}

#[derive(Deserialize)]
#[serde(tag = "backend", rename_all = "lowercase")]
enum RawSource {
    Rbw(RawRbwSource),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRbwSource {
    name: String,
    trigger: Option<String>,
    icon: Option<String>,
    command: Option<PathBuf>,
    profile: Option<String>,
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
    let sources = match raw.sources {
        None => Config::default().sources,
        Some(sources) => sources
            .into_iter()
            .map(source_from_raw)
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
        icons: IconsConfig {
            websites: raw.icons.websites,
            service: raw.icons.service,
        },
        sources,
    })
}

fn source_from_raw(raw: RawSource) -> Result<SourceConfig, ConfigError> {
    match raw {
        RawSource::Rbw(s) => Ok(SourceConfig {
            trigger: normalize_trigger(&s.name, s.trigger)?,
            icon: s.icon.unwrap_or_else(|| DEFAULT_ICON.into()),
            backend: BackendConfig::Rbw(RbwConfig {
                command: s.command.unwrap_or_else(|| PathBuf::from("rbw")),
                profile: s.profile.filter(|p| !p.is_empty()),
            }),
            name: s.name,
        }),
    }
}

fn normalize_trigger(name: &str, trigger: Option<String>) -> Result<Option<String>, ConfigError> {
    match trigger {
        None => Ok(None),
        Some(t) if t.is_empty() => Ok(None),
        Some(t) if t.chars().any(char::is_whitespace) => Err(ConfigError(format!(
            "source \"{name}\": trigger \"{t}\" must be one word"
        ))),
        Some(t) => Ok(Some(t.to_lowercase())),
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

    #[test]
    fn empty_file_gives_one_bitwarden_source_with_bw_trigger() {
        let config = parse("").unwrap();
        assert_eq!(config, Config::default());
        assert_eq!(config.sources[0].trigger.as_deref(), Some("bw"));
    }

    #[test]
    fn zero_seconds_disables_timed_clearing() {
        let config = parse("[clipboard]\nclear_after_seconds = 0\n").unwrap();
        assert_eq!(config.clipboard.clear_after, None);
        assert!(config.clipboard.clear_on_paste);
    }

    #[test]
    fn parses_several_rbw_sources() {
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
            trigger = ""
            "#,
        )
        .unwrap();
        assert_eq!(config.sources.len(), 2);
        assert_eq!(config.sources[0].trigger.as_deref(), Some("bw"));
        assert_eq!(config.sources[1].trigger, None);
        let BackendConfig::Rbw(work) = &config.sources[1].backend;
        assert_eq!(work.profile.as_deref(), Some("work"));
    }

    #[test]
    fn website_icons_are_on_unless_turned_off() {
        assert!(parse("").unwrap().icons.websites);
        assert!(!parse("[icons]\nwebsites = false\n").unwrap().icons.websites);
    }

    #[test]
    fn unknown_keys_are_rejected() {
        assert!(parse("[clipboard]\nclear_after = 3\n").is_err());
        assert!(parse("[[source]]\nname = \"A\"\nbackend = \"rbw\"\ncolour = 1\n").is_err());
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
        assert!(parse("[[source]]\nname = \"A\"\nbackend = \"rbw\"\ntrigger = \"b w\"\n").is_err());
    }
}
