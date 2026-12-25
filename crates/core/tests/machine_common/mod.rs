//! What the tests of the remote service share: a service in a temp folder, a client that talks
//! frames to its socket directly, and a way to reach it whose connection can be cut on cue.
//!
//! A PC's jobs outlive its service, as they are meant to; in a test, the folder they work in goes
//! when the test ends, and a job waiting for a file there would run for good. So a PC's folder
//! (`pc_dir`, and `Pc`'s) stops the jobs started there when it goes.
#![allow(dead_code)]

use std::future::Future;
use std::io;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kapelle_core::config::{MachineConfig, Paths};
use kapelle_core::model::{Id, Ts};
use kapelle_core::machine::PROTOCOL_VERSION;
use kapelle_core::machine::frame::{read_frame, write_frame};
use kapelle_core::machine::link::{Dial, Streams};
use kapelle_core::machine::server::store::JobStore;
use kapelle_core::machine::server::{ServeError, ServerConfig, serve};
use kapelle_core::machine::wire::{CallId, Decoded, Hello, Outcome, Reply, Request, ToLaptop, ToPc, decode, encode};
use kapelle_core::clock::Clock;
use kapelle_core::service::Dialer;
use tokio::io::{AsyncRead, AsyncWrite, copy_bidirectional, duplex, split};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::{oneshot, watch};
use tokio::task::{JoinHandle, LocalSet};
use tokio::time::{Instant, sleep, timeout};

/// The machine id every test service has.
pub const MACHINE: Id = Id(uuid::Uuid::from_bytes([0x5e; 16]));

/// A temp folder for a PC's service to keep its data in, or for its jobs to run in. When it goes,
/// the jobs its service started go too, and whatever else runs in it: see `stop_jobs`.
pub struct PcDir(tempfile::TempDir);

/// A new `PcDir`.
pub fn pc_dir() -> PcDir {
    PcDir(tempfile::tempdir().unwrap())
}

impl Deref for PcDir {
    type Target = tempfile::TempDir;

    fn deref(&self) -> &tempfile::TempDir {
        &self.0
    }
}

impl Drop for PcDir {
    fn drop(&mut self) {
        stop_jobs(self.0.path());
    }
}

/// Stops the jobs a PC's service with its places in `dir` started, and whatever runs in `dir`
/// (jobs, and what they left behind): SIGTERM to each one's process group, then SIGKILL to what is
/// left after a second. Never this test's own group.
pub fn stop_jobs(dir: &Path) {
    // SAFETY: getpgrp only reads this process's group.
    let own = unsafe { libc::getpgrp() };
    let groups = || {
        let mut groups: Vec<i32> = job_processes(dir).into_iter().filter_map(group_of).filter(|group| *group > 1 && *group != own).collect();
        groups.sort_unstable();
        groups.dedup();
        groups
    };
    let first = groups();
    if first.is_empty() {
        return;
    }
    for group in first {
        // SAFETY: a signal to a test job's own process group.
        unsafe { libc::kill(-group, libc::SIGTERM) };
    }
    let left = gone_within(Duration::from_secs(1), groups);
    for group in left {
        // SAFETY: as above; the group still has a live process, so its id is still its own.
        unsafe { libc::kill(-group, libc::SIGKILL) };
    }
    let left = gone_within(Duration::from_secs(5), groups);
    // A test failing already would abort on a second panic.
    if !left.is_empty() && !std::thread::panicking() {
        panic!("test jobs left running in {}: groups {left:?}", dir.display());
    }
}

/// Waits up to `wait` for `groups` to have none; those it still has.
fn gone_within(wait: Duration, groups: impl Fn() -> Vec<i32>) -> Vec<i32> {
    let deadline = std::time::Instant::now() + wait;
    let mut left = groups();
    while !left.is_empty() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
        left = groups();
    }
    left
}

/// The processes of the jobs the store in `dir` has running, if they are still those, and those
/// working in `dir`.
fn job_processes(dir: &Path) -> Vec<i32> {
    let mut pids = Vec::new();
    for database in [paths_in(dir).remote_database(), dir.join("remote.sqlite")] {
        let Some(store) = database.exists().then(|| JobStore::open(&database).ok()).flatten() else { continue };
        let processes = store.running().into_iter().filter_map(|(_, process)| process);
        pids.extend(processes.filter(|process| stat(process.pid).is_some_and(|stat| stat.start == process.start)).map(|process| process.pid));
    }
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_owned());
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse::<i32>().ok()) else { continue };
        if std::fs::read_link(entry.path().join("cwd")).is_ok_and(|cwd| cwd.starts_with(&dir)) {
            pids.push(pid);
        }
    }
    pids
}

