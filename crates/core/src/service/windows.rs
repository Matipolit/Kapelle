//! Windows onto this service over its window socket (`crate::local`): the service of `--headless`
//! and its user unit, met by every window started on this computer. Each window is a client of the
//! `Hub` with everything the window of a service of its own may do.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::sync::oneshot;

use super::{Internal, Service};
use crate::access::host::ClientId;
use crate::local::{self, Hello, Message, Welcome};
use crate::protocol::{Command, Event};

/// How long a window has to say hello.
const HELLO_WAIT: Duration = Duration::from_secs(15);

/// What a window's task tells the service.
pub(crate) enum WindowMessage {
    /// A window said hello: what it is answered, and for a window let in, its number and events.
    Hello { hello: Hello, reply: oneshot::Sender<(Welcome, Option<(ClientId, UnboundedReceiver<Event>)>)> },
    Command { client: ClientId, command: Command },
    /// Stop, from a window of any version.
    Stop { restart: bool, when_idle: bool },
    /// The window's connection ended.
    Gone { client: ClientId },
}

type Tell = Arc<dyn Fn(WindowMessage) + Send + Sync>;

impl Service {
    /// Takes windows on `window_socket`, if the service was given one.
    pub(super) fn listen_for_windows(&mut self) {
        let Some(path) = self.window_socket.clone() else { return };
        match bind(&path) {
            Ok(listener) => {
                log::info!("windows open onto this Kapelle at {}", path.display());
                let internal = self.internal.clone();
                let tell: Tell = Arc::new(move |message| {
                    let _ = internal.send(Internal::Window(message));
                });
                let (alive, done) = tokio::sync::mpsc::channel(1);
                self.window_listener = Some((crate::task::spawn(take_windows(listener, tell, alive)), done));
            }
            Err(err) => log::error!("couldn't listen for windows at {}: {err}", path.display()),
        }
    }

    pub(super) fn window_message(&mut self, message: WindowMessage) {
        match message {
            WindowMessage::Hello { hello, reply } => {
                let same = hello.kapelle == env!("CARGO_PKG_VERSION");
                let welcome = Welcome { kapelle: env!("CARGO_PKG_VERSION").into(), windows: self.sink.windows(), working: self.threads_working(), raised: false };
                if !same {
                    log::info!("a window of Kapelle {} asked to open onto this one, {}", hello.kapelle, welcome.kapelle);
                    let _ = reply.send((welcome, None));
                    return;
                }
                // A start of Kapelle only looks: while a window is open, it shows that one.
                if let Some(raise) = hello.raise {
                    let raised = welcome.windows > 0;
                    if raised {
                        self.sink.emit_to(crate::access::host::WINDOW, Event::Raise { activation_token: raise.activation_token });
                    }
                    let _ = reply.send((Welcome { raised, ..welcome }, None));
                    return;
                }
                self.take_session(&hello.env);
                let client = self.access.new_client();
                let (events, receiver) = unbounded_channel();
                if reply.send((welcome, Some((client, receiver)))).is_err() {
                    return;
                }
                self.sink.add_window(client, events);
                log::info!("window {client} opened onto this Kapelle");
                self.greet(client);
            }
            WindowMessage::Command { client, command } => {
                if self.sink.is_window(client) {
                    self.command_from(client, command);
                }
            }
            WindowMessage::Stop { restart, when_idle } => self.stop_service(restart, when_idle),
            WindowMessage::Gone { client } => self.window_gone(client),
        }
    }

    /// As the service ends: no more windows are taken, and those open are told what is left for
    /// them before their connections close.
    pub(super) async fn close_windows(&mut self) {
        let Some((listener, mut done)) = self.window_listener.take() else { return };
        listener.abort();
        let _ = listener.await;
        // Nothing takes windows there now; a restart binds afresh.
        if let Some(path) = &self.window_socket {
            let _ = std::fs::remove_file(path);
        }
        self.sink.remove_windows();
        let _ = tokio::time::timeout(Duration::from_secs(2), done.recv()).await;
    }

    fn window_gone(&mut self, client: ClientId) {
        if !self.sink.is_window(client) {
            return;
        }
        log::info!("window {client} closed");
        self.sink.remove_window(client);
        self.mover_gone(client);
        self.forget_search(client);
        self.close_thread_for(client);
    }

    /// Stops the service, as a window asked: at once, or once no turn runs.
    pub(super) fn stop_service(&mut self, restart: bool, when_idle: bool) {
        if when_idle {
            self.stop_when_idle = Some(restart);
        } else {
            self.stop_now = Some(restart);
        }
    }

    /// Whether the service is to stop now, and if so whether to restart.
    pub(super) fn stop_due(&mut self) -> Option<bool> {
        if let Some(restart) = self.stop_now.take() {
            return Some(restart);
        }
        self.stop_when_idle.filter(|_| self.threads_working() == 0)
    }

    /// The threads stopping would stop, as the last sidebar showed them, a task through its
    /// parent: what a window asks about before stopping, and what stopping once idle waits for.
    /// A thread whose turn ended counts while its subagents or commands run on.
    pub(super) fn threads_working(&self) -> u32 {
        self.working_shown.get()
    }

