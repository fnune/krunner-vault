use std::collections::HashMap;
use std::sync::Arc;

use zbus::interface;
use zbus::{OwnedVariant as OwnedValue, Variant as Value};

use crate::runner::{self, Match, Runner};

pub const SERVICE: &str = "com.fnune.KRunnerVault";
pub const PATH: &str = "/runner";

type RemoteMatch = (
    String,
    String,
    String,
    i32,
    f64,
    HashMap<String, OwnedValue>,
);

pub struct KRunner {
    runner: Arc<Runner>,
}

impl KRunner {
    pub fn new(runner: Arc<Runner>) -> Self {
        KRunner { runner }
    }
}

fn owned(value: Value<'_>) -> OwnedValue {
    OwnedValue::try_from(value).expect("plain values have no file descriptors")
}

fn remote(m: Match) -> RemoteMatch {
    let mut properties = HashMap::new();
    properties.insert("subtext".to_string(), owned(Value::from(m.subtext)));
    properties.insert("category".to_string(), owned(Value::from(m.category)));
    properties.insert("actions".to_string(), owned(Value::from(m.actions)));
    (
        m.id,
        m.text,
        m.icon,
        m.category_relevance,
        m.relevance,
        properties,
    )
}

#[interface(name = "org.kde.krunner1")]
impl KRunner {
    async fn actions(&self) -> Vec<(String, String, String)> {
        runner::actions()
    }

    async fn config(&self) -> HashMap<String, OwnedValue> {
        let config = self.runner.config();
        let mut map = HashMap::new();
        if !config.trigger_words.is_empty() {
            map.insert(
                "TriggerWords".to_string(),
                owned(Value::from(config.trigger_words)),
            );
        }
        if let Some(count) = config.min_letter_count {
            map.insert("MinLetterCount".to_string(), owned(Value::from(count)));
        }
        map
    }

    #[zbus(name = "Match")]
    async fn find(&self, query: String) -> Vec<RemoteMatch> {
        self.runner
            .find(&query)
            .await
            .into_iter()
            .map(remote)
            .collect()
    }

    async fn run(&self, match_id: String, action_id: String) {
        let runner = self.runner.clone();
        tokio::spawn(async move { runner.run(&match_id, &action_id).await });
    }

    async fn set_activation_token(&self, token: String) {
        self.runner.set_activation_token(token);
    }

    async fn teardown(&self) {}
}