/// What `/proc/<pid>/stat` says of a process.
struct Stat {
    zombie: bool,
    group: i32,
    /// In clock ticks since boot, as the store keeps it.
    start: u64,
}

fn stat(pid: i32) -> Option<Stat> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // Fields from the third on, after the command name in parentheses.
    let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    Some(Stat { zombie: *fields.first()? == "Z", group: fields.get(2)?.parse().ok()?, start: fields.get(19)?.parse().ok()? })
}

/// The process group of a process that is still running: not gone, nor a zombie.
fn group_of(pid: i32) -> Option<i32> {
    stat(pid).filter(|stat| !stat.zombie).map(|stat| stat.group)
}

/// Whether the process is still running: not gone, nor a zombie waiting to be reaped.
pub fn alive(pid: i32) -> bool {
    group_of(pid).is_some()
}

/// A profile's places inside `dir`.
pub fn paths_in(dir: &Path) -> Paths {
    Paths { data_dir: dir.join("data"), config_file: dir.join("config.json"), runtime_dir: dir.join("run") }
}

/// A service's settings with its places inside `dir`, its secrets in `dir/secrets`, and invisible
/// screens made of stand-ins (`stand_in_screens`).
pub fn config_in(dir: &Path) -> ServerConfig {
    let mut config = ServerConfig::new(paths_in(dir), MACHINE);
    config.secrets = Some(dir.join("secrets"));
    stand_in_screens(&mut config, dir);
    config
}

/// A tiny picture: what the stand-in spectacle "takes".
pub fn shot_png() -> Vec<u8> {
    let mut bytes = Vec::new();
    image::DynamicImage::new_rgb8(4, 3).write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
    bytes
}

/// Gives a test PC invisible screens whose sockets and files are in `dir` (`dir/screen-run` for the
/// Wayland sockets, `dir/x11` for the X ones), and whose programs are stand-ins in `dir/screen-bin`:
/// `dbus-run-session` gives a fake bus address; `kwin_wayland` writes its pid to `dir/kwin.pid` and
/// sleeps until stopped; `spectacle` writes its arguments to `dir/spectacle.args` and its
/// environment to `dir/spectacle.env`, and "takes" `shot_png()`. Nothing touches the desktop.
pub fn stand_in_screens(config: &mut ServerConfig, dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let bin = dir.join("screen-bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(dir.join("screen-run")).unwrap();
    std::fs::write(dir.join("shot.png"), shot_png()).unwrap();
    let script = |name: &str, body: String| {
        let path = bin.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.to_string_lossy().into_owned()
    };
    let d = dir.display();
    let dbus = script("dbus-run-session", "shift\nDBUS_SESSION_BUS_ADDRESS=unix:path=/stand-in/bus exec \"$@\"\n".into());
    let kwin = script("kwin_wayland", format!("echo $$ > {d}/kwin.pid\nexec sleep 600\n"));
    config.spectacle = script("spectacle", format!("env > {d}/spectacle.env\necho \"$@\" > {d}/spectacle.args\nfor last; do :; done\ncp {d}/shot.png \"$last\"\n"));
    config.screen_support = kapelle_core::machine::server::screen::Support { kwin: true, dbus_run_session: true, xwayland: true, spectacle: true, runtime_dir: true };
    config.screens = Some(kapelle_core::machine::server::screen::ScreenConfig {
        runtime_dir: dir.join("screen-run"),
        files: dir.join("screen-files"),
        x11_dir: Some(dir.join("x11")),
        lock_dir: dir.to_path_buf(),
        kwin,
        dbus_run_session: dbus,
        width: 1920,
        height: 1080,
    });
}

/// Runs `body` on a `LocalSet` of its own, as the service on a machine needs.
pub async fn local<F: Future>(body: F) -> F::Output {
    LocalSet::new().run_until(body).await
}

/// A job of `command` in `dir`, as `Request::RunJob` asks for one.
pub fn run_job(dir: &Path, command: &str, foreground: bool) -> Request {
    Request::RunJob { dir: dir.to_str().unwrap().to_owned(), command: command.to_owned(), label: "test".into(), thread: None, foreground }
}

/// Runs `serve` on the current `LocalSet`.
pub fn spawn_service(config: ServerConfig) -> JoinHandle<Result<(), ServeError>> {
    tokio::task::spawn_local(serve(config))
}

/// A service in `dir`, on the current `LocalSet`. Aborting the handle is the service dying at once.
pub fn start_service(dir: &Path) -> (Paths, JoinHandle<()>) {
    let config = config_in(dir);
    let paths = config.paths.clone();
    let handle = tokio::task::spawn_local(async move {
        if let Err(err) = serve(config).await {
            panic!("the service stopped: {err}");
        }
    });
    (paths, handle)
}

/// A clock the test moves.
pub struct TestClock(pub AtomicI64);

impl TestClock {
    pub fn at(now: Ts) -> Arc<TestClock> {
        Arc::new(TestClock(AtomicI64::new(now)))
    }

    pub fn set(&self, now: Ts) {
        self.0.store(now, Ordering::SeqCst);
    }

    pub fn advance(&self, by: Ts) {
        self.0.fetch_add(by, Ordering::SeqCst);
    }
}

impl Clock for TestClock {
    fn now(&self) -> Ts {
        self.0.load(Ordering::SeqCst)
    }
}

/// Waits up to 5 s for a stopped service's lock to be free. A child another test has just forked
/// holds a copy of every descriptor until it execs, the lock's among them, so a service started at
/// once after another was aborted can find the profile still taken.
pub async fn lock_released(paths: &Paths) {
    use std::os::fd::AsRawFd;
    let started = Instant::now();
    loop {
        let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(paths.remote_lock()).expect("the lock file opens");
        // SAFETY: flock on a descriptor this function owns; closing it lets go of the lock.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return;
        }
        assert!(started.elapsed() < Duration::from_secs(5), "the stopped service's lock is still held");
        drop(file);
        sleep(Duration::from_millis(10)).await;
    }
}

