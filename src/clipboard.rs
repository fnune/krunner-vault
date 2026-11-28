use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec};
use tokio::sync::oneshot;
use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry::WlRegistry, wl_seat::WlSeat};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop, event_created_child,
};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::ExtDataControlOfferV1,
    ext_data_control_source_v1::{self, ExtDataControlSourceV1},
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{self, ZwlrDataControlDeviceV1},
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    zwlr_data_control_offer_v1::ZwlrDataControlOfferV1,
    zwlr_data_control_source_v1::{self, ZwlrDataControlSourceV1},
};
use zeroize::Zeroizing;

use crate::backend::{BoxFuture, Error, Result};
use crate::config::ClipboardConfig;

pub const PASTE_GRACE: Duration = Duration::from_millis(500);
const PASSWORD_HINT: &str = "x-kde-passwordManagerHint";
const TEXT_MIMES: [&str; 5] = [
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "STRING",
    "TEXT",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Content {
    Secret,
    Plain,
}

pub trait Clipboard: Send + Sync {
    fn copy(&self, text: Zeroizing<String>, content: Content) -> BoxFuture<'_, Result<()>>;
}

pub fn is_text_mime(mime: &str) -> bool {
    TEXT_MIMES.iter().any(|m| m.eq_ignore_ascii_case(mime))
}

pub fn clear_deadline(
    policy: &ClipboardConfig,
    copied_at: Instant,
    first_paste: Option<Instant>,
) -> Option<Instant> {
    let timed = policy.clear_after.map(|after| copied_at + after);
    let pasted = first_paste
        .filter(|_| policy.clear_on_paste)
        .map(|at| at + PASTE_GRACE);
    match (timed, pasted) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

struct Request {
    text: Zeroizing<String>,
    content: Content,
    reply: oneshot::Sender<Result<()>>,
}

pub struct Wayland {
    requests: mpsc::Sender<Request>,
    waker: UnixStream,
}

impl Wayland {
    pub fn start(policy: ClipboardConfig) -> std::io::Result<Self> {
        let (requests, inbox) = mpsc::channel();
        let (waker, wake_reader) = UnixStream::pair()?;
        wake_reader.set_nonblocking(true)?;
        std::thread::Builder::new()
            .name("clipboard".into())
            .spawn(move || run(policy, inbox, wake_reader))?;
        Ok(Wayland { requests, waker })
    }
}

impl Clipboard for Wayland {
    fn copy(&self, text: Zeroizing<String>, content: Content) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            let (reply, answer) = oneshot::channel();
            self.requests
                .send(Request {
                    text,
                    content,
                    reply,
                })
                .map_err(|_| Error::new("the clipboard thread has stopped"))?;
            (&self.waker)
                .write_all(&[1])
                .map_err(|e| Error::new(format!("waking the clipboard thread: {e}")))?;
            answer
                .await
                .map_err(|_| Error::new("the clipboard thread has stopped"))?
        })
    }
}

fn run(policy: ClipboardConfig, inbox: mpsc::Receiver<Request>, wake_reader: UnixStream) {
    match Session::connect(policy) {
        Ok((session, queue)) => session.serve(queue, &inbox, wake_reader),
        Err(error) => {
            while let Ok(request) = inbox.recv() {
                let _ = request.reply.send(Err(error.clone()));
            }
        }
    }
}

enum Device {
    Ext(ExtDataControlDeviceV1),
    Wlr(ZwlrDataControlDeviceV1),
}

enum Manager {
    Ext(ExtDataControlManagerV1),
    Wlr(ZwlrDataControlManagerV1),
}

enum Source {
    Ext(ExtDataControlSourceV1),
    Wlr(ZwlrDataControlSourceV1),
}

impl Source {
    fn offer(&self, mime: &str) {
        match self {
            Source::Ext(s) => s.offer(mime.into()),
            Source::Wlr(s) => s.offer(mime.into()),
        }
    }

    fn destroy(&self) {
        match self {
            Source::Ext(s) => s.destroy(),
            Source::Wlr(s) => s.destroy(),
        }
    }

    fn id(&self) -> wayland_client::backend::ObjectId {
        match self {
            Source::Ext(s) => s.id(),
            Source::Wlr(s) => s.id(),
        }
    }
}

struct Owned {
    source: Source,
    text: Zeroizing<String>,
    content: Content,
    copied_at: Instant,
    first_paste: Option<Instant>,
}