    /// What a window hands over of its session, for what is started from now on; only the
    /// variables `local::handed_over` names.
    fn take_session(&self, env: &[(String, String)]) {
        for (name, value) in env {
            if !local::handed_over(name) || name.is_empty() || name.contains(['=', '\0']) || value.contains('\0') {
                continue;
            }
            if std::env::var(name).ok().as_deref() != Some(value.as_str()) {
                // SAFETY: on the service's thread. The standard library's own readers and the
                // programs it starts take the environment under its lock; nothing of C on this
                // process's other threads reads these variables.
                unsafe { std::env::set_var(name, value) };
            }
        }
    }
}

/// Listens at `path`: a socket left by a service that ended uncleanly is taken over. Only this
/// user may connect.
fn bind(path: &Path) -> std::io::Result<UnixListener> {
    use std::os::unix::fs::PermissionsExt;
    if let Some(dir) = path.parent() {
        crate::config::ensure_private_dir(dir)?;
    }
    match std::os::unix::net::UnixStream::connect(path) {
        Ok(_) => return Err(std::io::Error::new(std::io::ErrorKind::AddrInUse, "another Kapelle takes windows there")),
        Err(err) if err.kind() == std::io::ErrorKind::ConnectionRefused => std::fs::remove_file(path)?,
        Err(_) => {}
    }
    let listener = std::os::unix::net::UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    UnixListener::from_std(listener)
}

/// `alive` goes with each window's task, so that the service can wait for the last to end.
async fn take_windows(listener: UnixListener, tell: Tell, alive: tokio::sync::mpsc::Sender<()>) {
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                let (tell, alive) = (tell.clone(), alive.clone());
                crate::task::spawn(async move {
                    window(stream, tell).await;
                    drop(alive);
                });
            }
            Err(err) => {
                log::warn!("couldn't take a window's connection: {err}");
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
}

/// One window's connection, from its hello to its end.
async fn window(stream: UnixStream, tell: Tell) {
    let (r, mut w) = stream.into_split();
    let mut messages = local::reader(r);
    let hello = match tokio::time::timeout(HELLO_WAIT, messages.recv()).await {
        Ok(Some(Ok(Message::Hello(hello)))) => hello,
        _ => return log::info!("a window's connection said no hello"),
    };
    let same = hello.kapelle == env!("CARGO_PKG_VERSION");
    let (reply, answer) = oneshot::channel();
    tell(WindowMessage::Hello { hello, reply });
    let Ok((welcome, admitted)) = answer.await else { return };
    // One that only looked is done with the welcome.
    let looked = admitted.is_none() && same;
    if local::write(&mut w, &Message::Welcome(welcome)).await.is_err() || looked {
        if let Some((client, _)) = admitted {
            tell(WindowMessage::Gone { client });
        }
        return;
    }
    let (client, events) = admitted.unzip();
    let ended = serve(&mut messages, &mut w, events, client, &tell).await;
    if let Err(err) = ended {
        log::info!("a window's connection ended: {err}");
    }
    if let Some(client) = client {
        tell(WindowMessage::Gone { client });
    }
}

async fn serve(
    messages: &mut UnboundedReceiver<std::io::Result<Message>>,
    w: &mut tokio::net::unix::OwnedWriteHalf,
    mut events: Option<UnboundedReceiver<Event>>,
    client: Option<ClientId>,
    tell: &Tell,
) -> std::io::Result<()> {
    loop {
        tokio::select! {
            event = async {
                match events.as_mut() {
                    Some(events) => events.recv().await,
                    None => std::future::pending().await,
                }
            } => match event {
                Some(event) => {
                    if let Err(err) = local::write(w, &Message::Event(Box::new(event))).await {
                        // It closed, but what it sent before is still to be read: a command sent
                        // as a window closes is carried out.
                        while let Some(Ok(message)) = messages.recv().await {
                            told(message, client, tell);
                        }
                        return Err(err);
                    }
                }
                // The service let it go: it is stopping.
                None => return Ok(()),
            },
            message = messages.recv() => match message.transpose()? {
                None => return Ok(()),
                Some(message) => told(message, client, tell),
            },
        }
    }
}

/// Tells the service what a window sent.
fn told(message: Message, client: Option<ClientId>, tell: &Tell) {
    match message {
        Message::Command(command) => {
            // A window of another version may only stop the service.
            if let Some(client) = client {
                tell(WindowMessage::Command { client, command: *command });
            }
        }
        Message::Stop { restart, when_idle } => tell(WindowMessage::Stop { restart, when_idle }),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::model::Id;

    /// A window that sends a command and closes at once: the command is carried out, though the
    /// events waiting for the window can't be written to it.
    #[tokio::test]
    async fn a_command_sent_as_a_window_closes_is_carried_out() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        drop(theirs);
        let (_, mut w) = ours.into_split();
        let (events_in, events) = unbounded_channel();
        events_in.send(Event::Raise { activation_token: None }).unwrap();
        // What the window sent is still on its way when the event is written.
        let (messages_in, mut messages) = unbounded_channel();
        let thread = Id::new();
        crate::task::spawn(async move {
            let _ = messages_in.send(Ok(Message::Command(Box::new(Command::OpenThread { thread }))));
        });
        let told = Arc::new(Mutex::new(Vec::new()));
        let tell: Tell = {
            let told = told.clone();
            Arc::new(move |message| {
                if let WindowMessage::Command { command, .. } = message {
                    told.lock().unwrap().push(command);
                }
            })
        };
        let _ = serve(&mut messages, &mut w, Some(events), Some(1), &tell).await;
        assert_eq!(*told.lock().unwrap(), [Command::OpenThread { thread }]);
    }
}