/// A new call id that every test can tell apart.
pub fn call_id() -> CallId {
    Id::new()
}

/// The laptop's end of a connection, reading.
pub struct FramedRead(OwnedReadHalf);

/// The laptop's end of a connection, writing.
pub struct FramedWrite(OwnedWriteHalf);

impl FramedRead {
    /// The next frame's body; `None` once the stream has ended.
    pub async fn frame(&mut self) -> Option<Vec<u8>> {
        read_frame(&mut self.0).await.ok().flatten()
    }

    pub async fn recv_hello(&mut self) -> Hello {
        let body = timeout(Duration::from_secs(5), self.frame()).await.expect("a hello in time").expect("a hello before the end");
        match decode::<Hello>(&body).expect("a hello that decodes") {
            Decoded::Message(hello) => hello,
            Decoded::Skipped => panic!("a hello this build doesn't know"),
        }
    }

    /// The next message; `None` once the stream has ended.
    pub async fn recv(&mut self) -> Option<ToLaptop> {
        loop {
            let body = self.frame().await?;
            match decode::<ToLaptop>(&body).expect("a message that decodes") {
                Decoded::Message(msg) => return Some(msg),
                Decoded::Skipped => continue,
            }
        }
    }

    /// The next message within 10 s.
    pub async fn next(&mut self) -> Option<ToLaptop> {
        timeout(Duration::from_secs(10), self.recv()).await.expect("a message in time")
    }

    /// The laptop's next message within 5 s, for a test playing the PC; `None` once the stream has ended.
    pub async fn laptop_says(&mut self) -> Option<ToPc> {
        let body = timeout(Duration::from_secs(5), self.frame()).await.expect("a message in time")?;
        match decode::<ToPc>(&body).expect("a message that decodes") {
            Decoded::Message(msg) => Some(msg),
            Decoded::Skipped => panic!("a message this build doesn't know"),
        }
    }

    /// The next result, skipping job output and ends.
    pub async fn result(&mut self) -> (CallId, Outcome) {
        loop {
            match self.next().await.expect("a result before the end") {
                ToLaptop::Result { call, outcome } => return (call, outcome),
                _ => continue,
            }
        }
    }

    /// Whether the stream ends within `within`.
    pub async fn ends_within(&mut self, within: Duration) -> bool {
        timeout(within, async {
            while self.frame().await.is_some() {}
        })
        .await
        .is_ok()
    }
}

