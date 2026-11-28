use std::collections::HashMap;

use zbus::Connection;
use zbus::Variant as Value;

use crate::backend::{BoxFuture, Error, Result};

pub const APP_NAME: &str = "Password vault";
pub const RUNNER_ID: &str = "krunner-vault";

pub trait Desktop: Send + Sync {
    fn notify<'a>(&'a self, summary: &'a str, body: &'a str) -> BoxFuture<'a, ()>;
    fn open_url<'a>(
        &'a self,
        url: &'a str,
        activation_token: Option<String>,
    ) -> BoxFuture<'a, Result<()>>;
}

pub struct SessionBus {
    connection: Connection,
}

impl SessionBus {
    pub fn new(connection: Connection) -> Self {
        SessionBus { connection }
    }
}

impl Desktop for SessionBus {
    fn notify<'a>(&'a self, summary: &'a str, body: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let hints: HashMap<&str, Value<'_>> = HashMap::new();
            let actions: Vec<&str> = Vec::new();
            let _ = self
                .connection
                .call_method(
                    Some("org.freedesktop.Notifications"),
                    "/org/freedesktop/Notifications",
                    Some("org.freedesktop.Notifications"),
                    "Notify",
                    &(
                        APP_NAME,
                        0u32,
                        "dialog-password",
                        summary,
                        body,
                        actions,
                        hints,
                        -1i32,
                    ),
                )
                .await;
        })
    }

    fn open_url<'a>(
        &'a self,
        url: &'a str,
        activation_token: Option<String>,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let mut options: HashMap<&str, Value<'_>> = HashMap::new();
            if let Some(token) = activation_token {
                options.insert("activation_token", Value::from(token));
            }
            self.connection
                .call_method(
                    Some("org.freedesktop.portal.Desktop"),
                    "/org/freedesktop/portal/desktop",
                    Some("org.freedesktop.portal.OpenURI"),
                    "OpenURI",
                    &("", url, options),
                )
                .await
                .map(drop)
                .map_err(|e| Error::new(format!("opening {url}: {e}")))
        })
    }
}

pub async fn show_runner() -> Result<()> {
    let connection = Connection::session()
        .await
        .map_err(|e| Error::new(format!("connecting to the session bus: {e}")))?;
    connection
        .call_method(
            Some("org.kde.krunner"),
            "/App",
            Some("org.kde.krunner.App"),
            "displaySingleRunner",
            &(RUNNER_ID,),
        )
        .await
        .map(drop)
        .map_err(|e| Error::new(format!("opening KRunner: {e}")))
}