struct Session {
    connection: Connection,
    policy: ClipboardConfig,
    manager: Manager,
    device: Device,
    owned: Option<Owned>,
    broken: Option<Error>,
}

fn connect_socket() -> Result<Connection> {
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        return Connection::connect_to_env()
            .map_err(|e| Error::new(format!("connecting to Wayland: {e}")));
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .ok_or_else(|| {
            Error::new("connecting to Wayland: neither WAYLAND_DISPLAY nor XDG_RUNTIME_DIR is set")
        })?;
    let stream = std::os::unix::net::UnixStream::connect(runtime.join("wayland-0"))
        .map_err(|e| Error::new(format!("connecting to Wayland at wayland-0: {e}")))?;
    Connection::from_socket(stream).map_err(|e| Error::new(format!("connecting to Wayland: {e}")))
}

impl Session {
    fn connect(policy: ClipboardConfig) -> Result<(Self, EventQueue<Self>)> {
        let connection = connect_socket()?;
        let (globals, queue): (GlobalList, EventQueue<Self>) = registry_queue_init(&connection)
            .map_err(|e| Error::new(format!("reading Wayland globals: {e}")))?;
        let qh = queue.handle();
        let seat: WlSeat = globals
            .bind(&qh, 1..=9, ())
            .map_err(|e| Error::new(format!("the compositor has no seat: {e}")))?;
        let manager = match globals.bind::<ExtDataControlManagerV1, _, _>(&qh, 1..=1, ()) {
            Ok(m) => Manager::Ext(m),
            Err(_) => Manager::Wlr(
                globals
                    .bind::<ZwlrDataControlManagerV1, _, _>(&qh, 1..=2, ())
                    .map_err(|_| {
                        Error::new(
                            "the compositor offers no clipboard protocol for background programs \
                     (ext-data-control-v1 or wlr-data-control-unstable-v1)",
                        )
                    })?,
            ),
        };
        let device = match &manager {
            Manager::Ext(m) => Device::Ext(m.get_data_device(&seat, &qh, ())),
            Manager::Wlr(m) => Device::Wlr(m.get_data_device(&seat, &qh, ())),
        };
        let session = Session {
            connection,
            policy,
            manager,
            device,
            owned: None,
            broken: None,
        };
        Ok((session, queue))
    }

    fn serve(
        mut self,
        mut queue: EventQueue<Self>,
        inbox: &mpsc::Receiver<Request>,
        mut wake_reader: UnixStream,
    ) {
        let qh = queue.handle();
        loop {
            if queue.dispatch_pending(&mut self).is_err() || self.connection.flush().is_err() {
                self.fail_all(inbox, Error::new("the Wayland connection was lost"));
                return;
            }
            let Some(guard) = queue.prepare_read() else {
                continue;
            };
            let deadline = self.deadline();
            let timeout = deadline.map(|d| {
                let left = d.saturating_duration_since(Instant::now());
                Timespec {
                    tv_sec: left.as_secs() as i64,
                    tv_nsec: i64::from(left.subsec_nanos()),
                }
            });
            let (wayland_ready, wake_ready) = {
                let wayland_fd = guard.connection_fd();
                let mut fds = [
                    PollFd::new(&wayland_fd, PollFlags::IN),
                    PollFd::new(&wake_reader, PollFlags::IN),
                ];
                match rustix::event::poll(&mut fds, timeout.as_ref()) {
                    Ok(_) | Err(rustix::io::Errno::INTR) => {}
                    Err(_) => {
                        self.fail_all(
                            inbox,
                            Error::new("waiting on the Wayland connection failed"),
                        );
                        return;
                    }
                }
                (!fds[0].revents().is_empty(), !fds[1].revents().is_empty())
            };
            if wayland_ready {
                if guard.read().is_err() {
                    self.fail_all(inbox, Error::new("the Wayland connection was lost"));
                    return;
                }
            } else {
                drop(guard);
            }
            if wake_ready {
                let mut buffer = [0u8; 64];
                while matches!(wake_reader.read(&mut buffer), Ok(n) if n > 0) {}
            }
            while let Ok(request) = inbox.try_recv() {
                let result = self.take(request.text, request.content, &qh);
                let _ = request.reply.send(result);
            }
            if self.deadline().is_some_and(|d| d <= Instant::now()) {
                self.clear();
            }
        }
    }

    fn fail_all(&self, inbox: &mpsc::Receiver<Request>, error: Error) {
        while let Ok(request) = inbox.recv() {
            let _ = request.reply.send(Err(error.clone()));
        }
    }

