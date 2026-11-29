use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use zeroize::Zeroizing;

use super::*;
use crate::backend::{BoxFuture, Details, Item};
use crate::config::{BackendConfig, RbwConfig, WebsiteIcons};
use crate::icons::{Icons, NoIcons};

#[derive(Default)]
struct World {
    lock: Option<LockState>,
    items: Vec<Item>,
    totp: HashSet<String>,
    protected: HashSet<String>,
    fail_reveal: bool,
    lock_after_list: bool,
    list_delay: Option<std::time::Duration>,
    calls: Vec<String>,
}

#[derive(Clone, Default)]
struct FakeBackend(Arc<Mutex<World>>);

impl FakeBackend {
    fn world(&self) -> std::sync::MutexGuard<'_, World> {
        self.0.lock().unwrap()
    }

    fn set_lock(&self, lock: LockState) {
        self.world().lock = Some(lock);
    }

    fn calls(&self) -> Vec<String> {
        self.world().calls.clone()
    }
}

impl Backend for FakeBackend {
    fn state(&self) -> BoxFuture<'_, Result<LockState>> {
        Box::pin(async move { Ok(self.world().lock.unwrap_or(LockState::Locked)) })
    }

    fn list(&self) -> BoxFuture<'_, Result<Vec<Item>>> {
        Box::pin(async move {
            let delay = self.world().list_delay;
            if let Some(delay) = delay {
                tokio::time::sleep(delay).await;
            }
            let mut world = self.world();
            world.calls.push("list".into());
            if world.lock_after_list {
                world.lock = Some(LockState::Locked);
            }
            Ok(world.items.clone())
        })
    }

    fn protected_ids(&self) -> Result<HashSet<String>> {
        Ok(self.world().protected.clone())
    }

    fn details<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Details>> {
        Box::pin(async move {
            let mut world = self.world();
            world.calls.push(format!("details {id}"));
            Ok(Details {
                has_totp: world.totp.contains(id),
            })
        })
    }

    fn reveal<'a>(
        &'a self,
        id: &'a str,
        target: &'a Target,
    ) -> BoxFuture<'a, Result<Zeroizing<String>>> {
        Box::pin(async move {
            let mut world = self.world();
            world.calls.push(format!("reveal {id} {target:?}"));
            if world.fail_reveal {
                return Err(Error::new("no such field"));
            }
            Ok(Zeroizing::new(format!("{target:?} of {id}")))
        })
    }

    fn unlock(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            let mut world = self.world();
            world.calls.push("unlock".into());
            world.lock = Some(LockState::Unlocked);
            Ok(())
        })
    }

    fn lock(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            let mut world = self.world();
            world.calls.push("lock".into());
            world.lock = Some(LockState::Locked);
            Ok(())
        })
    }

    fn sync(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            self.world().calls.push("sync".into());
            Ok(())
        })
    }

    fn item_url<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move { Ok(format!("https://vault.example/#/vault?itemId={id}")) })
    }

    fn icon_service(&self) -> BoxFuture<'_, Result<String>> {
        Box::pin(async { Ok("https://icons.example/{host}.png".into()) })
    }
}

#[derive(Default)]
struct FakeClipboard(Mutex<Vec<(String, Content)>>);

impl Clipboard for FakeClipboard {
    fn copy(&self, text: Zeroizing<String>, content: Content) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            self.0.lock().unwrap().push((text.to_string(), content));
            Ok(())
        })
    }
}

#[derive(Default)]
struct FakeDesktop {
    notes: Mutex<Vec<String>>,
    opened: Mutex<Vec<(String, Option<String>)>>,
}

impl Desktop for FakeDesktop {
    fn notify<'a>(&'a self, summary: &'a str, body: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            self.notes
                .lock()
                .unwrap()
                .push(format!("{summary}: {body}"))
        })
    }

    fn open_url<'a>(
        &'a self,
        url: &'a str,
        activation_token: Option<String>,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            self.opened
                .lock()
                .unwrap()
                .push((url.into(), activation_token));
            Ok(())
        })
    }
}

fn login(id: &str, name: &str, user: Option<&str>) -> Item {
    Item {
        id: id.into(),
        name: name.into(),
        user: user.map(Into::into),
        folder: None,
        kind: Kind::Login,
        uris: Vec::new(),
    }
}