impl FramedWrite {
    pub async fn send_hello(&mut self, hello: &Hello) {
        write_frame(&mut self.0, &encode(hello)).await.expect("the hello is sent");
    }

    pub async fn send(&mut self, msg: &ToPc) {
        write_frame(&mut self.0, &encode(msg)).await.expect("the message is sent");
    }

    /// Sends a message to the laptop, for a test playing the PC.
    pub async fn reply(&mut self, msg: &ToLaptop) {
        write_frame(&mut self.0, &encode(msg)).await.expect("the message is sent");
    }

    /// Sends raw bytes as a frame.
    pub async fn send_frame(&mut self, body: &[u8]) {
        write_frame(&mut self.0, body).await.expect("the frame is sent");
    }
}

/// Both ends of a socket, framed.
pub fn framed(stream: UnixStream) -> (FramedRead, FramedWrite) {
    let (read, write) = stream.into_split();
    (FramedRead(read), FramedWrite(write))
}

/// A connection to the socket, waiting up to 5 s for it to listen.
async fn connect_to(socket: &Path) -> io::Result<UnixStream> {
    let started = Instant::now();
    loop {
        match UnixStream::connect(socket).await {
            Ok(stream) => return Ok(stream),
            Err(err) if started.elapsed() >= Duration::from_secs(5) => return Err(err),
            Err(_) => sleep(Duration::from_millis(10)).await,
        }
    }
}

/// A connection to the service's socket, waiting up to 5 s for it to listen. Nothing is sent.
pub async fn connect(paths: &Paths) -> (FramedRead, FramedWrite) {
    let stream = connect_to(&paths.remote_socket()).await.unwrap_or_else(|err| panic!("the service never listened: {err}"));
    framed(stream)
}

/// Reaches a service's socket, and severs the connection on cue the way a network does: the
/// laptop's end sees it end at once, while the PC's end stays open and unaware until the laptop's
/// next hello replaces it.
pub struct Cut {
    socket: PathBuf,
    /// Cuts the current connection.
    current: Mutex<Option<oneshot::Sender<()>>>,
    /// The PC's ends of the connections cut, kept open.
    lingering: Arc<Mutex<Vec<UnixStream>>>,
    dials: AtomicUsize,
    /// The connections the PC still has open, not cut.
    open: Arc<AtomicUsize>,
}

impl Cut {
    pub fn new(paths: &Paths) -> Arc<Cut> {
        let open = Arc::new(AtomicUsize::new(0));
        Arc::new(Cut { socket: paths.remote_socket(), current: Mutex::new(None), lingering: Arc::default(), dials: AtomicUsize::new(0), open })
    }

    /// Severs the current connection.
    pub fn cut(&self) {
        if let Some(cut) = self.current.lock().unwrap().take() {
            let _ = cut.send(());
        }
    }

    /// How many times the link has dialed.
    pub fn dials(&self) -> usize {
        self.dials.load(Ordering::SeqCst)
    }

    /// How many of its connections the PC has open: one ends there once the laptop let go of it
    /// and the PC closed it too. Those cut aren't counted.
    pub fn open(&self) -> usize {
        self.open.load(Ordering::SeqCst)
    }
}

impl Dial for Cut {
    fn dial(&self) -> Pin<Box<dyn Future<Output = io::Result<Streams>> + Send>> {
        self.dials.fetch_add(1, Ordering::SeqCst);
        let (cut, on_cut) = oneshot::channel();
        *self.current.lock().unwrap() = Some(cut);
        let socket = self.socket.clone();
        let lingering = self.lingering.clone();
        let open = self.open.clone();
        Box::pin(async move {
            let mut stream = connect_to(&socket).await?;
            let (laptop, mut far) = duplex(64 * 1024);
            open.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                tokio::select! {
                    _ = copy_bidirectional(&mut far, &mut stream) => {}
                    Ok(()) = on_cut => lingering.lock().unwrap().push(stream),
                }
                open.fetch_sub(1, Ordering::SeqCst);
            });
            let (read, write) = split(laptop);
            Ok((Box::new(read) as Box<dyn AsyncRead + Unpin + Send>, Box::new(write) as Box<dyn AsyncWrite + Unpin + Send>))
        })
    }
}

