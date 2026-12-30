//! The other computers whose projects the window shows: what each last said, and whose each
//! thread and project is.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::access::{self, Identity};
use crate::config::RemoteHost;
use crate::model::{Id, Project, ProviderInfo};
use crate::profiles::{Profile, resolve};
use crate::protocol::{Command, Event, MachineView, SettingsView, ThreadView, UsageView};
use crate::service::{EventSink, Handle};

/// Whose something is: this window's own Kapelle's, or a paired computer's, by its key.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Origin {
    Here,
    Computer(String),
}

/// A project of a paired computer that this window shows, kept in `UiState::shown`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShownProject {
    /// The computer's key.
    pub computer: String,
    pub project: Id,
    /// This window's profile it is listed in, whatever its own computer says.
    #[serde(default)]
    pub profile: Option<Id>,
    /// Its title and colour as last seen, for listing it before its computer was reached.
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub color: Option<u8>,
}

/// Where a thread of `project` runs, under its title, when that isn't all on this computer:
/// `computer`: the one its agent is on; `files_on`: the one its folder is on, when another than
/// its agent's; empty: this one, and none.
pub fn runs_at(project: &str, computer: &str, files_on: &str) -> String {
    let place = match (computer, files_on) {
        ("", "") => return String::new(),
        ("", files_on) => format!("files on {files_on}"),
        (computer, "") => format!("on {computer}"),
        (computer, files_on) => format!("on {computer}, files on {files_on}"),
    };
    if project.is_empty() { place } else { format!("{project} · {place}") }
}

fn is_entry(entry: &ShownProject, computer: &str, project: Id, profile: Option<Id>, profiles: &[Profile]) -> bool {
    entry.computer == computer && entry.project == project && resolve(profiles, entry.profile) == resolve(profiles, profile)
}

/// Whether the project of the computer with the key `computer` is listed in `profile` here.
pub fn is_shown(shown: &[ShownProject], computer: &str, project: Id, profile: Option<Id>, profiles: &[Profile]) -> bool {
    shown.iter().any(|entry| is_entry(entry, computer, project, profile, profiles))
}

/// Lists `project` of the computer with the key `computer` in `profile` here, or no longer does;
/// in another profile it stays as it is. Whether that changed anything.
pub fn show_project(shown: &mut Vec<ShownProject>, computer: &str, project: &Project, profile: Option<Id>, profiles: &[Profile], on: bool) -> bool {
    if is_shown(shown, computer, project.id, profile, profiles) == on {
        return false;
    }
    if on {
        shown.push(ShownProject { computer: computer.into(), project: project.id, profile, title: project.title.clone(), color: project.color });
    } else {
        shown.retain(|entry| !is_entry(entry, computer, project.id, profile, profiles));
    }
    true
}

/// Whether a computer can be reached now.
#[derive(Clone, Debug, PartialEq)]
pub enum Reach {
    /// On the first try: not known yet.
    Connecting,
    Connected,
    /// Why not, as its connection said. It is tried again by itself.
    Unreachable(String),
}

/// A paired computer as it last said it is.
#[derive(Clone, Debug, PartialEq)]
pub struct ComputerState {
    pub name: String,
    pub key: String,
    pub reach: Reach,
    /// It has said what it has: `projects` and `threads` are its own, not merely empty.
    pub seen: bool,
    pub projects: Vec<Project>,
    pub threads: Vec<ThreadView>,
    /// Its own id, as its projects have it.
    pub here: Option<Id>,
    pub machines: Vec<MachineView>,
    /// Its own machine service, once a project there runs through it.
    pub own: Option<MachineView>,
    pub providers: Vec<ProviderInfo>,
    pub usage: Option<UsageView>,
    /// Its settings: a new thread there starts with its default model.
    pub settings: Option<SettingsView>,
}

impl ComputerState {
    pub fn new(name: &str, key: &str) -> ComputerState {
        ComputerState {
            name: name.into(),
            key: key.into(),
            reach: Reach::Connecting,
            seen: false,
            projects: Vec::new(),
            threads: Vec::new(),
            here: None,
            machines: Vec::new(),
            own: None,
            providers: Vec::new(),
            usage: None,
            settings: None,
        }
    }