fn source_config(name: &str, trigger: Option<&str>) -> SourceConfig {
    SourceConfig {
        name: name.into(),
        trigger: trigger.map(Into::into),
        fallback_icon: "dialog-password".into(),
        website_icons: WebsiteIcons::BackendDefault,
        backend: BackendConfig::Rbw(RbwConfig {
            executable: PathBuf::from("rbw"),
            profile: None,
        }),
    }
}

struct Harness {
    runner: Runner,
    backend: FakeBackend,
    clipboard: Arc<FakeClipboard>,
    desktop: Arc<FakeDesktop>,
}

fn harness(items: Vec<Item>) -> Harness {
    let backend = FakeBackend::default();
    backend.world().items = items;
    let clipboard = Arc::new(FakeClipboard::default());
    let desktop = Arc::new(FakeDesktop::default());
    let runner = Runner::new(
        vec![Source::new(
            &source_config("Bitwarden", Some("bw")),
            Arc::new(backend.clone()),
        )],
        clipboard.clone(),
        desktop.clone(),
        Arc::new(NoIcons),
        None,
    );
    Harness {
        runner,
        backend,
        clipboard,
        desktop,
    }
}

async fn settle() {
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
}

fn texts(matches: &[Match]) -> Vec<String> {
    matches.iter().map(|m| m.text.clone()).collect()
}

#[test]
fn trigger_word_scopes_the_query_to_one_source() {
    let triggers = vec![Some("bw".to_string()), Some("op".to_string())];
    assert_eq!(
        scope("op git hub", &triggers),
        Scope {
            sources: vec![1],
            terms: "git hub".into(),
            explicit: true
        }
    );
    assert_eq!(scope("BW", &triggers).sources, vec![0]);
    assert_eq!(scope("BW", &triggers).terms, "");
}

#[test]
fn without_a_trigger_all_sources_are_searched_when_every_source_has_one() {
    let triggers = vec![Some("bw".to_string()), Some("op".to_string())];
    let scoped = scope("github", &triggers);
    assert_eq!(scoped.sources, vec![0, 1]);
    assert!(scoped.explicit);
}

#[test]
fn without_a_trigger_only_untriggered_sources_are_searched_otherwise() {
    let triggers = vec![Some("bw".to_string()), None];
    let scoped = scope("github", &triggers);
    assert_eq!(scoped.sources, vec![1]);
    assert!(!scoped.explicit);
}

#[test]
fn krunner_filters_by_trigger_words_only_when_every_source_has_one() {
    let all = runner_config(&[Some("bw".into()), Some("op".into())]);
    assert_eq!(all.trigger_words, vec!["bw", "op"]);
    assert_eq!(all.min_letter_count, None);
    let mixed = runner_config(&[Some("bw".into()), None]);
    assert!(mixed.trigger_words.is_empty());
    assert_eq!(mixed.min_letter_count, Some(3));
}

#[test]
fn match_ids_round_trip() {
    for id in [
        MatchId::Item {
            source: 2,
            id: "0f2e/with/slashes".into(),
        },
        MatchId::Unlock(0),
        MatchId::Lock(1),
        MatchId::Sync(3),
        MatchId::Inert,
    ] {
        assert_eq!(decode(&encode(&id)), Some(id));
    }
    assert_eq!(decode("item/x/id"), None);
    assert_eq!(decode("unlock/0/extra"), None);
}

#[test]
fn enter_copies_a_login_password_and_opens_other_kinds() {
    assert_eq!(
        action_for(Kind::Login, ""),
        Some(Action::Copy(Target::Password))
    );
    assert_eq!(action_for(Kind::Note, ""), Some(Action::Open));
    assert_eq!(action_for(Kind::Card, ""), Some(Action::Open));
    assert_eq!(
        action_for(Kind::Login, ACTION_PASSWORD),
        Some(Action::Copy(Target::Password))
    );
    assert_eq!(
        action_for(Kind::Login, ACTION_TOTP),
        Some(Action::Copy(Target::Totp))
    );
    assert_eq!(action_for(Kind::Login, "unknown"), None);
}