/// A connection that said hello as `laptop`, and the service's hello.
pub async fn hello(paths: &Paths, laptop: Id) -> (Hello, FramedRead, FramedWrite) {
    let (mut r, mut w) = connect(paths).await;
    w.send_hello(&Hello { machine: laptop, kapelle: "0.1.0".into(), protocol: PROTOCOL_VERSION }).await;
    let theirs = r.recv_hello().await;
    assert_eq!(theirs.protocol, PROTOCOL_VERSION);
    (theirs, r, w)
}

/// A connection that said hello as `laptop`.
pub async fn raw_client(paths: &Paths, laptop: Id) -> (FramedRead, FramedWrite) {
    let (_, r, w) = hello(paths, laptop).await;
    (r, w)
}

/// The process of the one job the service's store has running, waiting up to 5 s for it.
pub async fn running_pid(paths: &Paths) -> i32 {
    let started = Instant::now();
    loop {
        let store = JobStore::open(&paths.remote_database()).expect("the service's store opens");
        if let Some((_, Some(process))) = store.running().into_iter().next() {
            return process.pid;
        }
        assert!(started.elapsed() < Duration::from_secs(5), "no job started");
        drop(store);
        sleep(Duration::from_millis(10)).await;
    }
}

/// Kills a job's whole group.
pub fn kill_group(pgid: i32) {
    assert!(pgid > 1);
    // SAFETY: a signal to a test job's own process group.
    unsafe {
        libc::kill(-pgid, libc::SIGKILL);
    }
}

/// A PC's service on a thread of its own, in a folder of its own, until dropped: the laptop's
/// service tests reach it in-process.
pub struct Pc {
    /// Dropped after the service has stopped: its jobs are stopped then.
    pub dir: PcDir,
    pub paths: Paths,
    /// Its home folder, empty at first, by its real path: what `""` and `~` list there.
    pub home: PathBuf,
    /// Where it writes the secrets it is given.
    pub secrets: PathBuf,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Pc {
    /// A PC whose machine id is `machine`.
    pub fn start(machine: Id) -> Pc {
        let dir = pc_dir();
        let home = dir.path().join("home");
        std::fs::create_dir(&home).unwrap();
        let home = std::fs::canonicalize(home).unwrap();
        let mut config = ServerConfig::new(paths_in(dir.path()), machine);
        stand_in_screens(&mut config, dir.path());
        config.home = Some(home.clone());
        let secrets = dir.path().join("secrets");
        config.secrets = Some(secrets.clone());
        let paths = config.paths.clone();
        let (stop, stopped) = oneshot::channel::<()>();
        let thread = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            LocalSet::new().block_on(&runtime, async move {
                let service = spawn_service(config);
                let _ = stopped.await;
                service.abort();
            });
        });
        Pc { dir, paths, home, secrets, stop: Some(stop), thread: Some(thread) }
    }

    /// A folder on the PC, made, by its real path.
    pub fn folder(&self, name: &str) -> PathBuf {
        let folder = self.dir.path().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::canonicalize(folder).unwrap()
    }

    /// Reaches this PC as the machine whose ssh destination is `pc`.
    pub fn dialer(&self) -> Dialer {
        let cut = Cut::new(&self.paths);
        Arc::new(move |machine: &MachineConfig, _ssh_command: &str| {
            if machine.ssh != "pc" {
                return Err(format!("no way to {}", machine.ssh));
            }
            Ok(cut.clone() as Arc<dyn Dial>)
        })
    }
}

impl Drop for Pc {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Reaches the PC as the machine whose ssh destination is `pc`, but only while open: a dial made
/// while closed waits until it opens.
pub struct Gate {
    pub cut: Arc<Cut>,
    open: watch::Sender<bool>,
}

impl Gate {
    pub fn new(pc: &Pc) -> Arc<Gate> {
        Arc::new(Gate { cut: Cut::new(&pc.paths), open: watch::Sender::new(true) })
    }

    pub fn open(&self) {
        self.open.send_replace(true);
    }

    pub fn close(&self) {
        self.open.send_replace(false);
    }