    /// Takes what the computer said; true when what the sidebar shows of it changed.
    pub fn take(&mut self, event: &Event) -> bool {
        match event {
            Event::Sidebar { projects, threads, here, .. } => {
                let same = self.seen && self.projects == *projects && self.threads == *threads && self.here == *here;
                if !same {
                    self.seen = true;
                    self.projects = projects.clone();
                    self.threads = threads.clone();
                    self.here = *here;
                }
                !same
            }
            Event::Machines { machines, own } => {
                let same = self.machines == *machines;
                self.machines = machines.clone();
                self.own = own.as_deref().cloned();
                !same
            }
            Event::RemoteHost { connected, reason, .. } => {
                let reach = if *connected { Reach::Connected } else { Reach::Unreachable(reason.clone().unwrap_or_default()) };
                let same = self.reach == reach;
                self.reach = reach;
                !same
            }
            Event::Providers { providers } => {
                self.providers = providers.clone();
                false
            }
            Event::Usage { usage } => {
                self.usage = Some(usage.clone());
                false
            }
            Event::Settings { settings } => {
                self.settings = Some(settings.clone());
                false
            }
            _ => false,
        }
    }

    /// Its threads in the projects `shown` lists, each with the profile it is listed in here; none
    /// while it can't be reached, and no tasks, which count through their parents.
    pub fn listed<'a>(&'a self, shown: &'a [ShownProject], profiles: &'a [Profile]) -> impl Iterator<Item = (&'a ThreadView, Option<Id>)> {
        let reached = !matches!(self.reach, Reach::Unreachable(_));
        self.threads.iter().filter(move |view| reached && !view.is_task()).filter_map(move |view| {
            let entry = shown.iter().find(|shown| shown.computer == self.key && shown.project == view.thread.project)?;
            Some((view, resolve(profiles, entry.profile)))
        })
    }

    /// What the window says of anything of it while it can't be reached.
    pub fn unreachable(&self) -> String {
        format!("{} isn't reachable", self.name)
    }
}

/// Which thread and project is whose, for sending each command where it belongs.
#[derive(Default)]
pub struct Router {
    here: Known,
    /// By the computer's key.
    computers: HashMap<String, Known>,
    /// Threads opened with "+" and not sent to yet, which no computer knows: each with its project.
    new: HashMap<Id, Id>,
    /// Projects listed here as last seen, with their computer's key.
    shown: HashMap<Id, String>,
    /// The thread the window opened last, and where: a thread cut on its way between two computers
    /// is on both, and what is done in the one opened is done to that one.
    opened: Option<(Id, Origin)>,
}

#[derive(Default)]
struct Known {
    threads: HashSet<Id>,
    projects: HashSet<Id>,
}

impl Router {
    /// Keeps whose each thread and project is, from what `origin` says it has.
    pub fn take(&mut self, origin: &Origin, event: &Event) {
        let Event::Sidebar { projects, threads, .. } = event else { return };
        let known = Known { threads: threads.iter().map(|view| view.thread.id).collect(), projects: projects.iter().map(|project| project.id).collect() };
        self.new.retain(|thread, _| !known.threads.contains(thread));
        match origin {
            Origin::Here => self.here = known,
            Origin::Computer(key) => {
                self.computers.insert(key.clone(), known);
            }
        }
    }

    /// The projects written down as shown here, of the computers `paired`: theirs before they
    /// have said anything.
    pub fn shown(&mut self, shown: &[ShownProject], paired: &[&str]) {
        self.shown = shown.iter().filter(|entry| paired.contains(&entry.computer.as_str())).map(|entry| (entry.project, entry.computer.clone())).collect();
    }

    /// `thread` is new in `project`: it goes with it until a computer says it has it.
    pub fn expect(&mut self, thread: Id, project: Id) {
        self.new.insert(thread, project);
    }

    /// `thread` was opened from `origin`: it is that computer's for as long as it has it.
    pub fn opened(&mut self, thread: Id, origin: Origin) {
        self.opened = Some((thread, origin));
    }

    fn has(&self, origin: &Origin, thread: Id) -> bool {
        let known = match origin {
            Origin::Here => Some(&self.here),
            Origin::Computer(key) => self.computers.get(key),
        };
        known.is_some_and(|known| known.threads.contains(&thread))
    }

    /// Nothing is `origin`'s any more.
    pub fn forget(&mut self, origin: &Origin) {
        match origin {
            Origin::Here => self.here = Known::default(),
            Origin::Computer(key) => {
                self.computers.remove(key);
            }
        }
    }