#[tokio::test]
async fn a_locked_vault_with_no_index_offers_to_unlock() {
    let h = harness(vec![login("1", "GitHub", None)]);
    h.backend.set_lock(LockState::Locked);
    let found = h.runner.find("bw git").await;
    assert_eq!(texts(&found), vec!["Unlock Bitwarden to search it"]);
    assert!(!h.backend.calls().contains(&"list".to_string()));
}

#[tokio::test]
async fn items_stay_searchable_after_the_vault_locks() {
    let h = harness(vec![
        login("1", "GitHub", Some("me")),
        login("2", "Mail", None),
    ]);
    h.backend.set_lock(LockState::Unlocked);
    let found = h.runner.find("bw git").await;
    assert_eq!(texts(&found), vec!["GitHub"]);
    assert_eq!(found[0].subtext, "me");

    h.backend.set_lock(LockState::Locked);
    h.runner.sources[0].forget_lock_state();
    let found = h.runner.find("bw git").await;
    assert_eq!(texts(&found), vec!["GitHub"]);
    assert_eq!(found[0].subtext, "me · locked");
}

#[tokio::test]
async fn the_last_list_stays_searchable_when_the_vault_locks() {
    let h = harness(vec![login("1", "GitHub", None)]);
    h.backend.set_lock(LockState::Unlocked);
    assert_eq!(texts(&h.runner.find("bw git").await), vec!["GitHub"]);
    h.backend.set_lock(LockState::Locked);
    h.runner.sources[0].forget_lock_state();
    let found = h.runner.find("bw git").await;
    assert_eq!(texts(&found), vec!["GitHub"]);
    assert!(found[0].subtext.ends_with("locked"));
}

#[tokio::test]
async fn running_a_locked_item_unlocks_then_copies_the_password_as_a_secret() {
    let h = harness(vec![login("1", "GitHub", None)]);
    h.backend.set_lock(LockState::Unlocked);
    let found = h.runner.find("bw git").await;
    h.backend.set_lock(LockState::Locked);

    h.runner.run(&found[0].id, "").await;

    let calls = h.backend.calls();
    let unlock = calls.iter().position(|c| c == "unlock").unwrap();
    let reveal = calls.iter().position(|c| c == "reveal 1 Password").unwrap();
    assert!(unlock < reveal);
    assert_eq!(
        *h.clipboard.0.lock().unwrap(),
        vec![("Password of 1".to_string(), Content::Secret)]
    );
}

#[tokio::test]
async fn usernames_are_copied_as_plain_text() {
    let h = harness(vec![login("1", "GitHub", Some("me"))]);
    h.backend.set_lock(LockState::Unlocked);
    let found = h.runner.find("bw git").await;
    h.runner.run(&found[0].id, ACTION_USERNAME).await;
    assert_eq!(
        *h.clipboard.0.lock().unwrap(),
        vec![("Username of 1".to_string(), Content::Plain)]
    );
}

#[tokio::test]
async fn the_totp_button_appears_only_on_items_known_to_have_a_code() {
    let h = harness(vec![
        login("1", "GitHub", Some("me")),
        login("2", "Gitea", None),
        login("3", "Git server", None),
    ]);
    h.backend.world().totp = HashSet::from(["1".to_string(), "3".to_string()]);
    h.backend.world().protected = HashSet::from(["3".to_string()]);
    h.backend.set_lock(LockState::Unlocked);

    h.runner.find("bw git").await;
    settle().await;

    let after = h.runner.find("bw git").await;
    let actions = |name: &str| {
        after
            .iter()
            .find(|m| m.text == name)
            .unwrap()
            .actions
            .clone()
    };
    assert_eq!(
        actions("GitHub"),
        vec![ACTION_OPEN, ACTION_USERNAME, ACTION_PASSWORD, ACTION_TOTP]
    );
    assert_eq!(actions("Gitea"), vec![ACTION_OPEN, ACTION_PASSWORD]);
    assert_eq!(actions("Git server"), vec![ACTION_OPEN, ACTION_PASSWORD]);
    assert!(!h.backend.calls().contains(&"details 3".to_string()));
}