    pub fn dialer(self: &Arc<Gate>) -> Dialer {
        let gate = self.clone();
        Arc::new(move |machine: &MachineConfig, _ssh_command: &str| {
            if machine.ssh != "pc" {
                return Err(format!("no way to {}", machine.ssh));
            }
            Ok(gate.clone() as Arc<dyn Dial>)
        })
    }
}

impl Dial for Gate {
    fn dial(&self) -> Pin<Box<dyn Future<Output = io::Result<Streams>> + Send>> {
        let mut open = self.open.subscribe();
        let cut = self.cut.clone();
        Box::pin(async move {
            let _ = open.wait_for(|open| *open).await;
            cut.dial().await
        })
    }
}

/// Reaches the PC as the machine whose ssh destination is `pc`, until `to` sends it to another PC:
/// the machine answering as another computer than before.
pub struct Swap(Mutex<Arc<Cut>>);

impl Swap {
    pub fn new(pc: &Pc) -> Arc<Swap> {
        Arc::new(Swap(Mutex::new(Cut::new(&pc.paths))))
    }

    /// Cuts the connection there is, and dials `pc` from then on.
    pub fn to(&self, pc: &Pc) {
        let before = std::mem::replace(&mut *self.0.lock().unwrap(), Cut::new(&pc.paths));
        before.cut();
    }

    pub fn dialer(self: &Arc<Swap>) -> Dialer {
        let swap = self.clone();
        Arc::new(move |machine: &MachineConfig, _ssh_command: &str| {
            if machine.ssh != "pc" {
                return Err(format!("no way to {}", machine.ssh));
            }
            Ok(swap.clone() as Arc<dyn Dial>)
        })
    }
}

impl Dial for Swap {
    fn dial(&self) -> Pin<Box<dyn Future<Output = io::Result<Streams>> + Send>> {
        let cut = self.0.lock().unwrap().clone();
        cut.dial()
    }
}

/// Reaches the PC as the machine whose ssh destination is `pc`, as a PC whose Kapelle is older than
/// `ReadFile`: such a call reaches it as a request it doesn't know.
pub struct BeforeReadFile {
    socket: PathBuf,
}

impl BeforeReadFile {
    pub fn new(pc: &Pc) -> Arc<BeforeReadFile> {
        Arc::new(BeforeReadFile { socket: pc.paths.remote_socket() })
    }

    pub fn dialer(self: &Arc<BeforeReadFile>) -> Dialer {
        let older = self.clone();
        Arc::new(move |machine: &MachineConfig, _ssh_command: &str| {
            if machine.ssh != "pc" {
                return Err(format!("no way to {}", machine.ssh));
            }
            Ok(older.clone() as Arc<dyn Dial>)
        })
    }
}

/// The frame `body` from the laptop, with a `ReadFile` call in it made a call of request 99.
fn before_read_file(body: Vec<u8>) -> Vec<u8> {
    match decode::<ToPc>(&body) {
        Ok(Decoded::Message(ToPc::Call { call, request: Request::ReadFile { .. } })) => unknown_call(call),
        _ => body,
    }
}

impl Dial for BeforeReadFile {
    fn dial(&self) -> Pin<Box<dyn Future<Output = io::Result<Streams>> + Send>> {
        let socket = self.socket.clone();
        Box::pin(async move {
            let stream = connect_to(&socket).await?;
            let (laptop, far) = duplex(64 * 1024);
            let (mut from_pc, mut to_pc) = stream.into_split();
            let (mut from_laptop, mut to_laptop) = split(far);
            tokio::spawn(async move {
                let _ = tokio::io::copy(&mut from_pc, &mut to_laptop).await;
            });
            tokio::spawn(async move {
                // The hello first, as it is.
                let mut hello = true;
                while let Ok(Some(body)) = read_frame(&mut from_laptop).await {
                    let body = if hello { body } else { before_read_file(body) };
                    hello = false;
                    if write_frame(&mut to_pc, &body).await.is_err() {
                        return;
                    }
                }
            });
            let (read, write) = split(laptop);
            Ok((Box::new(read) as Box<dyn AsyncRead + Unpin + Send>, Box::new(write) as Box<dyn AsyncWrite + Unpin + Send>))
        })
    }
}

/// Reaches the PC as the machine whose ssh destination is `pc`, as a PC whose Kapelle is older than
/// secrets: a `PutSecret` reaches it as a request it doesn't know, which it answers so; or, if
/// `silent`, as one it skips without a word, as a Kapelle older still did. `files` does the same to
/// `PutFile`, for a Kapelle older than attached files.
pub struct BeforeSecrets {
    socket: PathBuf,
    silent: bool,
    which: fn(&Request) -> bool,
}

impl BeforeSecrets {
    pub fn new(pc: &Pc, silent: bool) -> Arc<BeforeSecrets> {
        Arc::new(BeforeSecrets { socket: pc.paths.remote_socket(), silent, which: |request| matches!(request, Request::PutSecret { .. }) })
    }