    /// Where a command goes: to whose thread it names, else whose project; one that names
    /// neither, or one nobody has, is this Kapelle's.
    pub fn origin_of(&self, command: &Command) -> Origin {
        let of_thread = command.thread().and_then(|thread| self.known_thread(thread));
        of_thread.or_else(|| command.project().map(|project| self.project(project))).unwrap_or(Origin::Here)
    }

    /// Whose `thread` is; this Kapelle's when nobody has it.
    pub fn thread(&self, thread: Id) -> Origin {
        self.known_thread(thread).unwrap_or(Origin::Here)
    }

    /// Whose `project` is; this Kapelle's when nobody has it.
    pub fn project(&self, project: Id) -> Origin {
        self.find(|known| known.projects.contains(&project)).or_else(|| self.shown.get(&project).cloned().map(Origin::Computer)).unwrap_or(Origin::Here)
    }

    /// Whether what `origin` says in `event` is its to say: a paired computer speaks of its own
    /// threads and projects, and answers what it was asked; nothing it says is taken for this
    /// Kapelle's word. (What `ComputerState::take` keeps is known by the computer it came from.)
    pub fn may_say(&self, origin: &Origin, event: &Event) -> bool {
        if *origin == Origin::Here {
            return true;
        }
        match event {
            Event::ItemAdded { item } | Event::ItemChanged { item } => self.thread(item.thread) == *origin,
            Event::ThreadOpened { thread, .. }
            | Event::ItemsRead { thread, .. }
            | Event::ItemRead { thread, .. }
            | Event::TextAppended { thread, .. }
            | Event::QueueChanged { thread, .. }
            | Event::SendFailed { thread, .. }
            | Event::Background { thread, .. }
            | Event::JobOutput { thread, .. }
            | Event::Notify { thread, .. }
            | Event::Secrets { thread, .. }
            | Event::Proposal { thread, .. } => self.thread(*thread) == *origin,
            Event::ImageRead { project, .. } | Event::Commands { project, .. } => self.project(*project) == *origin,
            // Taken by who asked, by the request's id.
            Event::FileOpened { .. } | Event::Folders { .. } | Event::FilesListed { .. } | Event::MessagesFound { .. } | Event::ProjectPlaced { .. } | Event::ThreadExported { .. } | Event::ThreadImported { .. } => true,
            Event::Sidebar { .. }
            | Event::Providers { .. }
            | Event::Settings { .. }
            | Event::Machines { .. }
            | Event::Usage { .. }
            | Event::Problem { .. }
            | Event::RemoteHost { .. }
            | Event::T3Chats { .. }
            | Event::T3Unavailable { .. }
            | Event::T3ImportProgress { .. }
            | Event::T3ImportDone { .. }
            | Event::MachineTested { .. }
            | Event::RemoteAccess { .. }
            | Event::Stopping { .. }
            | Event::Raise { .. }
            | Event::Service { .. }
            | Event::ServiceOutdated { .. } => false,
        }
    }

    /// Whether the computer with `key` has `project`, as it last said.
    pub fn computer_has(&self, key: &str, project: Id) -> bool {
        self.computers.get(key).is_some_and(|known| known.projects.contains(&project))
    }

    fn known_thread(&self, thread: Id) -> Option<Origin> {
        let opened = self.opened.as_ref().filter(|(opened, origin)| *opened == thread && self.has(origin, thread)).map(|(_, origin)| origin.clone());
        opened.or_else(|| self.find(|known| known.threads.contains(&thread))).or_else(|| self.new.get(&thread).map(|project| self.project(*project)))
    }

    /// Who has it: this computer before any other, which can't take over what is here.
    fn find(&self, has: impl Fn(&Known) -> bool) -> Option<Origin> {
        if has(&self.here) {
            return Some(Origin::Here);
        }
        self.computers.iter().find(|(_, known)| has(known)).map(|(key, _)| Origin::Computer(key.clone()))
    }
}

/// Where the events of every computer go, each with whose it is.
pub type ComputersSink = Arc<dyn Fn(Origin, Event) + Send + Sync>;

/// The window's connections to paired computers, one for each it shows projects of.
pub struct Computers {
    me: Identity,
    /// What this computer calls itself there.
    name: String,
    sink: ComputersSink,
    /// By the computer's key.
    links: HashMap<String, Link>,
    /// By the computer's key: the conversation with it, which one connection leaves the next.
    places: HashMap<String, access::client::Place>,
    /// The Show mes, each with what stops it when dropped.
    shown: Vec<(tokio::sync::oneshot::Sender<()>, std::thread::JoinHandle<()>)>,
}