#[tokio::test]
async fn the_totp_scan_stops_when_the_vault_locks() {
    let h = harness(vec![login("1", "A", None), login("2", "B", None)]);
    h.backend.set_lock(LockState::Unlocked);
    h.backend.world().lock_after_list = true;
    h.runner.find("bw a").await;
    settle().await;
    assert!(!h.backend.calls().iter().any(|c| c.starts_with("details")));
}

#[tokio::test]
async fn open_passes_the_activation_token_once() {
    let h = harness(vec![login("1", "GitHub", None)]);
    h.backend.set_lock(LockState::Unlocked);
    let found = h.runner.find("bw git").await;
    h.runner.set_activation_token("token-1".into());
    h.runner.run(&found[0].id, ACTION_OPEN).await;
    h.runner.run(&found[0].id, ACTION_OPEN).await;
    let opened = h.desktop.opened.lock().unwrap().clone();
    assert_eq!(
        opened[0],
        (
            "https://vault.example/#/vault?itemId=1".to_string(),
            Some("token-1".to_string())
        )
    );
    assert_eq!(opened[1].1, None);
}

#[tokio::test]
async fn failures_are_reported_as_notifications() {
    let h = harness(vec![login("1", "GitHub", None)]);
    h.backend.set_lock(LockState::Unlocked);
    h.backend.world().fail_reveal = true;
    let found = h.runner.find("bw git").await;
    h.runner.run(&found[0].id, "").await;
    assert_eq!(
        *h.desktop.notes.lock().unwrap(),
        vec!["Could not copy the password of GitHub: no such field".to_string()]
    );
    assert!(h.clipboard.0.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_bare_trigger_lists_vault_commands() {
    let h = harness(vec![login("1", "GitHub", None)]);
    h.backend.set_lock(LockState::Locked);
    assert_eq!(texts(&h.runner.find("bw").await), vec!["Unlock Bitwarden"]);
    h.backend.set_lock(LockState::Unlocked);
    h.runner.sources[0].forget_lock_state();
    let found = h.runner.find("bw").await;
    assert_eq!(texts(&found), vec!["Lock Bitwarden", "Sync Bitwarden"]);
    assert_eq!(found[0].subtext, "1 item");
}

#[tokio::test]
async fn a_configuration_problem_is_shown_instead_of_results() {
    let runner = Runner::new(
        Vec::new(),
        Arc::new(FakeClipboard::default()),
        Arc::new(FakeDesktop::default()),
        Arc::new(NoIcons),
        Some("two sources are named \"A\"".into()),
    );
    let found = runner.find("anything").await;
    assert_eq!(found[0].subtext, "two sources are named \"A\"");
}

#[test]
fn relevance_keeps_the_search_order_when_scores_tie() {
    assert!(ranked_relevance(1.0, 0) > ranked_relevance(1.0, 1));
    assert!(ranked_relevance(1.0, 19) > ranked_relevance(0.9, 0));
}

#[tokio::test]
async fn results_reach_krunner_in_search_order() {
    let h = harness(vec![
        login("1", "Git recovery", None),
        login("2", "GitHub", None),
        login("3", "GitLab", None),
    ]);
    h.backend.set_lock(LockState::Unlocked);
    let found = h.runner.find("bw git").await;
    assert_eq!(texts(&found), vec!["GitHub", "GitLab", "Git recovery"]);
    assert!(found.windows(2).all(|w| w[0].relevance > w[1].relevance));
}

#[derive(Default)]
struct RecordingIcons(Mutex<Vec<(String, String)>>);

impl Icons for RecordingIcons {
    fn lookup(&self, service: &str, host: &str) -> Option<String> {
        self.0
            .lock()
            .unwrap()
            .push((service.to_string(), host.to_string()));
        None
    }
}

async fn icon_requests(website_icons: WebsiteIcons) -> Vec<(String, String)> {
    let backend = FakeBackend::default();
    backend.world().items = vec![Item {
        uris: vec!["https://github.com/login".into()],
        ..login("1", "GitHub", None)
    }];
    backend.set_lock(LockState::Unlocked);
    let icons = Arc::new(RecordingIcons::default());
    let mut config = source_config("Bitwarden", Some("bw"));
    config.website_icons = website_icons;
    let runner = Runner::new(
        vec![Source::new(&config, Arc::new(backend))],
        Arc::new(FakeClipboard::default()),
        Arc::new(FakeDesktop::default()),
        icons.clone(),
        None,
    );
    runner.find("bw git").await;
    icons.0.lock().unwrap().clone()
}

#[tokio::test]
async fn website_icons_come_from_the_backend_service_unless_configured() {
    assert_eq!(
        icon_requests(WebsiteIcons::BackendDefault).await,
        vec![(
            "https://icons.example/{host}.png".to_string(),
            "github.com".to_string()
        )]
    );
    assert_eq!(
        icon_requests(WebsiteIcons::Url(
            "https://vw.example/icons/{host}/icon.png".into()
        ))
        .await,
        vec![(
            "https://vw.example/icons/{host}/icon.png".to_string(),
            "github.com".to_string()
        )]
    );
}

#[tokio::test(start_paused = true)]
async fn a_slow_list_keeps_running_across_searches() {
    let h = harness(vec![login("1", "GitHub", None)]);
    h.backend.set_lock(LockState::Unlocked);
    h.backend.world().list_delay = Some(Duration::from_secs(5));

    assert_eq!(
        texts(&h.runner.find("bw git").await),
        vec!["Loading Bitwarden…"]
    );
    assert_eq!(
        texts(&h.runner.find("bw gith").await),
        vec!["Loading Bitwarden…"]
    );
    tokio::time::sleep(Duration::from_secs(5)).await;

    assert_eq!(texts(&h.runner.find("bw github").await), vec!["GitHub"]);
    let lists = h.backend.calls().iter().filter(|c| *c == "list").count();
    assert_eq!(lists, 1);
}

#[derive(Default)]
struct SlowIcons(Mutex<HashSet<String>>);

impl Icons for SlowIcons {
    fn lookup(&self, _: &str, host: &str) -> Option<String> {
        self.0
            .lock()
            .unwrap()
            .contains(host)
            .then(|| format!("/icons/{host}.png"))
    }

    fn wait<'a>(&'a self, _: &'a str, hosts: &'a [String], _: Duration) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            self.0.lock().unwrap().extend(hosts.iter().cloned());
        })
    }
}

