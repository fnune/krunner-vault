use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::watch;
use tokio::task::JoinSet;
use zeroize::Zeroizing;

use crate::backend::{Backend, Error, Kind, LockState, Result, Target};
use crate::clipboard::{Clipboard, Content};
use crate::config::{SourceConfig, WebsiteIcons};
use crate::desktop::Desktop;
use crate::icons::Icons;
use crate::index::{self, Entry};
use crate::saved::{self, Saved};

pub const ACTION_USERNAME: &str = "username";
pub const ACTION_PASSWORD: &str = "password";
pub const ACTION_TOTP: &str = "totp";
pub const ACTION_OPEN: &str = "open";

const STATE_TTL: Duration = Duration::from_secs(2);
const LIST_TTL: Duration = Duration::from_secs(300);
const SOURCE_TIMEOUT: Duration = Duration::from_secs(3);
const REFRESH_WAIT: Duration = Duration::from_secs(1);
const ICON_WAIT: Duration = Duration::from_millis(500);
const RESULT_LIMIT: usize = 20;
const MIN_UNTRIGGERED_LETTERS: i32 = 3;

const RELEVANCE_EXPLICIT: i32 = 100;
const RELEVANCE_MIXED: i32 = 50;

#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub id: String,
    pub text: String,
    pub icon: String,
    pub category_relevance: i32,
    pub relevance: f64,
    pub subtext: String,
    pub category: String,
    pub actions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerConfig {
    pub trigger_words: Vec<String>,
    pub min_letter_count: Option<i32>,
}

pub fn actions() -> Vec<(String, String, String)> {
    [
        (ACTION_OPEN, "Open in vault", "open-link"),
        (ACTION_USERNAME, "Copy username", "user"),
        (ACTION_PASSWORD, "Copy password", "password-copy"),
        (ACTION_TOTP, "Copy one-time code", "clock"),
    ]
    .into_iter()
    .map(|(id, text, icon)| (id.into(), text.into(), icon.into()))
    .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    pub sources: Vec<usize>,
    pub terms: String,
    pub explicit: bool,
}

pub fn scope(query: &str, triggers: &[Option<String>]) -> Scope {
    let query = query.trim();
    let (first, rest) = query.split_once(char::is_whitespace).unwrap_or((query, ""));
    let first = first.to_lowercase();
    if let Some(index) = triggers
        .iter()
        .position(|t| t.as_deref() == Some(first.as_str()))
    {
        return Scope {
            sources: vec![index],
            terms: rest.trim().to_string(),
            explicit: true,
        };
    }
    let untriggered: Vec<usize> = (0..triggers.len())
        .filter(|&i| triggers[i].is_none())
        .collect();
    if untriggered.is_empty() {
        Scope {
            sources: (0..triggers.len()).collect(),
            terms: query.to_string(),
            explicit: true,
        }
    } else {
        Scope {
            sources: untriggered,
            terms: query.to_string(),
            explicit: false,
        }
    }
}