struct Link {
    host: RemoteHost,
    handle: Handle,
    /// What opened the thread the window has open there: a new connection opens it again.
    open: Option<Command>,
    /// Its events are taken: not once it was let go, when they would be told as the next one's.
    taken: Arc<AtomicBool>,
}

impl Link {
    /// Ends the connection without waiting: one being dialled ends only when that does.
    fn let_go(self) -> std::thread::JoinHandle<()> {
        self.taken.store(false, Ordering::Release);
        std::thread::spawn(move || drop(self.handle))
    }
}

impl Computers {
    pub fn new(me: Identity, name: String, sink: ComputersSink) -> Computers {
        Computers { me, name, sink, links: HashMap::new(), places: HashMap::new(), shown: Vec::new() }
    }

    /// Connects to those of `wanted` it isn't connected to, and lets go of the others. One
    /// reached at another address than before is dialled there.
    pub fn sync(&mut self, wanted: &[RemoteHost]) {
        let gone: Vec<String> = self.links.keys().filter(|key| !wanted.iter().any(|host| host.key.to_string() == **key)).cloned().collect();
        for key in gone {
            if let Some(link) = self.links.remove(&key) {
                link.let_go();
            }
            self.places.remove(&key);
        }
        for host in wanted {
            let key = host.key.to_string();
            let same = |known: &RemoteHost| (&known.name, &known.direct, &known.relay) == (&host.name, &host.direct, &host.relay);
            if !self.links.get(&key).is_some_and(|link| same(&link.host)) {
                self.connect(host.clone());
            }
        }
    }

    /// Connects to `host`, in place of the connection there is to it.
    fn connect(&mut self, host: RemoteHost) {
        let key = host.key.to_string();
        let open = self.links.remove(&key).and_then(|mut link| {
            let open = link.open.take();
            link.let_go();
            open
        });
        let taken = Arc::new(AtomicBool::new(true));
        let sink: EventSink = {
            let (sink, taken, origin) = (self.sink.clone(), taken.clone(), Origin::Computer(key.clone()));
            Arc::new(move |event| {
                if taken.load(Ordering::Acquire) {
                    sink(origin.clone(), event);
                }
            })
        };
        match access::client::spawn_in(self.places.entry(key.clone()).or_default(), host.clone(), self.me.clone(), self.name.clone(), sink) {
            Ok(handle) => {
                if let Some(open) = &open {
                    handle.send(open.clone());
                }
                self.links.insert(key, Link { host, handle, open, taken });
            }
            Err(err) => (self.sink)(Origin::Computer(key), Event::RemoteHost { name: host.name, connected: false, reason: Some(err) }),
        }
    }

    /// Sends `command` to the computer with `key`, if there is a connection to it.
    pub fn send(&mut self, key: &str, command: Command) {
        if let Some(link) = self.links.get_mut(key) {
            command.follow_open(&mut link.open);
            link.handle.send(command);
        }
    }

    /// Dials the computer with `key` now, without waiting for its next try.
    pub fn retry(&mut self, key: &str) {
        if let Some(host) = self.links.get(key).map(|link| link.host.clone()) {
            self.connect(host);
        }
    }

    /// Show me: the job `job` of `thread`, on the computer with `key`, started again there with its
    /// window here, over a connection of its own. `waypipe` shows it, its socket in `dir`. If it
    /// hardly begins, why is told as a problem of that computer's.
    pub fn show_job(&mut self, key: &str, thread: Id, job: Id, waypipe: PathBuf, dir: PathBuf) {
        if let Some(host) = self.links.get(key).map(|link| link.host.clone()) {
            self.show_job_of(host, thread, job, waypipe, dir);
        }
    }