    fn deadline(&self) -> Option<Instant> {
        let owned = self
            .owned
            .as_ref()
            .filter(|o| o.content == Content::Secret)?;
        clear_deadline(&self.policy, owned.copied_at, owned.first_paste)
    }

    fn take(
        &mut self,
        text: Zeroizing<String>,
        content: Content,
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        if let Some(error) = &self.broken {
            return Err(error.clone());
        }
        let source = match &self.manager {
            Manager::Ext(m) => Source::Ext(m.create_data_source(qh, ())),
            Manager::Wlr(m) => Source::Wlr(m.create_data_source(qh, ())),
        };
        for mime in TEXT_MIMES {
            source.offer(mime);
        }
        if content == Content::Secret {
            source.offer(PASSWORD_HINT);
        }
        match (&self.device, &source) {
            (Device::Ext(d), Source::Ext(s)) => d.set_selection(Some(s)),
            (Device::Wlr(d), Source::Wlr(s)) => d.set_selection(Some(s)),
            _ => return Err(Error::new("mismatched clipboard protocol objects")),
        }
        if let Some(previous) = self.owned.replace(Owned {
            source,
            text,
            content,
            copied_at: Instant::now(),
            first_paste: None,
        }) {
            previous.source.destroy();
        }
        self.connection
            .flush()
            .map_err(|e| Error::new(format!("sending the clipboard to the compositor: {e}")))
    }

    fn clear(&mut self) {
        let Some(owned) = self.owned.take() else {
            return;
        };
        match &self.device {
            Device::Ext(d) => d.set_selection(None),
            Device::Wlr(d) => d.set_selection(None),
        }
        owned.source.destroy();
        let _ = self.connection.flush();
    }

    fn send(&mut self, source: wayland_client::backend::ObjectId, mime: &str, fd: OwnedFd) {
        let Some(owned) = self.owned.as_mut().filter(|o| o.source.id() == source) else {
            return;
        };
        let payload: &[u8] = if mime == PASSWORD_HINT {
            b"secret"
        } else if is_text_mime(mime) {
            if owned.first_paste.is_none() {
                owned.first_paste = Some(Instant::now());
            }
            owned.text.as_bytes()
        } else {
            return;
        };
        let mut file = std::fs::File::from(fd);
        let _ = file.write_all(payload);
    }

