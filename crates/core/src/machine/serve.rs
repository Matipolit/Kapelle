//! What `kapelle --serve` runs when ssh starts it: it connects to the service's socket, starting the
//! service first if it isn't running, and copies bytes both ways until either side ends. It reads
//! nothing it copies, so a newer relay works with an older running service.

use std::io;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, copy};
use tokio::net::UnixStream;
use tokio::time::{Instant, sleep};
use uuid::Uuid;

use crate::config::Paths;

/// How often the connection is tried again once the service has been asked to start.
const RETRY_EVERY: Duration = Duration::from_millis(50);
/// How long the service gets to start listening.
const START_WAIT: Duration = Duration::from_secs(5);

/// Something that starts the service on this machine.
pub trait Starter: Send + Sync {
    /// Asks for the service to start; it needn't be listening when this returns.
    fn start(&self) -> io::Result<()>;
}

/// Starts the service so that it outlives the ssh session: as a transient systemd user unit, or
/// failing that, as a process of its own.
pub struct SystemdStarter {
    pub exe: PathBuf,
    pub profile: String,
}

impl SystemdStarter {
    /// The programs to try in turn, each with its arguments, until one succeeds.
    ///
    /// `KillMode=process` stops only the service with its unit, so its jobs outlive it and the next
    /// service adopts them. A unit left loaded by such a job would refuse its name again, so each
    /// start has a unit of its own, with a random name (a pid comes back, and a job's unit outlives
    /// the relay that named it); the service's lock keeps it to one per profile.
    pub fn commands(&self) -> Vec<(String, Vec<String>)> {
        let exe = self.exe.to_string_lossy().into_owned();
        let service = vec!["--remote-service".to_owned(), "--profile".to_owned(), self.profile.clone()];
        let unit = format!("--unit=kapelle-remote-{}-{}", self.profile, Uuid::new_v4().simple());
        let mut systemd = vec!["--user".to_owned(), unit, "-p".to_owned(), "KillMode=process".to_owned(), "--collect".to_owned(), "--quiet".to_owned(), exe.clone()];
        systemd.extend(service.iter().cloned());
        let mut setsid = vec!["-f".to_owned(), exe];
        setsid.extend(service);
        vec![("systemd-run".to_owned(), systemd), ("setsid".to_owned(), setsid)]
    }
}

impl Starter for SystemdStarter {
    fn start(&self) -> io::Result<()> {
        let mut last = io::Error::other("no way to start the service");
        for (program, args) in self.commands() {
            // The standard streams must not be ssh's, or the ssh command never returns.
            let status = Command::new(&program).args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
            match status {
                Ok(status) if status.success() => return Ok(()),
                Ok(status) => last = io::Error::other(format!("{program} failed: {status}")),
                Err(err) => last = io::Error::new(err.kind(), format!("{program} couldn't run: {err}")),
            }
        }
        Err(last)
    }
}

/// Starts the service by running a function, for tests.
pub struct DirectStarter(pub Box<dyn Fn() -> io::Result<()> + Send + Sync>);

impl Starter for DirectStarter {
    fn start(&self) -> io::Result<()> {
        (self.0)()
    }
}

/// Connects to the service, starting it if the first try fails. The relay has nothing else to do
/// meanwhile, so the start runs on its own thread.
async fn connect(paths: &Paths, starter: &dyn Starter) -> io::Result<UnixStream> {
    connect_or_start(&paths.remote_socket(), Some(async { starter.start() })).await
}

/// Connects to the service listening at `socket`, starting it with `starter` if the first try
/// fails; with none, the first try is all. The start (systemd-run waits for its unit) runs on one
/// of tokio's blocking threads, not on the caller's, which serves other connections.
pub async fn connect_to(socket: &std::path::Path, starter: Option<Arc<dyn Starter>>) -> io::Result<UnixStream> {
    let start = starter.map(|starter| async move { tokio::task::spawn_blocking(move || starter.start()).await.map_err(io::Error::other)? });
    connect_or_start(socket, start).await
}

/// Reaches this computer's own machine service: what a project here with a screen runs through.
pub struct LocalDial {
    pub socket: PathBuf,
    /// Starts it when it isn't running; `None`: it must be.
    pub starter: Option<Arc<dyn Starter>>,
}

impl super::link::Dial for LocalDial {
    fn dial(&self) -> std::pin::Pin<Box<dyn Future<Output = io::Result<super::link::Streams>> + Send>> {
        let (socket, starter) = (self.socket.clone(), self.starter.clone());
        Box::pin(async move {
            let (r, w) = connect_to(&socket, starter).await?.into_split();
            Ok((Box::new(r) as Box<dyn AsyncRead + Unpin + Send>, Box::new(w) as Box<dyn AsyncWrite + Unpin + Send>))
        })
    }
}

async fn connect_or_start(socket: &std::path::Path, start: Option<impl Future<Output = io::Result<()>>>) -> io::Result<UnixStream> {
    let first = UnixStream::connect(socket).await;
    let Some(start) = start else {
        return first.map_err(|err| io::Error::new(err.kind(), format!("The Kapelle service isn't running: {err}")));
    };
    if let Ok(stream) = first {
        return Ok(stream);
    }
    start.await?;
    let started = Instant::now();
    loop {
        match UnixStream::connect(socket).await {
            Ok(stream) => return Ok(stream),
            Err(err) if started.elapsed() >= START_WAIT => {
                return Err(io::Error::new(err.kind(), format!("The Kapelle service didn't start listening within {} seconds: {err}", START_WAIT.as_secs())));
            }
            Err(_) => sleep(RETRY_EVERY).await,
        }
    }
}

/// Passes bytes between `input`/`output` and the service until either side ends. The service keeps
/// running when this returns.
pub async fn relay<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(paths: &Paths, starter: &dyn Starter, mut input: R, mut output: W) -> io::Result<()> {
    let stream = connect(paths, starter).await?;
    let (mut from_service, mut to_service) = stream.into_split();
    tokio::select! {
        done = copy(&mut input, &mut to_service) => done.map(drop),
        done = copy(&mut from_service, &mut output) => done.map(drop),
    }
}
