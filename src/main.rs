mod backend;
mod cli;
mod clipboard;
mod config;
mod dbus;
mod desktop;
mod icons;
mod index;
mod onepassword;
mod rbw;
mod runner;
mod saved;

use std::process::ExitCode;
use std::sync::Arc;

use backend::Backend;
use clipboard::Clipboard;
use config::{BackendConfig, Config, WebsiteIcons};
use icons::{Icons, NoIcons, Websites};
use runner::{Runner, Source};

const USAGE: &str = "usage: krunner-vault [serve | show | --version]

  serve      run the KRunner plugin on the session bus (default)
  show       open KRunner showing only this plugin";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first().map_or("serve", String::as_str);
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("krunner-vault: starting the async runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    let result = match command {
        "serve" if args.len() <= 1 => runtime.block_on(serve()),
        "show" if args.len() == 1 => runtime
            .block_on(desktop::show_runner())
            .map_err(|e| e.to_string()),
        "--version" | "-V" => {
            println!("krunner-vault {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "--help" | "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("krunner-vault: {e}");
            ExitCode::FAILURE
        }
    }
}

async fn serve() -> Result<(), String> {
    let (config, problem) = match config::path() {
        Some(path) => match config::load(&path) {
            Ok(config) => (config, None),
            Err(e) => (Config::default(), Some(e.to_string())),
        },
        None => (
            Config::default(),
            Some("cannot find the configuration folder: HOME is not set".into()),
        ),
    };
    let connection = zbus::Connection::session()
        .await
        .map_err(|e| format!("connecting to the session bus: {e}"))?;
    let clipboard: Arc<dyn Clipboard> = Arc::new(
        clipboard::Wayland::start(config.clipboard)
            .map_err(|e| format!("starting the clipboard thread: {e}"))?,
    );
    let icons: Arc<dyn Icons> = match config
        .sources
        .iter()
        .any(|source| source.website_icons != WebsiteIcons::Off)
        .then(Websites::new)
    {
        Some(Some(websites)) => Arc::new(websites),
        _ => Arc::new(NoIcons),
    };
    let sources = if problem.is_some() {
        Vec::new()
    } else {
        config
            .sources
            .iter()
            .map(|source| {
                let backend: Arc<dyn Backend> = match &source.backend {
                    BackendConfig::Rbw(rbw) => Arc::new(rbw::Rbw::new(rbw)),
                    BackendConfig::OnePassword(op) => Arc::new(onepassword::OnePassword::new(op)),
                };
                let source_entry = Source::new(source, backend);
                match saved::dir() {
                    Some(dir) => source_entry.with_saved_list(saved::file(&dir, &source.name)),
                    None => source_entry,
                }
            })
            .collect()
    };
    let desktop = Arc::new(desktop::SessionBus::new(connection.clone()));
    let runner = Arc::new(Runner::new(sources, clipboard, desktop, icons, problem));
    connection
        .object_server()
        .at(dbus::PATH, dbus::KRunner::new(runner))
        .await
        .map_err(|e| format!("serving {}: {e}", dbus::PATH))?;
    connection
        .request_name(dbus::SERVICE)
        .await
        .map_err(|e| format!("claiming {}: {e}", dbus::SERVICE))?;
    std::future::pending::<()>().await;
    Ok(())
}
