use std::collections::HashSet;
use std::fmt;
use std::future::Future;
use std::pin::Pin;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(String);

impl Error {
    pub fn new(message: impl Into<String>) -> Self {
        Error(message.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockState {
    Unlocked,
    Locked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Login,
    Note,
    Card,
    Identity,
    SshKey,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub user: Option<String>,
    pub folder: Option<String>,
    pub kind: Kind,
    pub uris: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Details {
    pub has_totp: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Password,
    Username,
    Totp,
}

pub trait Backend: Send + Sync {
    fn state(&self) -> BoxFuture<'_, Result<LockState>>;
    fn list(&self) -> BoxFuture<'_, Result<Vec<Item>>>;
    fn protected_ids(&self) -> Result<HashSet<String>>;
    fn details<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Details>>;
    fn reveal<'a>(
        &'a self,
        id: &'a str,
        target: &'a Target,
    ) -> BoxFuture<'a, Result<Zeroizing<String>>>;
    fn unlock(&self) -> BoxFuture<'_, Result<()>>;
    fn lock(&self) -> BoxFuture<'_, Result<()>>;
    fn sync(&self) -> BoxFuture<'_, Result<()>>;
    fn item_url<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<String>>;
    fn icon_service(&self) -> BoxFuture<'_, Result<String>>;
}