    pub fn files(pc: &Pc, silent: bool) -> Arc<BeforeSecrets> {
        Arc::new(BeforeSecrets { socket: pc.paths.remote_socket(), silent, which: |request| matches!(request, Request::PutFile { .. }) })
    }

    /// One that takes attached files, and doesn't know how to delete them.
    pub fn dropping_files(pc: &Pc) -> Arc<BeforeSecrets> {
        Arc::new(BeforeSecrets { socket: pc.paths.remote_socket(), silent: false, which: |request| matches!(request, Request::DropFiles { .. }) })
    }

    pub fn dialer(self: &Arc<BeforeSecrets>) -> Dialer {
        let older = self.clone();
        Arc::new(move |machine: &MachineConfig, _ssh_command: &str| {
            if machine.ssh != "pc" {
                return Err(format!("no way to {}", machine.ssh));
            }
            Ok(older.clone() as Arc<dyn Dial>)
        })
    }
}

impl Dial for BeforeSecrets {
    fn dial(&self) -> Pin<Box<dyn Future<Output = io::Result<Streams>> + Send>> {
        let (socket, silent, which) = (self.socket.clone(), self.silent, self.which);
        Box::pin(async move {
            let stream = connect_to(&socket).await?;
            let (laptop, far) = duplex(64 * 1024);
            let (mut from_pc, mut to_pc) = stream.into_split();
            let (mut from_laptop, mut to_laptop) = split(far);
            tokio::spawn(async move {
                let _ = tokio::io::copy(&mut from_pc, &mut to_laptop).await;
            });
            tokio::spawn(async move {
                // The hello first, as it is.
                let mut hello = true;
                while let Ok(Some(body)) = read_frame(&mut from_laptop).await {
                    let body = match decode::<ToPc>(&body) {
                        Ok(Decoded::Message(ToPc::Call { request, .. })) if which(&request) && silent && !hello => continue,
                        Ok(Decoded::Message(ToPc::Call { call, request })) if which(&request) && !hello => unknown_call(call),
                        _ => body,
                    };
                    hello = false;
                    if write_frame(&mut to_pc, &body).await.is_err() {
                        return;
                    }
                }
            });
            let (read, write) = split(laptop);
            Ok((Box::new(read) as Box<dyn AsyncRead + Unpin + Send>, Box::new(write) as Box<dyn AsyncWrite + Unpin + Send>))
        })
    }
}

/// `ToPc::Call { call, request: <a variant numbered 99, with no fields> }`.
fn unknown_call(call: CallId) -> Vec<u8> {
    let mut unknown = vec![0x82, 0x00, 0x82, 0x50];
    unknown.extend_from_slice(call.0.as_bytes());
    unknown.extend_from_slice(&[0x82, 0x18, 99, 0x80]);
    unknown
}

/// Reaches the PC through `inner` as the machine whose ssh destination is `pc`, but while down a
/// dial fails at once, as ssh does when the PC can't be reached.
pub struct Flaky {
    inner: Arc<dyn Dial>,
    down: AtomicBool,
}

/// What a dial says while `Flaky` is down.
pub const UNREACHABLE: &str = "ssh: connect to host pc port 22: No route to host";

impl Flaky {
    pub fn new(inner: Arc<dyn Dial>) -> Arc<Flaky> {
        Arc::new(Flaky { inner, down: AtomicBool::new(false) })
    }

    pub fn set_down(&self, down: bool) {
        self.down.store(down, Ordering::SeqCst);
    }

    pub fn dialer(self: &Arc<Flaky>) -> Dialer {
        let flaky = self.clone();
        Arc::new(move |machine: &MachineConfig, _ssh_command: &str| {
            if machine.ssh != "pc" {
                return Err(format!("no way to {}", machine.ssh));
            }
            Ok(flaky.clone() as Arc<dyn Dial>)
        })
    }
}

impl Dial for Flaky {
    fn dial(&self) -> Pin<Box<dyn Future<Output = io::Result<Streams>> + Send>> {
        if self.down.load(Ordering::SeqCst) {
            return Box::pin(async { Err(io::Error::other(UNREACHABLE)) });
        }
        self.inner.dial()
    }
}

/// Reaches the PC through `inner`, as a PC older than the size of a job's output answers: its
/// answers to `ReadOutput` don't say it.
pub struct Older {
    inner: Arc<dyn Dial>,
}

impl Older {
    pub fn new(inner: Arc<dyn Dial>) -> Arc<Older> {
        Arc::new(Older { inner })
    }