#[tokio::test]
async fn the_first_search_waits_for_its_icons() {
    let backend = FakeBackend::default();
    backend.world().items = vec![Item {
        uris: vec!["https://github.com/login".into()],
        ..login("1", "GitHub", None)
    }];
    backend.set_lock(LockState::Unlocked);
    let runner = Runner::new(
        vec![Source::new(
            &source_config("Bitwarden", Some("bw")),
            Arc::new(backend),
        )],
        Arc::new(FakeClipboard::default()),
        Arc::new(FakeDesktop::default()),
        Arc::new(SlowIcons::default()),
        None,
    );
    let found = runner.find("bw git").await;
    assert_eq!(found[0].icon, "/icons/github.com.png");
}

#[tokio::test]
async fn the_last_list_survives_a_restart_through_the_saved_file() {
    let dir = std::env::temp_dir().join(format!("krunner-vault-restart-{}", std::process::id()));
    let path = crate::saved::file(&dir, "Bitwarden");
    let backend = FakeBackend::default();
    backend.world().items = vec![login("1", "GitHub", None)];
    backend.world().totp = HashSet::from(["1".to_string()]);
    backend.set_lock(LockState::Unlocked);
    let start = |backend: FakeBackend| {
        Runner::new(
            vec![
                Source::new(&source_config("Bitwarden", Some("bw")), Arc::new(backend))
                    .with_saved_list(path.clone()),
            ],
            Arc::new(FakeClipboard::default()),
            Arc::new(FakeDesktop::default()),
            Arc::new(NoIcons),
            None,
        )
    };
    let first = start(backend.clone());
    first.find("bw git").await;
    settle().await;

    let restarted = FakeBackend::default();
    restarted.set_lock(LockState::Locked);
    let found = start(restarted.clone()).find("bw git").await;
    assert_eq!(texts(&found), vec!["GitHub"]);
    assert!(found[0].actions.contains(&ACTION_TOTP.to_string()));
    assert!(!restarted.calls().contains(&"list".to_string()));
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn a_source_with_website_icons_off_asks_for_none() {
    assert!(icon_requests(WebsiteIcons::Off).await.is_empty());
}