    /// `show_job` of `host`, whether or not there is a connection to it here: a window onto that
    /// Kapelle alone has one of its own.
    pub fn show_job_of(&mut self, host: RemoteHost, thread: Id, job: Id, waypipe: PathBuf, dir: PathBuf) {
        let (me, name, sink, origin) = (self.me.clone(), self.name.clone(), self.sink.clone(), Origin::Computer(host.key.to_string()));
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let thread = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
            runtime.block_on(async move {
                let began = Instant::now();
                let shown = async {
                    let mut shown = access::stream::show(host, me, name, access::Show::Job { thread, job }, waypipe, &dir).await?;
                    shown.ended().await
                };
                tokio::select! {
                    ended = shown => {
                        if let Err(why) = ended
                            && began.elapsed() < FAILED_START
                        {
                            sink(origin, Event::Problem { message: if why.is_empty() { "Show me couldn't start it.".into() } else { format!("Show me couldn't start it: {why}") } });
                        }
                    }
                    // The window closes.
                    _ = stopped => {}
                }
            });
        });
        self.shown.retain(|(_, thread)| !thread.is_finished());
        self.shown.push((stop, thread));
    }
}

/// A Show me that ends sooner than this, and not well, failed to start: the user is told why.
const FAILED_START: Duration = Duration::from_secs(30);

/// How long the connections have to send what is on its way as the window closes.
const LAST_WORDS: Duration = Duration::from_secs(2);