    pub fn dialer(self: &Arc<Older>) -> Dialer {
        let older = self.clone();
        Arc::new(move |machine: &MachineConfig, _ssh_command: &str| {
            if machine.ssh != "pc" {
                return Err(format!("no way to {}", machine.ssh));
            }
            Ok(older.clone() as Arc<dyn Dial>)
        })
    }
}

impl Dial for Older {
    fn dial(&self) -> Pin<Box<dyn Future<Output = io::Result<Streams>> + Send>> {
        let dialing = self.inner.dial();
        Box::pin(async move {
            let (mut from_pc, mut to_pc) = dialing.await?;
            let (laptop, far) = duplex(64 * 1024);
            let (mut far_read, mut far_write) = split(far);
            tokio::spawn(async move {
                let _ = tokio::io::copy(&mut far_read, &mut to_pc).await;
            });
            tokio::spawn(async move {
                while let Ok(Some(body)) = read_frame(&mut from_pc).await {
                    // With no size, it is written as the older PC writes it.
                    let body = match decode::<ToLaptop>(&body) {
                        Ok(Decoded::Message(ToLaptop::Result { call, outcome: Outcome::Done(Reply::Output { from, bytes, ended, .. }) })) => {
                            encode(&ToLaptop::Result { call, outcome: Outcome::Done(Reply::Output { from, bytes, ended, size: None }) })
                        }
                        _ => body,
                    };
                    if write_frame(&mut far_write, &body).await.is_err() {
                        return;
                    }
                }
                // The PC's end is gone: so is the laptop's, as through a real connection.
                let _ = tokio::io::AsyncWriteExt::shutdown(&mut far_write).await;
            });
            let (read, write) = split(laptop);
            Ok((Box::new(read) as Box<dyn AsyncRead + Unpin + Send>, Box::new(write) as Box<dyn AsyncWrite + Unpin + Send>))
        })
    }
}

/// Reaches the PC through `inner` as the machine whose ssh destination is `pc`, as a PC whose
/// Kapelle speaks another protocol: its hello says the next one.
pub struct Newer {
    inner: Arc<dyn Dial>,
}

impl Newer {
    pub fn new(inner: Arc<dyn Dial>) -> Arc<Newer> {
        Arc::new(Newer { inner })
    }

    pub fn dialer(self: &Arc<Newer>) -> Dialer {
        let newer = self.clone();
        Arc::new(move |machine: &MachineConfig, _ssh_command: &str| {
            if machine.ssh != "pc" {
                return Err(format!("no way to {}", machine.ssh));
            }
            Ok(newer.clone() as Arc<dyn Dial>)
        })
    }
}

impl Dial for Newer {
    fn dial(&self) -> Pin<Box<dyn Future<Output = io::Result<Streams>> + Send>> {
        let dialing = self.inner.dial();
        Box::pin(async move {
            let (mut from_pc, mut to_pc) = dialing.await?;
            let (laptop, far) = duplex(64 * 1024);
            let (mut far_read, mut far_write) = split(far);
            tokio::spawn(async move {
                let _ = tokio::io::copy(&mut far_read, &mut to_pc).await;
            });
            tokio::spawn(async move {
                let mut hello = true;
                while let Ok(Some(body)) = read_frame(&mut from_pc).await {
                    let body = match decode::<Hello>(&body) {
                        Ok(Decoded::Message(theirs)) if hello => encode(&Hello { protocol: PROTOCOL_VERSION + 1, ..theirs }),
                        _ => body,
                    };
                    hello = false;
                    if write_frame(&mut far_write, &body).await.is_err() {
                        return;
                    }
                }
                let _ = tokio::io::AsyncWriteExt::shutdown(&mut far_write).await;
            });
            let (read, write) = split(laptop);
            Ok((Box::new(read) as Box<dyn AsyncRead + Unpin + Send>, Box::new(write) as Box<dyn AsyncWrite + Unpin + Send>))
        })
    }
}
