//! What the tests of the remote service share: a service in a temp folder, a client that talks
//! frames to its socket directly, and a way to reach it whose connection can be cut on cue.
#![allow(dead_code)]

use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kapelle_core::config::{MachineConfig, Paths};
use kapelle_core::model::{Id, Ts};
use kapelle_core::remote::PROTOCOL_VERSION;
use kapelle_core::remote::frame::{read_frame, write_frame};
use kapelle_core::remote::link::{Dial, Streams};
use kapelle_core::remote::server::store::JobStore;
use kapelle_core::remote::server::{ServeError, ServerConfig, serve};
use kapelle_core::remote::wire::{CallId, Decoded, Hello, Outcome, ToLaptop, ToPc, decode, encode};
use kapelle_core::service::{Clock, Dialer};
use tokio::io::{AsyncRead, AsyncWrite, copy_bidirectional, duplex, split};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::{oneshot, watch};
use tokio::task::{JoinHandle, LocalSet};
use tokio::time::{Instant, sleep, timeout};

/// The machine id every test service has.
pub const MACHINE: Id = Id(uuid::Uuid::from_bytes([0x5e; 16]));

/// A profile's places inside `dir`.
pub fn paths_in(dir: &Path) -> Paths {
    Paths { data_dir: dir.join("data"), config_file: dir.join("config.json"), runtime_dir: dir.join("run") }
}

/// A service's settings with its places inside `dir`.
pub fn config_in(dir: &Path) -> ServerConfig {
    ServerConfig::new(paths_in(dir), MACHINE)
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
}

impl Cut {
    pub fn new(paths: &Paths) -> Arc<Cut> {
        Arc::new(Cut { socket: paths.remote_socket(), current: Mutex::new(None), lingering: Arc::default(), dials: AtomicUsize::new(0) })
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
}

impl Dial for Cut {
    fn dial(&self) -> Pin<Box<dyn Future<Output = io::Result<Streams>> + Send>> {
        self.dials.fetch_add(1, Ordering::SeqCst);
        let (cut, on_cut) = oneshot::channel();
        *self.current.lock().unwrap() = Some(cut);
        let socket = self.socket.clone();
        let lingering = self.lingering.clone();
        Box::pin(async move {
            let mut stream = connect_to(&socket).await?;
            let (laptop, mut far) = duplex(64 * 1024);
            tokio::spawn(async move {
                tokio::select! {
                    _ = copy_bidirectional(&mut far, &mut stream) => {}
                    Ok(()) = on_cut => lingering.lock().unwrap().push(stream),
                }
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
    pub dir: tempfile::TempDir,
    pub paths: Paths,
    /// Its home folder, empty at first, by its real path: what `""` and `~` list there.
    pub home: PathBuf,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Pc {
    /// A PC whose machine id is `machine`.
    pub fn start(machine: Id) -> Pc {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir(&home).unwrap();
        let home = std::fs::canonicalize(home).unwrap();
        let mut config = ServerConfig::new(paths_in(dir.path()), machine);
        config.home = Some(home.clone());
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
        Pc { dir, paths, home, stop: Some(stop), thread: Some(thread) }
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