pub fn runner_config(triggers: &[Option<String>]) -> RunnerConfig {
    if triggers.iter().all(Option::is_some) {
        RunnerConfig {
            trigger_words: triggers.iter().flatten().cloned().collect(),
            min_letter_count: None,
        }
    } else {
        RunnerConfig {
            trigger_words: Vec::new(),
            min_letter_count: Some(MIN_UNTRIGGERED_LETTERS),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum MatchId {
    Item { source: usize, id: String },
    Unlock(usize),
    Lock(usize),
    Sync(usize),
    Inert,
}

fn encode(id: &MatchId) -> String {
    match id {
        MatchId::Item { source, id } => format!("item/{source}/{id}"),
        MatchId::Unlock(source) => format!("unlock/{source}"),
        MatchId::Lock(source) => format!("lock/{source}"),
        MatchId::Sync(source) => format!("sync/{source}"),
        MatchId::Inert => "inert".into(),
    }
}

fn decode(id: &str) -> Option<MatchId> {
    let mut parts = id.splitn(3, '/');
    let kind = parts.next()?;
    if kind == "inert" {
        return Some(MatchId::Inert);
    }
    let source: usize = parts.next()?.parse().ok()?;
    match (kind, parts.next()) {
        ("item", Some(id)) if !id.is_empty() => Some(MatchId::Item {
            source,
            id: id.to_string(),
        }),
        ("unlock", None) => Some(MatchId::Unlock(source)),
        ("lock", None) => Some(MatchId::Lock(source)),
        ("sync", None) => Some(MatchId::Sync(source)),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Action {
    Copy(Target),
    Open,
}

fn action_for(kind: Kind, action_id: &str) -> Option<Action> {
    match action_id {
        "" if kind == Kind::Login => Some(Action::Copy(Target::Password)),
        "" => Some(Action::Open),
        ACTION_USERNAME => Some(Action::Copy(Target::Username)),
        ACTION_PASSWORD => Some(Action::Copy(Target::Password)),
        ACTION_TOTP => Some(Action::Copy(Target::Totp)),
        ACTION_OPEN => Some(Action::Open),
        _ => None,
    }
}

#[derive(Default)]
struct SourceState {
    checked: Option<(LockState, Instant)>,
    last: Option<LockState>,
    entries: Arc<Vec<Entry>>,
    listed_at: Option<Instant>,
    totp: HashMap<String, bool>,
    scanning: bool,
    icon_service: Option<String>,
    refreshing: bool,
    error: Option<Error>,
}

struct Current {
    lock: Option<LockState>,
    error: Option<Error>,
    refreshing: bool,
}

pub struct Source {
    name: String,
    trigger: Option<String>,
    icon: String,
    website_icons: bool,
    backend: Arc<dyn Backend>,
    state: Mutex<SourceState>,
    refreshed: watch::Sender<u64>,
    saved: Option<PathBuf>,
}

impl Source {
    pub fn new(config: &SourceConfig, backend: Arc<dyn Backend>) -> Self {
        Source {
            name: config.name.clone(),
            trigger: config.trigger.clone(),
            icon: config.fallback_icon.clone(),
            website_icons: config.website_icons != WebsiteIcons::Off,
            backend,
            state: Mutex::new(SourceState {
                icon_service: match &config.website_icons {
                    WebsiteIcons::Url(url) => Some(url.clone()),
                    WebsiteIcons::Off | WebsiteIcons::BackendDefault => None,
                },
                ..SourceState::default()
            }),
            refreshed: watch::Sender::new(0),
            saved: None,
        }
    }

    pub fn with_saved_list(mut self, path: PathBuf) -> Self {
        if let Some(saved) = saved::load(&path) {
            let mut state = self.state();
            state.entries = Arc::new(saved.items.into_iter().map(Entry::new).collect());
            state.totp = saved.totp;
        }
        self.saved = Some(path);
        self
    }

    fn save(&self) {
        let Some(path) = &self.saved else {
            return;
        };
        let saved = {
            let state = self.state();
            Saved {
                items: state.entries.iter().map(|e| e.item.clone()).collect(),
                totp: state.totp.clone(),
            }
        };
        let _ = saved::store(path, &saved);
    }

    fn state(&self) -> std::sync::MutexGuard<'_, SourceState> {
        self.state.lock().expect("source state lock")
    }

    fn forget_lock_state(&self) {
        self.state().checked = None;
    }

    async fn lock_state(&self) -> Result<LockState> {
        let cached = {
            let state = self.state();
            state
                .checked
                .filter(|(_, at)| at.elapsed() < STATE_TTL)
                .map(|(s, _)| s)
        };
        if let Some(lock) = cached {
            return Ok(lock);
        }
        let lock = self.backend.state().await?;
        self.state().checked = Some((lock, Instant::now()));
        Ok(lock)
    }

    async fn refresh(self: &Arc<Self>) -> Result<LockState> {
        let lock = self.lock_state().await?;
        let relist = {
            let mut state = self.state();
            let was = state.last.replace(lock);
            match lock {
                LockState::Locked => false,
                LockState::Unlocked => {
                    was != Some(LockState::Unlocked)
                        || state.entries.is_empty()
                        || state.listed_at.is_none_or(|at| at.elapsed() > LIST_TTL)
                }
            }
        };
        if relist {
            let items = self.backend.list().await?;
            {
                let mut state = self.state();
                state.entries = Arc::new(items.into_iter().map(Entry::new).collect());
                state.listed_at = Some(Instant::now());
            }
            self.save();
            if self.website_icons
                && self.state().icon_service.is_none()
                && let Ok(service) = self.backend.icon_service().await
            {
                self.state().icon_service = Some(service);
            }
            self.start_scan();
        }
        Ok(lock)
    }

    async fn current(self: &Arc<Self>) -> Current {
        let mut refreshed = self.start_refresh();
        let _ = tokio::time::timeout(REFRESH_WAIT, refreshed.changed()).await;
        let state = self.state();
        Current {
            lock: state.last,
            error: state.error.clone(),
            refreshing: state.refreshing,
        }
    }

    fn start_refresh(self: &Arc<Self>) -> watch::Receiver<u64> {
        let refreshed = self.refreshed.subscribe();
        {
            let mut state = self.state();
            if state.refreshing {
                return refreshed;
            }
            state.refreshing = true;
        }
        let source = self.clone();
        tokio::spawn(async move {
            let result = source.refresh().await;
            {
                let mut state = source.state();
                state.refreshing = false;
                state.error = result.err();
            }
            source.refreshed.send_modify(|n| *n += 1);
        });
        refreshed
    }

    fn start_scan(self: &Arc<Self>) {
        let entries = {
            let mut state = self.state();
            if state.scanning {
                return;
            }
            state.scanning = true;
            state.entries.clone()
        };
        let source = self.clone();
        tokio::spawn(async move {
            source.scan(&entries).await;
            source.state().scanning = false;
            source.save();
        });
    }

    async fn scan(&self, entries: &[Entry]) {
        let Ok(protected) = self.backend.protected_ids() else {
            return;
        };
        for entry in entries.iter().filter(|e| e.item.kind == Kind::Login) {
            let id = &entry.item.id;
            if protected.contains(id) || self.state().totp.contains_key(id) {
                continue;
            }
            if !matches!(self.backend.state().await, Ok(LockState::Unlocked)) {
                return;
            }
            if let Ok(details) = self.backend.details(id).await {
                self.state().totp.insert(id.clone(), details.has_totp);
            }
        }
    }

    async fn ensure_unlocked(&self) -> Result<()> {
        if self.backend.state().await? == LockState::Unlocked {
            return Ok(());
        }
        let result = self.backend.unlock().await;
        self.forget_lock_state();
        result
    }

    fn entry(&self, id: &str) -> Option<Entry> {
        self.state()
            .entries
            .iter()
            .find(|e| e.item.id == id)
            .cloned()
    }
}

pub struct Runner {
    sources: Vec<Arc<Source>>,
    clipboard: Arc<dyn Clipboard>,
    desktop: Arc<dyn Desktop>,
    icons: Arc<dyn Icons>,
    problem: Option<String>,
    activation_token: Mutex<Option<String>>,
}

impl Runner {
    pub fn new(
        sources: Vec<Source>,
        clipboard: Arc<dyn Clipboard>,
        desktop: Arc<dyn Desktop>,
        icons: Arc<dyn Icons>,
        problem: Option<String>,
    ) -> Self {
        Runner {
            sources: sources.into_iter().map(Arc::new).collect(),
            clipboard,
            desktop,
            icons,
            problem,
            activation_token: Mutex::new(None),
        }
    }

    fn triggers(&self) -> Vec<Option<String>> {
        self.sources.iter().map(|s| s.trigger.clone()).collect()
    }

    pub fn config(&self) -> RunnerConfig {
        runner_config(&self.triggers())
    }

    pub fn set_activation_token(&self, token: String) {
        *self.activation_token.lock().expect("activation token lock") = Some(token);
    }

    pub async fn find(&self, query: &str) -> Vec<Match> {
        if let Some(problem) = &self.problem {
            return vec![Match {
                id: encode(&MatchId::Inert),
                text: "Password vault is not configured correctly".into(),
                icon: "dialog-error".into(),
                category_relevance: RELEVANCE_EXPLICIT,
                relevance: 1.0,
                subtext: problem.clone(),
                category: "Password vault".into(),
                actions: Vec::new(),
            }];
        }
        let scope = scope(query, &self.triggers());
        let mut tasks = JoinSet::new();
        for &index in &scope.sources {
            let source = self.sources[index].clone();
            let icons = self.icons.clone();
            let terms = scope.terms.clone();
            let explicit = scope.explicit;
            tasks.spawn(async move {
                let found = tokio::time::timeout(
                    SOURCE_TIMEOUT,
                    find_in(index, &source, icons.as_ref(), &terms, explicit),
                )
                .await
                .unwrap_or_else(|_| {
                    vec![error_match(
                        &source,
                        &Error::new("did not answer in time"),
                        explicit,
                    )]
                });
                (index, found)
            });
        }
        let mut found: Vec<(usize, Vec<Match>)> = tasks.join_all().await;
        found.sort_by_key(|(index, _)| *index);
        found.into_iter().flat_map(|(_, matches)| matches).collect()
    }

    pub async fn run(&self, match_id: &str, action_id: &str) {
        let Some(id) = decode(match_id) else {
            return;
        };
        let source_index = match &id {
            MatchId::Item { source, .. }
            | MatchId::Unlock(source)
            | MatchId::Lock(source)
            | MatchId::Sync(source) => *source,
            MatchId::Inert => return,
        };
        let Some(source) = self.sources.get(source_index).cloned() else {
            return;
        };
        let outcome = match id {
            MatchId::Item { id, .. } => self.run_item(&source, &id, action_id).await,
            MatchId::Unlock(_) => {
                let result = source.backend.unlock().await;
                source.forget_lock_state();
                result.map_err(|e| (format!("Could not unlock {}", source.name), e))
            }
            MatchId::Lock(_) => {
                let result = source.backend.lock().await;
                source.forget_lock_state();
                result.map_err(|e| (format!("Could not lock {}", source.name), e))
            }
            MatchId::Sync(_) => {
                let result = source.backend.sync().await;
                {
                    let mut state = source.state();
                    state.listed_at = None;
                    state.totp.clear();
                }
                result.map_err(|e| (format!("Could not sync {}", source.name), e))
            }
            MatchId::Inert => Ok(()),
        };
        if let Err((summary, error)) = outcome {
            self.desktop.notify(&summary, &error.to_string()).await;
        }
    }

    async fn run_item(
        &self,
        source: &Source,
        id: &str,
        action_id: &str,
    ) -> std::result::Result<(), (String, Error)> {
        let entry = source.entry(id);
        let kind = entry.as_ref().map_or(Kind::Login, |e| e.item.kind);
        let name = entry
            .as_ref()
            .map_or_else(|| "the item".to_string(), |e| e.item.name.clone());
        let Some(action) = action_for(kind, action_id) else {
            return Ok(());
        };
        match action {
            Action::Open => {
                let token = self
                    .activation_token
                    .lock()
                    .expect("activation token lock")
                    .take();
                let url = source
                    .backend
                    .item_url(id)
                    .await
                    .map_err(|e| (format!("Could not open {name}"), e))?;
                self.desktop
                    .open_url(&url, token)
                    .await
                    .map_err(|e| (format!("Could not open {name}"), e))
            }
            Action::Copy(target) => {
                let what = match target {
                    Target::Password => "password",
                    Target::Username => "username",
                    Target::Totp => "one-time code",
                };
                let failed = |e: Error| (format!("Could not copy the {what} of {name}"), e);
                source.ensure_unlocked().await.map_err(failed)?;
                let value: Zeroizing<String> =
                    source.backend.reveal(id, &target).await.map_err(failed)?;
                let content = if target == Target::Username {
                    Content::Plain
                } else {
                    Content::Secret
                };
                self.clipboard.copy(value, content).await.map_err(failed)
            }
        }
    }
}

async fn find_in(
    index: usize,
    source: &Arc<Source>,
    icons: &dyn Icons,
    terms: &str,
    explicit: bool,
) -> Vec<Match> {
    let current = source.current().await;
    let lock = match (current.lock, current.error) {
        (_, Some(error)) if !current.refreshing => {
            return vec![error_match(source, &error, explicit)];
        }
        (Some(lock), _) => lock,
        (None, _) => return vec![loading_match(source, explicit)],
    };
    if terms.is_empty() {
        return command_matches(index, source, lock, explicit);
    }
    let (entries, totp) = {
        let state = source.state();
        (state.entries.clone(), state.totp.clone())
    };
    if entries.is_empty() && lock == LockState::Unlocked && current.refreshing {
        return vec![loading_match(source, explicit)];
    }
    if entries.is_empty() && lock != LockState::Unlocked {
        return vec![unlock_match(
            index,
            source,
            explicit,
            format!("Unlock {} to search it", source.name),
        )];
    }
    let hits = index::search(&entries, terms, RESULT_LIMIT);
    let icon_service = source.state().icon_service.clone();
    if let Some(service) = icon_service {
        let hosts: Vec<String> = hits
            .iter()
            .filter_map(|hit| entries[hit.index].website())
            .filter_map(|url| index::host(&url))
            .collect();
        icons.wait(&service, &hosts, ICON_WAIT).await;
    }
    hits.into_iter()
        .enumerate()
        .map(|(rank, hit)| {
            let entry = &entries[hit.index];
            item_match(
                index,
                source,
                entry,
                totp.get(&entry.item.id).copied(),
                lock,
                icons,
                ranked_relevance(hit.score, rank),
                explicit,
            )
        })
        .collect()
}

pub fn ranked_relevance(score: f64, rank: usize) -> f64 {
    score * (1.0 - rank as f64 * 0.001)
}

fn category_relevance(explicit: bool) -> i32 {
    if explicit {
        RELEVANCE_EXPLICIT
    } else {
        RELEVANCE_MIXED
    }
}

#[allow(clippy::too_many_arguments)]
fn item_match(
    index: usize,
    source: &Source,
    entry: &Entry,
    has_totp: Option<bool>,
    lock: LockState,
    icons: &dyn Icons,
    score: f64,
    explicit: bool,
) -> Match {
    let item = &entry.item;
    let mut subtext: Vec<&str> = Vec::new();
    if let Some(user) = &item.user {
        subtext.push(user);
    }
    if let Some(folder) = &item.folder {
        subtext.push(folder);
    }
    if lock != LockState::Unlocked {
        subtext.push("locked");
    }
    let mut actions = Vec::new();
    if item.kind == Kind::Login {
        actions.push(ACTION_OPEN.to_string());
        if item.user.is_some() {
            actions.push(ACTION_USERNAME.to_string());
        }
        actions.push(ACTION_PASSWORD.to_string());
        if has_totp == Some(true) {
            actions.push(ACTION_TOTP.to_string());
        }
    }
    let icon_service = source.state().icon_service.clone();
    let icon = entry
        .website()
        .and_then(|url| index::host(&url))
        .zip(icon_service)
        .and_then(|(host, service)| icons.lookup(&service, &host))
        .unwrap_or_else(|| source.icon.clone());
    Match {
        id: encode(&MatchId::Item {
            source: index,
            id: item.id.clone(),
        }),
        text: item.name.clone(),
        icon,
        category_relevance: category_relevance(explicit),
        relevance: score,
        subtext: subtext.join(" · "),
        category: source.name.clone(),
        actions,
    }
}

fn loading_match(source: &Source, explicit: bool) -> Match {
    Match {
        id: encode(&MatchId::Inert),
        text: format!("Loading {}…", source.name),
        icon: "view-refresh".into(),
        category_relevance: category_relevance(explicit),
        relevance: 1.0,
        subtext: "Type again in a moment".into(),
        category: source.name.clone(),
        actions: Vec::new(),
    }
}

fn unlock_match(index: usize, source: &Source, explicit: bool, text: String) -> Match {
    Match {
        id: encode(&MatchId::Unlock(index)),
        text,
        icon: "object-unlocked".into(),
        category_relevance: category_relevance(explicit),
        relevance: 1.0,
        subtext: "Asks for your master password".into(),
        category: source.name.clone(),
        actions: Vec::new(),
    }
}

fn command_matches(index: usize, source: &Source, lock: LockState, explicit: bool) -> Vec<Match> {
    if lock != LockState::Unlocked {
        return vec![unlock_match(
            index,
            source,
            explicit,
            format!("Unlock {}", source.name),
        )];
    }
    let count = source.state().entries.len();
    let command = |id: MatchId, text: String, icon: &str, relevance: f64| Match {
        id: encode(&id),
        text,
        icon: icon.into(),
        category_relevance: category_relevance(explicit),
        relevance,
        subtext: if count == 1 {
            "1 item".into()
        } else {
            format!("{count} items")
        },
        category: source.name.clone(),
        actions: Vec::new(),
    };
    vec![
        command(
            MatchId::Lock(index),
            format!("Lock {}", source.name),
            "object-locked",
            1.0,
        ),
        command(
            MatchId::Sync(index),
            format!("Sync {}", source.name),
            "view-refresh",
            0.9,
        ),
    ]
}

fn error_match(source: &Source, error: &Error, explicit: bool) -> Match {
    Match {
        id: encode(&MatchId::Inert),
        text: format!("{} is unavailable", source.name),
        icon: "dialog-error".into(),
        category_relevance: category_relevance(explicit),
        relevance: 1.0,
        subtext: error.to_string(),
        category: source.name.clone(),
        actions: Vec::new(),
    }
}

#[cfg(test)]
mod tests;