    fn cancelled(&mut self, source: wayland_client::backend::ObjectId) {
        if self.owned.as_ref().is_some_and(|o| o.source.id() == source) {
            self.owned = None;
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Session {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Session: ignore WlSeat);
delegate_noop!(Session: ExtDataControlManagerV1);
delegate_noop!(Session: ZwlrDataControlManagerV1);
delegate_noop!(Session: ignore ExtDataControlOfferV1);
delegate_noop!(Session: ignore ZwlrDataControlOfferV1);

impl Dispatch<ExtDataControlDeviceV1, ()> for Session {
    fn event(
        state: &mut Self,
        _: &ExtDataControlDeviceV1,
        event: ext_data_control_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_device_v1::Event::Selection { id: Some(offer) }
            | ext_data_control_device_v1::Event::PrimarySelection { id: Some(offer) } => {
                offer.destroy()
            }
            ext_data_control_device_v1::Event::Finished => {
                state.broken = Some(Error::new("the compositor stopped the clipboard device"));
                state.owned = None;
            }
            _ => {}
        }
    }

    event_created_child!(Session, ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ZwlrDataControlDeviceV1, ()> for Session {
    fn event(
        state: &mut Self,
        _: &ZwlrDataControlDeviceV1,
        event: zwlr_data_control_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_data_control_device_v1::Event::Selection { id: Some(offer) }
            | zwlr_data_control_device_v1::Event::PrimarySelection { id: Some(offer) } => {
                offer.destroy()
            }
            zwlr_data_control_device_v1::Event::Finished => {
                state.broken = Some(Error::new("the compositor stopped the clipboard device"));
                state.owned = None;
            }
            _ => {}
        }
    }

    event_created_child!(Session, ZwlrDataControlDeviceV1, [
        zwlr_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ZwlrDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ExtDataControlSourceV1, ()> for Session {
    fn event(
        state: &mut Self,
        source: &ExtDataControlSourceV1,
        event: ext_data_control_source_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_source_v1::Event::Send { mime_type, fd } => {
                state.send(source.id(), &mime_type, fd)
            }
            ext_data_control_source_v1::Event::Cancelled => {
                state.cancelled(source.id());
                source.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrDataControlSourceV1, ()> for Session {
    fn event(
        state: &mut Self,
        source: &ZwlrDataControlSourceV1,
        event: zwlr_data_control_source_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_data_control_source_v1::Event::Send { mime_type, fd } => {
                state.send(source.id(), &mime_type, fd)
            }
            zwlr_data_control_source_v1::Event::Cancelled => {
                state.cancelled(source.id());
                source.destroy();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(after: Option<u64>, on_paste: bool) -> ClipboardConfig {
        ClipboardConfig {
            clear_after: after.map(Duration::from_secs),
            clear_on_paste: on_paste,
        }
    }

    #[test]
    fn clears_after_the_timeout_when_nothing_was_pasted() {
        let now = Instant::now();
        assert_eq!(
            clear_deadline(&policy(Some(30), true), now, None),
            Some(now + Duration::from_secs(30))
        );
    }

    #[test]
    fn clears_shortly_after_the_first_paste() {
        let now = Instant::now();
        let pasted = now + Duration::from_secs(3);
        assert_eq!(
            clear_deadline(&policy(Some(30), true), now, Some(pasted)),
            Some(pasted + PASTE_GRACE)
        );
        assert_eq!(
            clear_deadline(&policy(None, true), now, Some(pasted)),
            Some(pasted + PASTE_GRACE)
        );
    }

    #[test]
    fn paste_is_ignored_when_clear_on_paste_is_off() {
        let now = Instant::now();
        let pasted = now + Duration::from_secs(3);
        assert_eq!(
            clear_deadline(&policy(Some(30), false), now, Some(pasted)),
            Some(now + Duration::from_secs(30))
        );
        assert_eq!(
            clear_deadline(&policy(None, false), now, Some(pasted)),
            None
        );
    }

    #[test]
    fn the_timeout_wins_when_it_comes_first() {
        let now = Instant::now();
        let pasted = now + Duration::from_secs(60);
        assert_eq!(
            clear_deadline(&policy(Some(30), true), now, Some(pasted)),
            Some(now + Duration::from_secs(30))
        );
    }

    #[test]
    fn reading_the_password_hint_is_not_a_paste() {
        assert!(!is_text_mime(PASSWORD_HINT));
        assert!(is_text_mime("text/plain;charset=utf-8"));
        assert!(is_text_mime("UTF8_STRING"));
        assert!(!is_text_mime("text/html"));
    }
}

#[cfg(test)]
mod desktop_tests {
    use std::process::Command;

    use super::*;

    fn paste(args: &[&str]) -> Option<String> {
        let output = Command::new("wl-paste").args(args).output().ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    }

    async fn copy_test_secret(policy: ClipboardConfig, secret: &str) -> Wayland {
        let clipboard = Wayland::start(policy).unwrap();
        clipboard
            .copy(Zeroizing::new(secret.to_string()), Content::Secret)
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        clipboard
    }

    #[tokio::test]
    #[ignore = "needs a Wayland session and wl-paste"]
    async fn a_secret_is_offered_with_the_password_hint_and_cleared_after_one_paste() {
        let secret = "krunner-vault-test-secret-paste";
        let policy = ClipboardConfig {
            clear_after: Some(Duration::from_secs(60)),
            clear_on_paste: true,
        };
        let _clipboard = copy_test_secret(policy, secret).await;
        let types = paste(&["--list-types"]).unwrap();
        assert!(types.lines().any(|t| t == PASSWORD_HINT), "{types}");
        assert_eq!(paste(&["--no-newline"]).as_deref(), Some(secret));
        tokio::time::sleep(PASTE_GRACE + Duration::from_millis(700)).await;
        assert_ne!(paste(&["--no-newline"]).as_deref(), Some(secret));
    }

    #[tokio::test]
    #[ignore = "needs a Wayland session and wl-paste"]
    async fn an_unpasted_secret_survives_the_clipboard_manager_and_clears_after_the_timeout() {
        let secret = "krunner-vault-test-secret-timeout";
        let policy = ClipboardConfig {
            clear_after: Some(Duration::from_secs(3)),
            clear_on_paste: true,
        };
        let _clipboard = copy_test_secret(policy, secret).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let types = paste(&["--list-types"]).unwrap();
        assert!(
            types.lines().any(|t| t == PASSWORD_HINT),
            "cleared early: {types}"
        );
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert_ne!(paste(&["--no-newline"]).as_deref(), Some(secret));
    }
}