impl Drop for Computers {
    fn drop(&mut self) {
        let until = Instant::now() + LAST_WORDS;
        let mut ending: Vec<_> = self.links.drain().map(|(_, link)| link.let_go()).collect();
        ending.extend(self.shown.drain(..).map(|(_, thread)| thread));
        while ending.iter().any(|thread| !thread.is_finished()) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::{choice, project, thread_at};
    use crate::model::{PermissionMode, Thread, ThreadState};

    #[test]
    fn a_computer_follows_its_events() {
        let mut pc = ComputerState::new("PC", "k");
        assert_eq!(pc.reach, Reach::Connecting);
        let (shown, here) = (project(None), Id::new());
        let sidebar = Event::Sidebar { projects: vec![shown.clone()], threads: Vec::new(), scratch: None, here: Some(here) };
        assert!(pc.take(&sidebar));
        assert!(!pc.take(&sidebar), "nothing changed");
        assert_eq!((pc.projects.as_slice(), pc.here), ([shown].as_slice(), Some(here)));
        assert!(pc.take(&Event::RemoteHost { name: "PC".into(), connected: false, reason: Some("no route".into()) }));
        assert_eq!(pc.reach, Reach::Unreachable("no route".into()));
        assert_eq!(pc.projects.len(), 1, "what it last said is kept");
        assert!(pc.take(&Event::RemoteHost { name: "PC".into(), connected: true, reason: None }));
        assert_eq!(pc.reach, Reach::Connected);
        // Not the sidebar's: what its usage is.
        assert!(!pc.take(&Event::Usage { usage: UsageView::default() }));
        assert_eq!(pc.usage, Some(UsageView::default()));
    }

    fn sidebar(projects: &[&Project], threads: &[&Thread]) -> Event {
        let view = |thread: &&Thread| ThreadView { thread: (*thread).clone(), state: ThreadState::Active, needs_user: false, failed: false, turn_running: false, jobs_running: 0 };
        Event::Sidebar { projects: projects.iter().map(|project| (*project).clone()).collect(), threads: threads.iter().map(view).collect(), scratch: None, here: None }
    }

    fn say(thread: Id, project: Id) -> Command {
        Command::Send { thread, project, text: "hi".into(), images: Vec::new(), files: Vec::new(), model: choice("claude", "haiku", &[]), permission_mode: PermissionMode::Ask, profile: None }
    }

    #[test]
    fn a_thread_command_goes_where_its_thread_is() {
        let pc = Origin::Computer("k".into());
        let (ours, theirs) = (project(None), project(None));
        let fix = |project: &Project| Thread { project: project.id, title: "Fix".into(), ..thread_at(1) };
        let (u, t) = (fix(&ours), fix(&theirs));
        let mut router = Router::default();
        router.take(&Origin::Here, &sidebar(&[&ours], &[&u]));
        router.take(&pc, &sidebar(&[&theirs], &[&t]));
        assert_eq!(router.origin_of(&say(t.id, theirs.id)), pc);
        assert_eq!(router.origin_of(&say(u.id, ours.id)), Origin::Here);
        assert_eq!(router.origin_of(&Command::Stop { thread: t.id }), pc);
        assert_eq!(router.origin_of(&Command::Stop { thread: Id::new() }), Origin::Here);
        // A thread not sent to yet goes with its project.
        assert_eq!(router.origin_of(&say(Id::new(), theirs.id)), pc);
        assert_eq!(router.origin_of(&Command::RenameProject { project: theirs.id, title: "x".into() }), pc);
        // What names neither is this Kapelle's.
        assert_eq!(router.origin_of(&Command::SetTextSize { size: None }), Origin::Here);
        // One claimed by both is this computer's: another can't take its threads over.
        router.take(&pc, &sidebar(&[&theirs, &ours], &[&t, &u]));
        assert_eq!(router.origin_of(&say(u.id, ours.id)), Origin::Here);
        // Gone there.
        router.take(&pc, &sidebar(&[&theirs], &[]));
        assert_eq!(router.origin_of(&Command::Stop { thread: t.id }), Origin::Here);
        router.forget(&pc);
        assert_eq!(router.origin_of(&Command::RemoveProject { project: theirs.id }), Origin::Here);
    }

    #[test]
    fn a_project_shown_is_its_computers_before_it_said_so() {
        let pc = Origin::Computer("k".into());
        let (ours, theirs) = (project(None), project(None));
        let entry = |project: &Project| ShownProject { computer: "k".into(), project: project.id, profile: None, title: String::new(), color: None };
        let mut router = Router::default();
        router.shown(&[entry(&theirs), entry(&ours)], &["k"]);
        assert_eq!(router.project(theirs.id), pc);
        let new = Id::new();
        router.expect(new, theirs.id);
        assert_eq!(router.origin_of(&say(new, theirs.id)), pc);
        // What this computer has is its own, whatever is written down.
        router.take(&Origin::Here, &sidebar(&[&ours], &[]));
        assert_eq!(router.project(ours.id), Origin::Here);
        // One no longer paired has nothing.
        router.shown(&[entry(&theirs)], &[]);
        assert_eq!(router.project(theirs.id), Origin::Here);
    }

    #[test]
    fn a_computer_speaks_only_of_its_own_threads() {
        let pc = Origin::Computer("k".into());
        let (ours, theirs) = (project(None), project(None));
        let (u, t) = (Thread { project: ours.id, ..thread_at(1) }, Thread { project: theirs.id, ..thread_at(1) });
        let mut router = Router::default();
        router.take(&Origin::Here, &sidebar(&[&ours], &[&u]));
        router.take(&pc, &sidebar(&[&theirs], &[&t]));
        let new = Id::new();
        router.expect(new, theirs.id);
        let queue = |thread: Id| Event::QueueChanged { thread, queue: Vec::new() };
        let commands = |project: Id| Event::Commands { project, provider: None, commands: Vec::new() };
        assert!(router.may_say(&pc, &queue(t.id)) && router.may_say(&pc, &queue(new)) && router.may_say(&pc, &commands(theirs.id)));
        assert!(!router.may_say(&pc, &queue(u.id)) && !router.may_say(&pc, &commands(ours.id)));
        assert!(router.may_say(&Origin::Here, &queue(u.id)) && router.may_say(&Origin::Here, &queue(Id::new())));
        // About neither: an answer known by what was asked.
        assert!(router.may_say(&pc, &Event::Folders { request: Id::new(), machine: String::new(), path: String::new(), folders: Vec::new(), problem: None }));
        // What is this computer's own business.
        assert!(!router.may_say(&pc, &Event::Stopping { restart: false }));
        assert!(!router.may_say(&pc, &Event::T3ImportProgress { done: 1, total: 2 }));
    }

    #[test]
    fn what_waits_on_a_computer_counts_in_the_profile_it_is_shown_in() {
        let (work, home) = (Profile { id: Id::new(), name: "Work".into(), activity: None }, Profile { id: Id::new(), name: "Home".into(), activity: None });
        let (a, hidden) = (project(None), project(None));
        let waits = |project: &Project| ThreadView {
            thread: Thread { project: project.id, ..thread_at(1) },
            state: ThreadState::Working,
            needs_user: true,
            failed: false,
            turn_running: true,
            jobs_running: 0,
        };
        let mut pc = ComputerState::new("PC", "k");
        pc.take(&Event::RemoteHost { name: "PC".into(), connected: true, reason: None });
        pc.take(&Event::Sidebar { projects: vec![a.clone(), hidden.clone()], threads: vec![waits(&a), waits(&hidden)], scratch: None, here: None });
        let shown = [ShownProject { computer: "k".into(), project: a.id, profile: Some(home.id), title: String::new(), color: None }];
        let listed = |pc: &ComputerState| pc.listed(&shown, &[work.clone(), home.clone()]).map(|(view, profile)| (view.thread.project, profile)).collect::<Vec<_>>();
        assert_eq!(listed(&pc), [(a.id, Some(home.id))]);
        // Nobody knows while it is away.
        pc.take(&Event::RemoteHost { name: "PC".into(), connected: false, reason: None });
        assert!(listed(&pc).is_empty());
    }

    #[test]
    fn showing_a_project_keeps_it_in_the_profile_shown() {
        let (work, home) = (Profile { id: Id::new(), name: "Work".into(), activity: None }, Profile { id: Id::new(), name: "Home".into(), activity: None });
        let profiles = [work.clone(), home.clone()];
        let gta = Project { title: "gta 6".into(), color: Some(3), ..project(None) };
        let mut shown = Vec::new();
        let mut show = |profile: Id, on: bool| {
            let changed = show_project(&mut shown, "k", &gta, Some(profile), &profiles, on);
            (changed, shown.iter().map(|shown| shown.profile).collect::<Vec<_>>())
        };
        assert_eq!(show(work.id, true), (true, vec![Some(work.id)]));
        assert_eq!(show(work.id, true), (false, vec![Some(work.id)]), "once");
        assert_eq!(show(home.id, true), (true, vec![Some(work.id), Some(home.id)]));
        assert_eq!(show(work.id, false), (true, vec![Some(home.id)]));
        assert_eq!(show(work.id, false), (false, vec![Some(home.id)]));
        assert_eq!((shown[0].computer.as_str(), shown[0].title.as_str(), shown[0].color), ("k", "gta 6", Some(3)));
        assert!(is_shown(&shown, "k", gta.id, Some(home.id), &profiles) && !is_shown(&shown, "k", gta.id, Some(work.id), &profiles));
        // One of a profile since removed is in the first, and is taken from there.
        shown[0].profile = Some(Id::new());
        assert!(is_shown(&shown, "k", gta.id, Some(work.id), &profiles));
        assert!(show_project(&mut shown, "k", &gta, Some(work.id), &profiles, false) && shown.is_empty());
    }

    #[test]
    fn a_threads_second_line_says_where_it_runs() {
        assert_eq!(runs_at("kapelle", "", ""), "");
        assert_eq!(runs_at("simulator", "", "PC"), "simulator · files on PC");
        assert_eq!(runs_at("gta 6", "PC", ""), "gta 6 · on PC");
        assert_eq!(runs_at("render", "PC", "Lab"), "render · on PC, files on Lab");
        assert_eq!(runs_at("", "PC", ""), "on PC");
    }

    #[test]
    fn a_thread_on_both_is_the_one_that_was_opened() {
        let pc = Origin::Computer("k".into());
        let (ours, theirs) = (project(None), project(None));
        let t = Thread { project: ours.id, ..thread_at(1) };
        let there = Thread { project: theirs.id, ..t.clone() };
        let mut router = Router::default();
        router.take(&Origin::Here, &sidebar(&[&ours], &[&t]));
        router.take(&pc, &sidebar(&[&theirs], &[&there]));
        assert_eq!(router.thread(t.id), Origin::Here);
        router.opened(t.id, pc.clone());
        assert_eq!(router.origin_of(&Command::Stop { thread: t.id }), pc);
        assert!(router.may_say(&pc, &Event::QueueChanged { thread: t.id, queue: Vec::new() }));
        // Gone from there, it is where it is.
        router.take(&pc, &sidebar(&[&theirs], &[]));
        assert_eq!(router.thread(t.id), Origin::Here);
    }

    #[test]
    fn a_new_thread_is_its_projects_before_anything_was_sent() {
        let pc = Origin::Computer("k".into());
        let theirs = project(None);
        let mut router = Router::default();
        router.take(&pc, &sidebar(&[&theirs], &[]));
        let new = Id::new();
        router.expect(new, theirs.id);
        assert_eq!(router.origin_of(&Command::OpenThread { thread: new }), pc);
        // Still so after the computer said its threads again, without it.
        router.take(&pc, &sidebar(&[&theirs], &[]));
        assert_eq!(router.origin_of(&Command::OpenThread { thread: new }), pc);
        assert_eq!(router.thread(new), pc);
    }
}
