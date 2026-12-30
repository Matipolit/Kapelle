//! What the window knows, and how what the service says changes what it shows.
//!
//! `Win` holds what only the window's logic reads (the threads, the open thread's rows as a
//! `ChatView`, what is folded); `Shown` holds what the views read, as signals, each set only
//! when what it says changed.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use kapelle_core::model::{AttachedFile, BackgroundTask, Id, ItemBody, ModelChoice, PastedImage, PcJob, PermissionMode, Project, ProviderInfo, SlashCommand, TaskEnd, ThreadState};
use kapelle_core::profiles::{self, Profile};
use kapelle_core::protocol::{Command, Event, FileBody, ImageBody, MachineCheck, MachineView, RemoteAccessView, SecretAsk, SettingsView, ThreadView, UsageView};
use kapelle_core::t3::ChatInfo;
use kapelle_core::window::reader::ReaderRow;
use kapelle_core::protocol as places;
use kapelle_core::machine::OWN_MACHINE;
use kapelle_core::service::Handle;
use kapelle_core::window::UiState;
use kapelle_core::window::add_project::Lister;
use kapelle_core::window::computers::{ComputerState, Computers, Origin, Router, ShownProject, runs_at};
use kapelle_core::window::chat::{ChatRow, ChatView, Known, RowKind, RowOp, Speakers, SubagentState};
use kapelle_core::window::sidebar::{self, SideRow};
use zax::{Rows, Signal, WindowControl};

use super::add_project::{Adding, Awaited};
use super::computers::{ComputerShown, Connecting};
use super::moving::{MoveShown, WhereShown};
use super::search::Search;
use crate::shared::drafts::{Draft, Drafts};
use crate::shared::start::load_state;
use crate::shared::threads::{Local, NewThreads, UiEvent, asks, id, local_command};

/// What the window shows of the open thread, as one value: its views follow it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThreadShown {
    /// None with no thread open.
    pub id: Option<Id>,
    pub title: String,
    /// `working`, `active`, `settled`; empty for a thread not sent to yet.
    pub state: String,
    pub project: Option<Id>,
    pub needs_user: bool,
    /// Opened with "+": it exists once its first message is sent.
    pub is_new: bool,
    /// Why nothing can be sent, said in the composer's place; empty when something can.
    pub read_only: String,
    /// How much of the model's context it fills, in tokens: used, and the window.
    pub context: Option<(u64, u64)>,
    /// In a subagent's view: the title of the thread it is a subagent of.
    pub subagent_of: String,
    /// And the subagent's agent, as the user knows it (`Codex`).
    pub subagent_agent: String,
    /// A Kapelle task's thread: shown as a subagent, but its own thread (renamable).
    pub is_task: bool,
    /// The machine its commands run on, when they go through one: its name, and whether it is
    /// away. The project's folder is there, on another computer than its agent's (`elsewhere`), or
    /// on the agent's own, its programs on an invisible screen.
    pub machine: String,
    pub machine_away: bool,
    pub elsewhere: bool,
    /// What the computer its agent is on calls that machine: its own goes by another name there.
    pub machine_there: String,
    /// The paired computer it lives on, by name; empty for this one.
    pub computer: String,
    /// Where it runs, when that isn't all on this computer: "gta 6 · on PC".
    pub runs_at: String,
    /// "PC isn't reachable": that computer is away, and nothing can be sent there; else empty.
    pub away: String,
    /// Its jobs on that machine that haven't ended, and how many of its jobs run there.
    pub jobs: Vec<PcJob>,
    pub jobs_running: u32,
}

/// What the window shows in place of the chat.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Page {
    /// The open thread (or none).
    #[default]
    Chat,
    /// Settings: general, the chat, profiles.
    Settings,
    /// Settings → Computers: this computer's service, other machines, remote access.
    Computers,
    /// A file the chat named (`Shown::reader`).
    Reader,
    /// Importing T3 Code's chats.
    Import,
    /// Adding a project: where its folder is, and where its agent runs; `on`: the computer picked
    /// at first, by name.
    AddProject { on: Option<String> },
    /// Which projects of the paired computer with this key are shown here.
    ShowProjects { computer: String },
    /// Where this project's folder is and where its agent runs, to change that.
    WhereItRuns { project: Id },
}

/// A file read for the reader, as the service said.
#[derive(Clone, Debug, PartialEq)]
pub struct ReaderShown {
    /// The path as the chat wrote it, and as found.
    pub display: String,
    pub path: PathBuf,
    /// The line it was asked at, if any.
    pub line: Option<u32>,
    pub markdown: bool,
    pub body: FileBody,
    /// A Markdown file's blocks.
    pub rows: Vec<ReaderRow>,
    /// The file is on another machine.
    pub remote: bool,
}

/// The folders a `ListFolders` asked for, as the service said.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FoldersShown {
    pub request: Option<Id>,
    /// Who was asked.
    pub from: Option<Lister>,
    pub path: String,
    pub folders: Vec<String>,
    /// Why they couldn't be listed; empty when they were.
    pub problem: String,
    /// Asked, not answered yet.
    pub waiting: bool,
}

/// T3 Code's chats, for importing them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct T3Shown {
    pub chats: Vec<ChatInfo>,
    /// Why they can't be listed; empty when they can.
    pub problem: String,
    pub importing: bool,
    /// `Importing 3 of 10…` while it runs.
    pub progress: String,
    /// How the last import went.
    pub done: String,
    /// The service has answered with the chats (or why it can't) once.
    pub listed: bool,
}

/// A picture of the chat: asked for, ready to draw, or why it can't be shown.
#[derive(Clone, Debug, PartialEq)]
pub enum Picture {
    Asked,
    Ready(zax::ImageData),
    Problem(String),
}

/// A `data:<type>;base64,…` URL's picture, decoded (at most 2048 pixels a side:
/// the chat shows it smaller, the reader at most that).
pub fn decode_url(url: &str) -> Option<zax::ImageData> {
    let (_, data) = url.split_once(";base64,")?;
    let bytes = kapelle_core::files::base64_decode(data)?;
    let (w, h, pixels) = crate::images::decode(&bytes, 2048)?;
    Some(zax::ImageData::from_premultiplied(w, h, pixels))
}

/// What a machine's Test found: a line each, or why it couldn't be asked.
#[derive(Clone, Debug, PartialEq)]
pub struct Tested {
    pub lines: Vec<String>,
    pub problem: String,
}

/// A profile as the window lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct ProfileShown {
    pub id: Id,
    pub name: String,
    /// How many of its chats wait for the user.
    pub waiting: u32,
}

/// Images and files that join the composer's message: picked, or given back with a message that
/// wasn't taken; and why some couldn't be attached. The number tells one from the next.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Attached {
    pub n: u64,
    pub images: Vec<PastedImage>,
    pub files: Vec<AttachedFile>,
    pub problem: String,
}

/// What comes to the composer from elsewhere in the window (`Win::to_composer`).
pub enum ToComposer {
    /// A message the service didn't take: its text goes back before what is written now, its
    /// images and files before those held now, and why is said.
    Refused { text: String, message: String, images: Vec<PastedImage>, files: Vec<AttachedFile> },
    /// Text put at the end of what is written, on a line of its own (a held message to edit).
    Append(String),
    /// A passage quoted from a file, after what is written and a blank line.
    Quote(String),
    /// The keyboard to the first secret the open thread's agent asks for, if it asks one.
    AnswerSecret,
}

/// What the views read. Each is set only when what it says changed.
#[derive(Clone, Copy)]
pub struct Shown {
    pub sidebar: Rows<SideRow>,
    pub chat: Rows<ChatRow>,
    pub thread: Signal<ThreadShown>,
    /// Whether the open thread's edits are reviewed; `None` where they can't be.
    pub review: Signal<Option<bool>>,
    /// What the user is making of edits that wait, by item (`review`).
    pub drafts: Signal<HashMap<String, super::review::Draft>>,
    pub providers: Signal<Vec<ProviderInfo>>,
    /// The agents of the computer the open thread is on, and the machines its projects may be on.
    pub thread_providers: Signal<Vec<ProviderInfo>>,
    pub thread_machines: Signal<Vec<MachineView>>,
    /// The paired computers the window is connected to.
    pub computers: Signal<Vec<ComputerShown>>,
    /// Which projects of theirs are listed here.
    pub shown_projects: Signal<Vec<ShownProject>>,
    /// The model and mode the open thread's next message goes with.
    pub picked: Signal<Option<(ModelChoice, PermissionMode)>>,
    /// Why Kapelle can't do its job; empty when it can.
    pub problem: Signal<String>,
    /// How the service is, when it isn't simply there (restarting, gone); empty when it is.
    pub service: Signal<String>,
    /// The agent's `/` commands in the open thread's project.
    pub commands: Signal<Vec<SlashCommand>>,
    /// The files and folders last listed, to be named with `@`, and where they are.
    pub files: Signal<Option<(FilesPlace, Rc<Vec<String>>)>>,
    /// What the open thread's agent runs in the background.
    pub background: Signal<Vec<BackgroundTask>>,
    /// The secrets the open thread's agent waits on.
    pub secrets: Signal<Vec<SecretAsk>>,
    /// Threads working, and threads waiting for the user.
    pub counts: Signal<(u32, u32)>,
    /// What to ask before quitting; empty when nothing would be lost.
    pub quit_question: Signal<String>,
    /// A message that wasn't taken: its text, to go back into the composer, and why. The number
    pub profiles: Signal<Vec<ProfileShown>>,
    pub profile: Signal<Option<Id>>,
    pub sidebar_hidden: Signal<bool>,
    /// What the sidebar is narrowed to.
    pub filter: Signal<String>,
    /// Asks the sidebar's filter to take the keyboard (Ctrl+K): the number tells one ask from
    /// the next.
    pub filter_asked: Signal<u64>,
    /// "Include message text": the filter looks in what was said, too; and it is looking.
    pub search_messages: Signal<bool>,
    pub searching: Signal<bool>,
    pub usage: Signal<Option<UsageView>>,
    /// The chat's text size in points; 0 for the theme's.
    pub text_size: Signal<u32>,
    /// The model picker is asked to open (`/model` alone); the number tells one ask from the next.
    pub picker_asked: Signal<u64>,
    /// What shows in place of the chat.
    pub page: Signal<Page>,
    /// The settings, as the service last said.
    pub settings: Signal<Option<SettingsView>>,
    /// The other machines, as the service last said.
    pub machines: Signal<Vec<MachineView>>,
    /// Each machine's last Test, by its name: `None` while it runs.
    pub tests: Signal<HashMap<String, Option<Tested>>>,
    /// The folders last asked for (`Win::list_folders`).
    pub folders: Signal<FoldersShown>,
    pub t3: Signal<T3Shown>,
    /// Remote access and the paired devices and computers.
    pub remote_access: Signal<Option<RemoteAccessView>>,
    /// The file the reader shows.
    pub reader: Signal<Option<ReaderShown>>,
    /// The output shown of the open thread's jobs on another machine, by job (`Win::watch_job`).
    pub job_outputs: Signal<HashMap<Id, String>>,
    /// This window is onto this computer's service, running without a window.
    pub onto_service: Signal<bool>,
    /// The agents whose limits are folded to one line in the usage meter.
    pub folded_usage: Signal<std::collections::BTreeSet<String>>,
    /// Images and files for the composer's message (`Win::attach`).
    pub attached: Signal<Attached>,
    /// Counts the pictures read (`Win::picture`): a picture's view looks again when it moves.
    pub pictures: Signal<u64>,
    /// A row the chat is asked to bring into view: a count (each ask is new), its index, and
    /// where (0 the top, 0.5 the middle).
    pub scroll_to: Signal<(u64, usize, f32)>,
    /// The folder last picked in the desktop's dialog for the Add project page; the number tells
    /// one from the next.
    pub folder_chosen: Signal<(u64, String)>,
    /// A window on another Kapelle: its host's name, and why it can't reach it.
    pub remote_host: Signal<String>,
    pub remote_state: Signal<String>,
    /// "Kapelle keeps running here without its window": said once, in a window onto the service.
    pub service_note: Signal<bool>,
    /// The sidebar's width as dragged, logical pixels.
    pub sidebar_width: Signal<f32>,
    /// How many quotes of a file the message being written holds (the reader's Mention says).
    pub quotes: Signal<usize>,
    /// The window's size, logical pixels.
    pub window_size: Signal<(f32, f32)>,
    /// The sidebar's drawer is out (a narrow window).
    pub drawer_open: Signal<bool>,
    /// A question asked before doing something.
    pub ask: Signal<Option<Rc<super::dialogs::Ask>>>,
    /// The service this window is onto is older: its version, and how many threads work.
    pub outdated: Signal<Option<(String, u32)>>,
    /// Use KDE Plasma's colours instead of Kapelle's Swiss Signal palette.
    pub use_plasma_colors: Signal<bool>,
    /// The project being moved to run elsewhere, or why that ended.
    pub moving: Signal<Option<MoveShown>>,
    /// What "Where it runs…" says of its project.
    pub where_runs: Signal<WhereShown>,
}

/// How many of a thread's rows are read at a time: its last as it opens, and those before as the
/// view comes near its first.
const ROWS: u32 = 150;

/// Those before are asked for as one of this many first rows comes within a screen of what
/// shows: they are there before the user is.
pub const NEAR_FIRST: usize = 40;

/// How long rows put in above the first have to get their places: a few frames.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(50);

/// How long a listing of the project's files serves the words begun with `@`: an agent makes files.
const FILES_KEPT: std::time::Duration = std::time::Duration::from_secs(10);

/// A thread, or a project with its threads, that `origin` was asked to remove.
struct Removed {
    origin: Origin,
    project: Option<Id>,
    threads: Vec<Id>,
}

/// The `/` commands by project and agent; `None`: an older computer's, which doesn't say whose.
type Slash = HashMap<(Id, Option<String>), Vec<SlashCommand>>;

/// Where files are: a project, and the thread if it has a folder of its own.
pub type FilesPlace = (Id, Option<Id>);

/// A place in the window going back from a subagent's view returns to.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Back {
    thread: Id,
    focus: Option<Id>,
}

/// The window's logic.
pub struct Win {
    pub shown: Shown,
    pub window: WindowControl,
    pub commands: RefCell<Option<Handle>>,
    /// Paired computers whose projects are shown: how to connect to them (`None` in a window on
    /// another Kapelle), the connections, and what each last said.
    pub connecting: RefCell<Option<Connecting>>,
    /// In a window on another Kapelle: which, and where the sockets of what it shows from there go.
    pub(super) onto: RefCell<Option<(kapelle_core::config::RemoteHost, std::path::PathBuf)>>,
    pub computers: RefCell<Option<Computers>>,
    pub(super) states: RefCell<Vec<ComputerState>>,
    /// Whose each thread and project is.
    pub(super) router: RefCell<Router>,
    /// Whose the open thread is.
    pub(super) open_origin: RefCell<Origin>,
    /// The project being added, and those added on other computers that haven't said so yet.
    pub(super) adding: RefCell<Option<Adding>>,
    pub(super) awaited: RefCell<Vec<Awaited>>,
    /// The move of a project under way, or the last that failed.
    pub(super) moving: RefCell<Option<kapelle_core::window::moving::Moving>>,
    /// The step of it whose answer is timed.
    pub(super) watched_step: Cell<Option<u64>>,
    /// The projects that moved here, and the computers (by key) that had them, until those say
    /// they don't any more.
    pub(super) left_behind: RefCell<Vec<(String, Id)>>,
    /// The open thread as rows.
    pub(super) view: RefCell<ChatView>,
    /// The rows asked for, before the first there is: of which thread, and that row's item.
    reading_earlier: Cell<Option<(Id, Id)>>,
    /// Rows were just put in above the first; and the new first's view was made meanwhile.
    settling: Cell<bool>,
    first_made: Cell<bool>,
    /// Which row was the first before the last ones were put in, while it is seen whether the
    /// view was held there.
    held_at: Cell<Option<usize>>,
    /// This window's state, for its timers.
    pub this: RefCell<std::rc::Weak<Win>>,
    /// An item to go to once it is read.
    wanted_item: Cell<Option<Id>>,
    /// The open thread and what is known of it, shared with the service's thread (`shared::threads::opened`).
    pub known_open: Arc<Mutex<Option<(Id, Known)>>>,
    open: Cell<Option<Id>>,
    back: Cell<Option<Back>>,
    focus_when_open: Cell<Option<Id>>,
    /// The project of the open thread while it is new.
    new_in: Cell<Option<Id>>,
    scratch: Cell<Option<Id>>,
    here: Cell<Option<Id>>,
    new_threads: RefCell<NewThreads>,
    /// This Kapelle's own; a paired computer's are in `states`.
    pub(super) projects: RefCell<Vec<Project>>,
    pub(super) threads: RefCell<Vec<ThreadView>>,
    pub(super) state: RefCell<UiState>,
    /// A new chat not sent to yet, by the profile it is in, while another profile is shown.
    unsent_open: RefCell<HashMap<Id, (Id, Id)>>,
    /// Says whether the window is narrow (set when the window is built).
    pub narrow: RefCell<Option<Rc<dyn Fn() -> bool>>>,
    ui_file: PathBuf,
    /// This computer's own machine service, once a project here runs through it.
    pub(super) own: RefCell<Option<MachineView>>,
    pub(super) settings: RefCell<Option<SettingsView>>,
    picked: RefCell<Option<(ModelChoice, PermissionMode)>>,
    open_newest: Cell<bool>,
    send_first: RefCell<Option<String>>,
    /// The commands each agent takes in a project, and which were asked for.
    slash: RefCell<Slash>,
    pub(super) slash_asked: RefCell<std::collections::HashSet<(Id, String)>>,
    /// What the filter found in the messages.
    pub(super) search: RefCell<Search>,
    /// The listing of files asked for last: its request, of where, and when.
    files_asked: Cell<Option<(Id, FilesPlace, std::time::Instant)>>,
    background: RefCell<HashMap<Id, Vec<BackgroundTask>>>,
    secrets: RefCell<HashMap<Id, Vec<SecretAsk>>>,
    task_tools: RefCell<HashMap<Id, String>>,
    machines: RefCell<Vec<MachineView>>,
    restarting: Cell<bool>,
    /// The file the reader asked for last, in which project, and as written (for reading it
    /// again): an answer to an earlier asking is dropped.
    pub(super) reading: RefCell<Option<(Id, Id, String)>>,
    /// The chat's pictures, by where they were read (project, a thread's own folder) and the
    /// path the Markdown wrote: asked, decoded, or why they can't be shown.
    pub(super) images: RefCell<HashMap<((Id, Option<Id>), String), Picture>>,
    /// Where a folder picked for a new project goes (`pick_local_folder`).
    pub folder_picked: RefCell<Option<zax::Sender<PathBuf>>>,
    /// Where files picked for a message go, read (`composer::pick_files`).
    pub files_picked: RefCell<Option<zax::Sender<(Vec<PastedImage>, Vec<AttachedFile>, String)>>>,
    /// Files the first composer shown holds (`--attach`).
    pub attach_first: RefCell<Vec<String>>,
    /// Plasma's current activity, as last heard, and whether its profile was shown at start.
    activity: RefCell<Option<String>>,
    activity_applied: Cell<bool>,
    /// Open this file in the reader once a thread is open (`--open-file`).
    pub open_file: RefCell<Option<String>>,
    /// What was typed and attached for each thread and not sent.
    drafts: RefCell<Drafts>,
    /// The threads and projects asked to be removed, until they are gone.
    removed: RefCell<Vec<Removed>>,
    /// A new thread's toggle, "Review edits", until its first message makes it.
    pub(super) review_new: RefCell<HashMap<Id, bool>>,
    /// The composer's handler of what comes to it (`ToComposer`), set when it is built.
    pub to_composer: RefCell<Option<Rc<dyn Fn(ToComposer)>>>,
    /// What going back from the page shown does, when the page has a say (a category open in a
    /// narrow window, an import running): true when it took care of it. A page sets it when it
    /// is built; showing another page forgets it.
    pub page_back: RefCell<Option<Rc<dyn Fn() -> bool>>>,
    /// The page shown before this one, for a page that leads back to where it was opened from.
    came_from: RefCell<Page>,
}

impl Win {
    pub fn new(shown: Shown, window: WindowControl, ui_file: PathBuf, open_newest: bool, send_first: Option<String>) -> Win {
        let state = load_state(&ui_file);
        shown.sidebar_hidden.set(state.sidebar_hidden);
        if let Some(width) = state.sidebar_width.filter(|&width| width > 0) {
            shown.sidebar_width.set(width as f32);
        }
        shown.folded_usage.set(state.folded_usage.clone());
        shown.shown_projects.set(state.shown.clone());
        shown.use_plasma_colors.set(state.use_plasma_colors);
        shown.search_messages.set(state.search_messages);
        let drafts = Drafts::open(ui_file.with_file_name("drafts"));
        Win {
            shown,
            window,
            commands: RefCell::default(),
            connecting: RefCell::default(),
            onto: RefCell::default(),
            computers: RefCell::default(),
            states: RefCell::default(),
            router: RefCell::default(),
            open_origin: RefCell::new(Origin::Here),
            adding: RefCell::default(),
            awaited: RefCell::default(),
            moving: RefCell::default(),
            left_behind: RefCell::default(),
            watched_step: Cell::new(None),
            view: RefCell::new(ChatView::new("")),
            reading_earlier: Cell::new(None),
            settling: Cell::new(false),
            first_made: Cell::new(false),
            held_at: Cell::new(None),
            this: RefCell::default(),
            wanted_item: Cell::new(None),
            known_open: Arc::default(),
            open: Cell::new(None),
            back: Cell::new(None),
            focus_when_open: Cell::new(None),
            new_in: Cell::new(None),
            scratch: Cell::new(None),
            here: Cell::new(None),
            // The new threads with a draft are the ones "+" opens again.
            new_threads: RefCell::new(NewThreads { by_project: drafts.begun() }),
            projects: RefCell::default(),
            threads: RefCell::default(),
            state: RefCell::new(state),
            narrow: RefCell::default(),
            unsent_open: RefCell::default(),
            ui_file,
            own: RefCell::default(),
            settings: RefCell::default(),
            picked: RefCell::default(),
            open_newest: Cell::new(open_newest),
            send_first: RefCell::new(send_first),
            slash: RefCell::default(),
            slash_asked: RefCell::default(),
            search: RefCell::default(),
            files_asked: Cell::new(None),
            background: RefCell::default(),
            secrets: RefCell::default(),
            task_tools: RefCell::default(),
            machines: RefCell::default(),
            restarting: Cell::new(false),
            reading: RefCell::default(),
            images: RefCell::default(),
            folder_picked: RefCell::default(),
            files_picked: RefCell::default(),
            attach_first: RefCell::default(),
            open_file: RefCell::default(),
            activity: RefCell::default(),
            activity_applied: Cell::new(false),
            drafts: RefCell::new(drafts),
            removed: RefCell::default(),
            review_new: RefCell::default(),
            to_composer: RefCell::default(),
            page_back: RefCell::default(),
            came_from: RefCell::default(),
        }
    }

    pub fn set_problem(&self, message: String) {
        self.shown.problem.set(message);
    }

    /// Something the service said, or another Kapelle asked.
    pub fn handle(&self, event: UiEvent) {
        match event {
            UiEvent::Opened { thread, view } => {
                if self.open.get() != Some(thread) {
                    return;
                }
                let mut view = *view;
                let known = self.open_known();
                view.set_running(known.running);
                view.set_speakers(known.speakers);
                view.set_tasks(known.tasks);
                let focus = self.focus_when_open.take();
                if focus.is_some() {
                    view.set_focus(focus);
                }
                *self.view.borrow_mut() = view;
                self.reset_chat();
                self.drop_answered();
                if focus.is_some() {
                    self.refresh_thread();
                }
                self.refresh_background();
                super::timing("a thread's rows taken in");
                self.reading_earlier.set(None);
                self.read_what_is_wanted();
            }
            UiEvent::File { request, path, display, line, markdown, body, rows } => {
                let Some(project) = self.reading.borrow().as_ref().filter(|(asked, _, _)| *asked == request).map(|(_, project, _)| *project) else { return };
                let remote = self.onto.borrow().is_some() || self.on_another_machine(project);
                self.shown.reader.set(Some(ReaderShown { display, path, line, markdown, body, rows, remote }));
                self.shown.page.set(Page::Reader);
            }
            UiEvent::Instance(request) => {
                let token = match request {
                    crate::instance::Request::Show { activation_token } => activation_token,
                    crate::instance::Request::AddProject { machine, path, profile, activation_token } => {
                        self.send(Command::AddProject { path: path.into(), profile: profile.or_else(|| self.shown_profile()), machine: Some(machine), screen: false });
                        activation_token
                    }
                };
                self.window.show(token);
            }
            UiEvent::Computer { key, event } => {
                let news = self.news_of_move(&event);
                let had = matches!(&*event, UiEvent::Service(Event::Sidebar { .. }));
                self.computer_said(key.clone(), *event);
                if had {
                    self.forget_left_behind(&key);
                }
                self.after(&Origin::Computer(key), news);
            }
            UiEvent::Service(event) => {
                let event = UiEvent::Service(event);
                let news = self.news_of_move(&event);
                let UiEvent::Service(event) = event else { return };
                let known_changes = matches!(event, Event::Sidebar { .. } | Event::Providers { .. } | Event::Background { .. });
                self.service_event(event);
                if known_changes {
                    self.share_known();
                }
                self.after(&Origin::Here, news);
            }
        }
    }

    /// `event` once more, for the move under way, if there is one.
    fn news_of_move(&self, event: &UiEvent) -> Option<Event> {
        match event {
            UiEvent::Service(event) if self.is_moving() => Some(event.clone()),
            _ => None,
        }
    }

    /// What `origin` said was taken in: a project's move goes on, and a thread that went to
    /// another computer is shown from there.
    fn after(&self, origin: &Origin, news: Option<Event>) {
        if let Some(event) = news {
            self.follow_move(origin, &event);
        }
        self.follow_open();
    }

    /// The thread the open one is a task of.
    pub(super) fn open_parent(&self) -> Option<Id> {
        let open = self.open.get()?;
        self.thread(open)?.thread.task.map(|task| task.parent)
    }

    /// The threads of the open one's computer changed: its tasks' rows follow, and with the open
    /// one gone, a task of `parent`, that is shown instead. True when another was opened.
    pub(super) fn threads_changed(&self, parent: Option<Id>) -> bool {
        self.refresh_tasks();
        if let (Some(open), Some(parent)) = (self.open.get(), parent)
            && !self.exists(open)
        {
            if self.exists(parent) {
                self.open_beside(parent);
            } else {
                self.close_thread();
            }
            return true;
        }
        false
    }

    pub(super) fn service_event(&self, event: Event) {
        let open = self.open.get();
        match event {
            Event::Sidebar { .. } => {
                self.router.borrow_mut().take(&Origin::Here, &event);
                let Event::Sidebar { projects, threads, scratch, here } = event else { return };
                if self.threads.borrow().is_empty() {
                    super::timing("the sidebar taken in");
                }
                let parent = self.open_parent();
                self.scratch.set(scratch);
                self.here.set(here);
                *self.projects.borrow_mut() = projects;
                *self.threads.borrow_mut() = threads;
                self.forget_removed(&Origin::Here);
                self.apply_start_activity();
                self.refresh_sidebar();
                if self.threads_changed(parent) {
                    return;
                }
                if self.open_newest.take() {
                    let newest = self.threads.borrow().iter().filter(|view| !view.is_task()).max_by_key(|view| view.thread.last_activity_at).map(|view| view.thread.clone());
                    if let Some(newest) = newest {
                        self.open_thread(newest.id);
                        if let Some(target) = self.open_file.take() {
                            self.read_file(target);
                        }
                        if let Some(text) = self.send_first.take() {
                            self.send(Command::Send {
                                thread: newest.id,
                                project: newest.project,
                                text,
                                images: Vec::new(),
                                files: Vec::new(),
                                model: newest.model,
                                permission_mode: newest.permission_mode,
                                profile: None,
                            });
                        }
                        return;
                    }
                }
                self.refresh_thread();
            }
            // A window has its threads whole, and asks for no item of one.
            Event::ThreadOpened { .. } | Event::ItemRead { .. } | Event::FileOpened { .. } => {}
            // The move's, which has them (`follow_move`).
            Event::ProjectPlaced { .. } | Event::ThreadExported { .. } | Event::ThreadImported { .. } => {}
            Event::Proposal { item, stale, body, .. } => self.take_proposal(&item.to_string(), stale, body),
            Event::ItemsRead { thread, items, earlier } => {
                // What was asked for, unless the thread was opened anew since.
                let wanted = Some((thread, self.view.borrow().first()));
                if Some(thread) != open || self.reading_earlier.get().map(|(thread, before)| (thread, Some(before))) != wanted {
                    return;
                }
                self.reading_earlier.set(None);
                let before = self.shown.chat.len_untracked();
                let ops = self.view.borrow_mut().prepend(items, earlier);
                self.apply(ops);
                // On the way to an item, the view goes there, not back.
                let put_in = self.shown.chat.len_untracked().saturating_sub(before);
                self.settle(Some(put_in).filter(|_| self.wanted_item.get().is_none()));
                self.refresh_background();
                self.read_what_is_wanted();
            }
            Event::ItemAdded { item } if Some(item.thread) == open => {
                let (asks, id) = (asks(&item.body), item.id);
                let ops = self.view.borrow_mut().item_added(item);
                self.apply(ops);
                if asks {
                    self.refresh_background();
                    // Under a row not read yet: it can't be answered unseen.
                    if !self.view.borrow().knows(id) {
                        self.read_until(id);
                    }
                }
            }
            Event::ItemChanged { item } if Some(item.thread) == open => {
                if self.view.borrow().edit_waits(item.id) {
                    self.edit_shown_anew(&item.id.to_string());
                }
                let focused = self.view.borrow().focus() == Some(item.id);
                let asks = asks(&item.body);
                let ops = self.view.borrow_mut().item_changed(item);
                self.apply(ops);
                if asks {
                    self.drop_answered();
                }
                if focused {
                    self.refresh_thread();
                }
                if asks {
                    self.refresh_background();
                }
            }
            Event::TextAppended { thread, item, delta } if Some(thread) == open => {
                let ops = self.view.borrow_mut().text_appended(item, &delta);
                self.apply(ops);
            }
            Event::QueueChanged { thread, queue } if Some(thread) == open => {
                let ops = self.view.borrow_mut().queue_changed(queue);
                self.apply(ops);
            }
            Event::ItemAdded { .. } | Event::ItemChanged { .. } | Event::TextAppended { .. } | Event::QueueChanged { .. } => {}
            Event::Providers { providers } => {
                if self.shown.providers.with_untracked(|known| *known == providers) {
                    return;
                }
                self.shown.providers.set(providers);
                self.refresh_thread();
                self.refresh_tasks();
            }
            Event::Settings { settings } => {
                self.shown.text_size.set(settings.text_size.unwrap_or(0));
                self.shown.settings.set(Some(settings.clone()));
                *self.settings.borrow_mut() = Some(settings);
                self.refresh_thread();
                self.apply_start_activity();
                self.refresh_sidebar();
            }
            Event::SendFailed { thread, text, message, images, files } => {
                if Some(thread) == open {
                    self.fill_composer(ToComposer::Refused { text, message, images, files });
                } else {
                    self.return_draft(thread, text, images, files);
                    self.set_problem(message);
                }
            }
            Event::Problem { message } => {
                self.keep_removed(&Origin::Here);
                self.set_problem(message);
            }
            Event::ImageRead { project, thread, target, body } => {
                let picture = match body {
                    ImageBody::Image { url } => decode_url(&url).map_or_else(|| Picture::Problem("isn't an image Kapelle can show".into()), Picture::Ready),
                    other => Picture::Problem(crate::shared::held::image_problem(&other)),
                };
                let key = ((project, thread), target);
                // Another machine's picture may be read once it is back: a failure isn't kept.
                if matches!(picture, Picture::Problem(_)) && self.on_another_machine(project) {
                    self.images.borrow_mut().remove(&key);
                } else {
                    self.images.borrow_mut().insert(key, picture);
                }
                self.shown.pictures.update(|n| *n += 1);
            }
            Event::MessagesFound { request, found } => self.messages_found(request, found),
            Event::FilesListed { request, paths, problem, .. } => {
                let Some((_, place, _)) = self.files_asked.get().filter(|(asked, _, _)| *asked == request) else { return };
                match problem {
                    // Nothing is offered; the next word asks again.
                    Some(problem) => log::warn!("the files to name with @ couldn't be listed: {problem}"),
                    None if self.shown.files.with_untracked(|listed| listed.as_ref().is_some_and(|(of, known)| *of == place && **known == paths)) => {}
                    None => self.shown.files.set(Some((place, Rc::new(paths)))),
                }
            }
            Event::Commands { project, provider, commands } => {
                self.slash.borrow_mut().insert((project, provider), commands);
                self.refresh_commands();
            }
            Event::Background { thread, tasks } => {
                {
                    let mut tools = self.task_tools.borrow_mut();
                    for task in tasks.iter().filter(|task| task.kind == "task" && !task.last_tool.is_empty()) {
                        if let Some(task_thread) = id(&task.id) {
                            tools.insert(task_thread, kapelle_core::title::alone(&task.last_tool));
                        }
                    }
                }
                if tasks.is_empty() {
                    self.background.borrow_mut().remove(&thread);
                } else {
                    self.background.borrow_mut().insert(thread, tasks);
                }
                if open == Some(thread) {
                    self.refresh_tasks();
                    self.refresh_background();
                }
            }
            Event::T3Chats { chats } => self.shown.t3.update(|t3| {
                t3.chats = chats;
                t3.problem.clear();
                t3.listed = true;
            }),
            Event::T3Unavailable { message } => self.shown.t3.update(|t3| {
                t3.chats.clear();
                t3.problem = message;
                t3.listed = true;
            }),
            Event::T3ImportProgress { done, total } => self.shown.t3.update(|t3| {
                t3.importing = true;
                t3.progress = format!("Importing {done} of {total}…");
            }),
            Event::T3ImportDone { imported, failed } => {
                self.shown.t3.update(|t3| {
                    let mut said = format!("Imported {imported} {}", if imported == 1 { "chat" } else { "chats" });
                    for failure in &failed {
                        let title = t3.chats.iter().find(|chat| chat.id == failure.title).map_or(&failure.title, |chat| &chat.title);
                        said.push_str(&format!("\n{title}: {}", failure.message));
                    }
                    t3.importing = false;
                    t3.progress.clear();
                    t3.done = said;
                });
                self.send(Command::ListT3Chats);
            }
            Event::Machines { machines, own } => {
                *self.own.borrow_mut() = own.map(|own| *own);
                // A machine renamed (the same id) takes its Test along; one removed lets go of it.
                let followed = follow_tests(&self.machines.borrow(), &machines, self.shown.tests.get_untracked());
                if !self.shown.tests.with_untracked(|tests| *tests == followed) {
                    self.shown.tests.set(followed);
                }
                *self.machines.borrow_mut() = machines.clone();
                self.shown.machines.set(machines);
                self.refresh_sidebar();
                self.refresh_thread();
            }
            Event::MachineTested { name, check, problem } => {
                let tested = match check {
                    Some(check) => Tested { lines: test_lines(&name, &check), problem: String::new() },
                    None => Tested { lines: Vec::new(), problem: problem.unwrap_or_default() },
                };
                self.shown.tests.update(|tests| {
                    tests.insert(name, Some(tested));
                });
            }
            Event::Folders { request, path, folders, problem, .. } => {
                if self.shown.folders.with_untracked(|shown| shown.request == Some(request)) {
                    let found = problem.is_none().then(|| path.clone());
                    self.shown.folders.update(|shown| *shown = FoldersShown { request: Some(request), from: shown.from.take(), path, folders, problem: problem.unwrap_or_default(), waiting: false });
                    if let Some(found) = found {
                        self.folder_found(request, &found);
                    }
                }
            }
            Event::JobOutput { thread, job, text } if Some(thread) == open => {
                // Only while it is shown: what was sent before it was hidden may still come.
                if self.shown.job_outputs.with_untracked(|shown| shown.contains_key(&job)) {
                    self.shown.job_outputs.update(|shown| {
                        if let Some(held) = shown.get_mut(&job) {
                            held.push_str(&text);
                            crate::shared::threads::keep_tail(held, 64 * 1024);
                        }
                    });
                }
            }
            Event::JobOutput { .. } => {}
            Event::RemoteAccess { view } => {
                self.shown.remote_access.set(Some(view));
                self.sync_computers();
            }
            Event::Notify { thread, kind, title, body } => crate::zwin::notify::notify(self, thread, kind, title, body),
            Event::Stopping { restart: true } => {
                self.restarting.set(true);
                self.shown.service.set("Kapelle is restarting…".into());
            }
            Event::Stopping { restart: false } => self.window.quit(),
            Event::Raise { activation_token } => self.window.show(activation_token),
            Event::Service { connected: true, .. } => {
                self.restarting.set(false);
                self.shown.service.set(String::new());
                self.shown.outdated.set(None);
            }
            Event::Service { connected: false, reason } => {
                if !self.restarting.get() {
                    let reason = reason.unwrap_or_default();
                    self.shown.service.set(format!("Kapelle stopped running on this computer: {}. Trying again…", reason.trim_end_matches('.')));
                }
            }
            // This window is the old one: it opens again as the program now on disk.
            Event::ServiceOutdated { .. } if crate::shared::start::exe_replaced() => {
                crate::shared::start::start_again();
                self.window.quit();
            }
            Event::ServiceOutdated { kapelle, working } => self.shown.outdated.set(Some((kapelle, working))),
            Event::RemoteHost { name, connected, reason } => {
                self.shown.remote_state.set(if connected { String::new() } else { format!("Not connected to {name}: {}. Trying again…", reason.unwrap_or_default().trim_end_matches('.')) });
                self.shown.remote_host.set(name);
            }
            Event::Secrets { thread, asks } => {
                if asks.is_empty() {
                    self.secrets.borrow_mut().remove(&thread);
                } else {
                    self.secrets.borrow_mut().insert(thread, asks);
                }
                if open == Some(thread) {
                    self.refresh_secrets();
                }
            }
            Event::Usage { usage } => self.shown.usage.set(Some(usage)),
        }
    }

    // ---- What is known

    pub fn exists(&self, thread: Id) -> bool {
        let origin = self.router.borrow().thread(thread);
        self.with(&origin, |_, threads| threads.iter().any(|view| view.thread.id == thread))
    }

    /// A thread as its computer last said.
    pub fn thread(&self, thread: Id) -> Option<ThreadView> {
        let origin = self.router.borrow().thread(thread);
        self.with(&origin, |_, threads| threads.iter().find(|view| view.thread.id == thread).cloned())
    }

    /// A project as its computer last said.
    pub fn project(&self, project: Id) -> Option<Project> {
        let origin = self.router.borrow().project(project);
        self.with(&origin, |projects, _| projects.iter().find(|known| known.id == project).cloned())
    }

    /// The threads of the computer the open one is on, as it last said them.
    fn with_threads<R>(&self, read: impl FnOnce(&[ThreadView]) -> R) -> R {
        self.with(&self.open_origin(), |_, threads| read(threads))
    }

    pub fn open(&self) -> Option<Id> {
        self.open.get()
    }

    /// The open thread's project, made or not.
    pub fn open_project(&self) -> Option<Id> {
        let open = self.open.get()?;
        self.with_threads(|threads| threads.iter().find(|view| view.thread.id == open).map(|view| view.thread.project)).or(self.new_in.get())
    }

    pub fn profiles(&self) -> Vec<Profile> {
        self.settings.borrow().as_ref().map(|settings| settings.profiles.clone()).unwrap_or_default()
    }

    pub fn shown_profile(&self) -> Option<Id> {
        profiles::resolve(&self.profiles(), self.state.borrow().profile)
    }

    /// This computer's machine id, if known.
    pub fn this_computer(&self) -> Option<Id> {
        self.here()
    }

    pub(super) fn here(&self) -> Option<Id> {
        if let Some(here) = self.here.get() {
            return Some(here);
        }
        let scratch = self.scratch.get()?;
        self.projects.borrow().iter().find(|project| project.id == scratch).map(|project| project.machine)
    }

    /// Whether `project`'s folder is on another machine than this computer.
    pub fn on_another_machine(&self, project: Id) -> bool {
        if self.router.borrow().project(project) != Origin::Here {
            return true;
        }
        let Some(machine) = self.project(project).map(|project| project.machine) else { return false };
        places::place(machine, self.here(), &self.other_machines()) != places::Place::Here
    }

    /// This Kapelle's projects, as its service last said.
    pub fn projects(&self) -> Vec<Project> {
        self.projects.borrow().clone()
    }

    /// This Kapelle's threads, as its service last said.
    pub fn threads(&self) -> Vec<ThreadView> {
        self.threads.borrow().clone()
    }

    pub(super) fn other_machines(&self) -> Vec<MachineView> {
        let here = self.here();
        self.machines.borrow().iter().filter(|machine| machine.id.is_some() && machine.id != here).cloned().collect()
    }

    /// The name an agent of the open thread's computer goes by: its provider's, or its id for one
    /// that Kapelle doesn't have.
    fn provider_name(&self, provider: &str) -> String {
        self.shown.thread_providers.with_untracked(|providers| providers.iter().find(|known| known.id == provider).map_or_else(|| provider.to_string(), |known| known.name.clone()))
    }

    /// The name of the open thread's agent.
    pub(super) fn open_agent(&self) -> String {
        let provider = self.open.get().and_then(|open| self.thread(open)).map(|view| view.thread.provider);
        provider.map_or_else(|| "The agent".to_string(), |provider| self.provider_name(&provider))
    }

    fn speakers(&self) -> Speakers {
        let name = |provider: &str| self.provider_name(provider);
        let open = self.open.get();
        self.with_threads(|threads| match threads.iter().find(|view| Some(view.thread.id) == open) {
            Some(view) => {
                let parent = view.thread.task.as_ref().and_then(|task| threads.iter().find(|known| known.thread.id == task.parent));
                let first_message = parent.map(|parent| Speakers::of(&parent.thread, name).at(view.thread.created_at).to_string());
                Speakers { first_message, ..Speakers::of(&view.thread, name) }
            }
            None => Speakers { until: Vec::new(), first_message: None, now: self.picked.borrow().as_ref().map(|(model, _)| name(&model.provider)).unwrap_or_default() },
        })
    }

    fn open_known(&self) -> Known {
        let open = self.open.get();
        let running = self.with_threads(|threads| threads.iter().any(|view| Some(view.thread.id) == open && view.turn_running));
        Known { speakers: self.speakers(), tasks: self.task_states(), running }
    }

    pub(super) fn share_known(&self) {
        let known = self.open.get().map(|thread| (thread, self.open_known()));
        *self.known_open.lock().unwrap() = known;
    }

    fn task_states(&self) -> HashMap<Id, SubagentState> {
        let Some(open) = self.open.get() else { return HashMap::new() };
        let tools = self.task_tools.borrow();
        self.with_threads(|threads| threads.iter()
            .filter_map(|view| {
                let link = view.thread.task.as_ref().filter(|link| link.parent == open)?;
                let state = if view.needs_user {
                    "needs the user"
                } else if view.state == ThreadState::Working {
                    "running"
                } else {
                    match link.ended {
                        Some(TaskEnd::Done) => "done",
                        Some(TaskEnd::Failed) => "failed",
                        Some(TaskEnd::Stopped) | None => "stopped",
                    }
                };
                let model = &view.thread.model.model;
                let provider = self.provider_name(&view.thread.provider);
                let agent = if model.is_empty() { provider } else { format!("{provider} · {model}") };
                let last_tool = tools.get(&view.thread.id).cloned().unwrap_or_default();
                Some((link.item?, SubagentState { state: state.into(), agent, last_tool }))
            })
            .collect())
    }

    // ---- Refreshing what is shown

    fn refresh_tasks(&self) {
        let tasks = self.task_states();
        let ops = self.view.borrow_mut().set_tasks(tasks);
        self.apply(ops);
    }

    fn refresh_speakers(&self) {
        let ops = self.view.borrow_mut().set_speakers(self.speakers());
        self.apply(ops);
    }

    /// The commands of the open thread's agent, asked for once in each project.
    fn refresh_commands(&self) {
        let provider = self.picked.borrow().as_ref().map(|(model, _)| model.provider.clone());
        let place = self.open_project().zip(provider);
        if let Some((project, provider)) = &place
            && self.slash_asked.borrow_mut().insert((*project, provider.clone()))
        {
            self.send(Command::ListCommands { project: *project, provider: Some(provider.clone()) });
        }
        let commands = place.and_then(|(project, provider)| {
            let known = self.slash.borrow();
            // An older computer doesn't say whose they are.
            known.get(&(project, Some(provider))).or_else(|| known.get(&(project, None))).cloned()
        });
        self.shown.commands.set(commands.unwrap_or_default());
    }

    fn refresh_background(&self) {
        let mut tasks = self.open.get().and_then(|thread| self.background.borrow().get(&thread).cloned()).unwrap_or_default();
        {
            let view = self.view.borrow();
            tasks.retain(|task| task.kind != "subagent" || task.item.is_none() || task.item != view.focus());
            for task in tasks.iter_mut().filter(|task| task.kind == "subagent") {
                if let Some(state) = task.item.and_then(|call| view.subagent(call)).filter(|state| state.state == "needs the user") {
                    task.state = state.state;
                }
            }
        }
        self.shown.background.set(tasks);
    }

    fn refresh_secrets(&self) {
        let asks = self.open.get().and_then(|thread| self.secrets.borrow().get(&thread).cloned()).unwrap_or_default();
        self.shown.secrets.set(asks);
    }

    /// The sidebar's rows from what the service last said and what is folded.
    pub fn refresh_sidebar(&self) {
        let profiles = self.profiles();
        let shown = self.shown_profile();
        let states = self.states.borrow();
        let kept = self.state.borrow();
        let rows = {
            let (projects, threads) = profiles::in_profile(&self.projects.borrow(), &self.threads.borrow(), &profiles, shown);
            let here = sidebar::Section { projects: &projects, threads: &threads, here: self.here(), machines: &self.other_machines(), said: &self.said() };
            let others: Vec<&ComputerState> = states.iter().collect();
            self.shown.filter.with_untracked(|filter| sidebar::sections(here, &others, &kept.shown, &profiles, shown, &kept.folds, filter))
        };
        sync_rows(self.shown.sidebar, rows, |row| row.id.clone());
        let mut waiting = profiles::waiting_by_profile(&self.projects.borrow(), &self.threads.borrow(), &profiles);
        // The paired computers' threads shown here, in whatever profile.
        let elsewhere: Vec<(&ThreadView, Option<Id>)> = states.iter().flat_map(|state| state.listed(&kept.shown, &profiles)).collect();
        for (_, profile) in elsewhere.iter().filter(|(view, _)| view.needs_user) {
            if let Some(profile) = profile {
                *waiting.entry(*profile).or_insert(0) += 1;
            }
        }
        // A notification that no longer says anything true goes.
        crate::zwin::notify::close_stale(|thread| self.thread(thread).map(|view| view.needs_user));
        let listed = profiles.iter().map(|profile| ProfileShown { id: profile.id, name: profile.name.clone(), waiting: waiting.get(&profile.id).copied().unwrap_or(0) }).collect();
        self.shown.profiles.set(listed);
        self.shown.profile.set(shown);
        let threads = self.threads.borrow();
        let all = || threads.iter().filter(|view| !view.is_task()).chain(elsewhere.iter().map(|(view, _)| *view));
        let working = all().filter(|view| view.state == ThreadState::Working).count() as u32;
        let waiting = all().filter(|view| view.needs_user).count() as u32;
        self.shown.counts.set((working, waiting));
        self.shown.quit_question.set(sidebar::quit_question(&threads, &self.machines.borrow()));
        drop(states);
        self.refresh_where();
    }

    /// What is shown of the open thread, from what is known of it.
    pub fn refresh_thread(&self) {
        let known = self.open.get().and_then(|id| self.thread(id));
        let origin = self.open_origin();
        let defaults = self.settings_of(&origin).map(|s| (s.default_model, s.default_permission_mode));
        self.shown.thread_providers.set(self.providers_of(&origin));
        let computer = self.of_computer(&origin, |state| state.name.clone()).unwrap_or_default();
        let mut shown = ThreadShown { computer, away: self.unreachable(&origin), ..ThreadShown::default() };
        let options = match (&known, self.open.get()) {
            (Some(view), _) => {
                self.new_in.set(None);
                shown.id = Some(view.thread.id);
                shown.state = match view.state {
                    ThreadState::Working => "working",
                    ThreadState::Active => "active",
                    ThreadState::Settled => "settled",
                }
                .into();
                shown.title = match self.view.borrow().focused().map(|call| &call.body) {
                    Some(ItemBody::ToolCall { title, .. }) => title.trim_start().lines().next().unwrap_or("").trim_end().to_string(),
                    _ => view.thread.title.clone(),
                };
                shown.project = Some(view.thread.project);
                shown.needs_user = view.needs_user;
                shown.context = view.thread.context.filter(|context| context.window > 0).map(|context| (context.used, context.window));
                shown.jobs = view.thread.pc_jobs.iter().filter(|job| !job.ended).cloned().collect();
                shown.jobs_running = view.jobs_running;
                Some((view.thread.model.clone(), view.thread.permission_mode))
            }
            (None, Some(id)) => {
                shown.id = Some(id);
                shown.title = "New thread".into();
                shown.project = self.new_in.get();
                shown.is_new = true;
                self.picked.borrow().clone().or(defaults)
            }
            (None, None) => defaults,
        };
        *self.picked.borrow_mut() = options.clone();
        self.shown.picked.set(options);
        let running = known.as_ref().is_some_and(|view| view.turn_running);
        let ops = self.view.borrow_mut().set_running(running);
        self.apply(ops);
        self.refresh_speakers();
        self.refresh_commands();
        // Who it is from, and whether it takes messages.
        let view = self.view.borrow();
        let read_only_provider = known.as_ref().is_some_and(|view| self.shown.thread_providers.with_untracked(|providers| !providers.is_empty() && !providers.iter().any(|known| known.id == view.thread.provider)));
        match (view.focused(), &known) {
            (Some(call), Some(thread)) => {
                let agent = self.speakers().at(call.created_at).to_string();
                shown.subagent_of = thread.thread.title.clone();
                shown.subagent_agent = agent.clone();
                shown.read_only = format!("This subagent belongs to {agent}'s conversation; write to {} instead.", thread.thread.title);
            }
            (None, Some(thread)) => {
                if let Some(task) = &thread.thread.task {
                    shown.subagent_of = self.thread(task.parent).map(|parent| parent.thread.title).unwrap_or_default();
                    shown.subagent_agent = self.provider_name(&thread.thread.provider);
                    shown.is_task = true;
                }
                if read_only_provider {
                    shown.read_only = "Imported from T3 Code; Kapelle can't carry on Codex chats yet".into();
                }
            }
            _ => {}
        }
        drop(view);
        // The machine it works on, when it is another.
        let project = shown.project.and_then(|project| self.project(project));
        let (here, mut others) = self.machines_of(&origin);
        match project.as_ref().map(|project| places::place(project.machine, here, &others)) {
            Some(places::Place::On(machine)) => {
                shown.machine = machine.name.clone();
                shown.machine_away = places::machine_away(machine);
                shown.elsewhere = true;
            }
            Some(places::Place::Unknown) => {
                shown.machine = places::UNKNOWN_MACHINE.to_owned();
                shown.machine_away = true;
                shown.elsewhere = true;
            }
            // Its agent's own computer, by the name it has here.
            // With jobs there from before its screen was turned off, too.
            Some(places::Place::Here) if project.is_some_and(|project| project.screen) || !shown.jobs.is_empty() => {
                shown.machine = if shown.computer.is_empty() { OWN_MACHINE.to_owned() } else { shown.computer.clone() };
                if let Some(own) = self.own_machine_of(&origin) {
                    let own = MachineView { name: shown.machine.clone(), ..own };
                    shown.machine_away = places::machine_away(&own);
                    others.push(own);
                }
            }
            _ => {}
        }
        let tools = !shown.machine.is_empty();
        let reviews = self.shown.picked.with_untracked(|picked| {
            let provider = picked.as_ref().map(|(model, _)| model.provider.clone())?;
            self.shown.thread_providers.with_untracked(|providers| providers.iter().find(|known| known.id == provider).map(|known| known.reviews_edits && (known.reviews_everywhere || !tools)))
        });
        self.shown.review.set((reviews == Some(true) && shown.id.is_some() && shown.read_only.is_empty()).then(|| match &known {
            Some(view) => view.thread.review_edits,
            None => shown.id.is_some_and(|thread| self.review_new.borrow().get(&thread) == Some(&true)),
        }));
        let title = shown.project.and_then(|project| self.project(project)).map(|project| project.title).unwrap_or_default();
        shown.runs_at = runs_at(&title, &shown.computer, if shown.elsewhere { &shown.machine } else { "" });
        shown.machine_there = if shown.elsewhere { shown.machine.clone() } else { OWN_MACHINE.to_owned() };
        self.shown.thread_machines.set(others);
        self.shown.thread.set(shown);
    }

    // ---- The chat's rows

    /// Replaces the chat's rows with the view's.
    fn reset_chat(&self) {
        let rows = self.view.borrow().rows();
        self.shown.chat.replace(rows);
    }

    /// Makes the changes to the chat's rows that the view worked out.
    fn apply(&self, ops: Vec<RowOp>) {
        let chat = self.shown.chat;
        for op in ops {
            match op {
                RowOp::Set(at, row) => chat.set(at, row),
                RowOp::Insert(at, row) => chat.insert(at, row),
                RowOp::Remove(at) => chat.remove(at),
            }
        }
    }

    /// Opens or closes a tool call or reasoning.
    pub fn toggle_row(&self, item: &str) {
        if let Some(item) = id(item) {
            let ops = self.view.borrow_mut().toggle(item);
            self.apply(ops);
        }
    }

    /// Opens every tool call of the thread shown: for pictures.
    pub fn open_calls(&self) {
        use kapelle_core::window::chat::RowKind;
        let calls: Vec<String> = self.view.borrow().shown_rows().iter().filter(|row| row.kind == RowKind::Tool && row.openable && !row.open).map(|row| row.item.clone()).collect();
        calls.iter().for_each(|item| self.toggle_row(item));
    }

    /// Shows all of a tool's output.
    pub fn show_all(&self, item: &str) {
        if let Some(item) = id(item) {
            let ops = self.view.borrow_mut().show_all(item);
            self.apply(ops);
        }
    }

    /// The view of the chat's row `at` was made, as it came near what shows: one of the first
    /// asks for those before them.
    ///
    /// As rows are put in above, the list first makes those near where the view was, the new
    /// first among them, and only then moves the view along with what it showed. Those say
    /// nothing of where the user is: they are made anew once that is over (`settled`), when they
    /// do.
    pub fn row_made(&self, at: usize) {
        if at >= NEAR_FIRST {
            return;
        }
        if self.settling.get() {
            self.first_made.set(true);
        } else if at == 0
            && let Some(row) = self.held_at.take()
        {
            // The view was at the very start, where a list doesn't hold it: it is at the start
            // of the new rows. Back to where it was.
            let n = self.shown.scroll_to.get_untracked().0 + 1;
            self.shown.scroll_to.set((n, row, 0.0));
            self.first_made.set(true);
            self.settle(None);
        } else if self.view.borrow().focus().is_none() {
            self.read_earlier();
        }
    }

    /// Rows are being put in above the first, which is row `held_at` then: until they have their
    /// places, what is made of them asks for nothing.
    fn settle(&self, held_at: Option<usize>) {
        self.settling.set(true);
        if let Some(win) = self.this.borrow().upgrade() {
            let _ = zax::reactive::timeout(SETTLE, move || win.settled(held_at));
        }
    }

    /// They have their places. The first of them, made meanwhile, are made anew, so that they say
    /// when they come near again; and if the very first is at once, the view wasn't held.
    fn settled(&self, held_at: Option<usize>) {
        self.settling.set(false);
        let chat = self.shown.chat;
        if !self.first_made.take() || !self.view.borrow().earlier() {
            return;
        }
        for at in [NEAR_FIRST - 1, 0].into_iter().filter(|at| *at < chat.len_untracked()) {
            let row = chat.get_untracked(at);
            chat.remove(at);
            chat.insert(at, row);
        }
        // Only when they fill more than what is near the view: else the first is near anyway.
        self.held_at.set(held_at.filter(|rows| *rows > NEAR_FIRST));
        if let Some(win) = self.this.borrow().upgrade() {
            let _ = zax::reactive::timeout(SETTLE, move || win.held_at.set(None));
        }
    }

    /// Asks for the rows before the first, once at a time.
    fn read_earlier(&self) {
        let Some(thread) = self.open.get() else { return };
        let before = {
            let view = self.view.borrow();
            view.first().filter(|_| view.earlier())
        };
        let Some(before) = before.filter(|_| self.reading_earlier.get().is_none()) else { return };
        self.reading_earlier.set(Some((thread, before)));
        self.send(Command::ReadItems { thread, before: Some(before), rows: ROWS });
    }

    /// Reads back until `item` is there (`reveal`, an approval's).
    fn read_until(&self, item: Id) {
        self.wanted_item.set(Some(item));
        self.read_what_is_wanted();
    }

    /// Goes to `item` of the open thread: at once if its rows are there (`was_open`), else when
    /// they come.
    pub(super) fn go_to(&self, item: Id, was_open: bool) {
        self.wanted_item.set(Some(item));
        if was_open && self.view.borrow().first().is_some() {
            self.read_what_is_wanted();
        }
    }

    /// Reads back while something isn't there that must be: the item looked for, or what the
    /// thread waits for the user with.
    fn read_what_is_wanted(&self) {
        let (found, more, asks) = {
            let view = self.view.borrow();
            (self.wanted_item.get().filter(|item| view.knows(*item)), view.earlier(), view.asks())
        };
        if let Some(item) = found {
            self.wanted_item.set(None);
            self.reveal(&item.to_string());
        } else if !more {
            self.wanted_item.set(None);
        }
        // A secret it asks for, and what a task of it waits with, aren't among its rows.
        let waits = || {
            let Some(open) = self.open.get() else { return false };
            let by_task = || self.with_threads(|threads| threads.iter().any(|view| view.needs_user && view.thread.task.as_ref().is_some_and(|task| task.parent == open)));
            self.thread(open).is_some_and(|view| view.needs_user) && !self.secrets.borrow().contains_key(&open) && !by_task()
        };
        if more && (self.wanted_item.get().is_some() || !asks && waits()) {
            self.read_earlier();
        }
    }

    // ---- Threads

    /// Shows a thread: its rows come when the service has read it.
    pub fn open_thread(&self, thread: Id) {
        let origin = self.router.borrow().thread(thread);
        self.router.borrow_mut().opened(thread, origin);
        self.back.set(None);
        self.focus_when_open.set(None);
        self.new_in.set(None);
        *self.picked.borrow_mut() = None;
        let origin = self.router.borrow().thread(thread);
        let before = self.open_origin.replace(origin.clone());
        // Each computer sends its open thread's items: the one left is told that none is.
        if before != origin && self.open.get().is_some() {
            self.send_to(&before, Command::CloseThread);
        }
        self.open.set(Some(thread));
        *self.view.borrow_mut() = ChatView::new("");
        self.reset_chat();
        self.close_editors();
        self.refresh_thread();
        self.refresh_background();
        self.refresh_secrets();
        self.share_known();
        self.reading_earlier.set(None);
        self.wanted_item.set(None);
        self.send(Command::OpenThreadEnd { thread, rows: ROWS });
        crate::zwin::notify::unnotify(thread);
    }

    /// Opens `thread`, a task of the open one or the one that is a task of, from the same computer.
    fn open_beside(&self, thread: Id) {
        let origin = self.open_origin();
        self.router.borrow_mut().opened(thread, origin);
        self.open_thread(thread);
    }

    /// The user picked `thread` in the section of `origin` in the sidebar: it is shown itself, not
    /// one of its subagents.
    pub fn pick_thread(&self, origin: Origin, thread: Id) {
        if self.open.get() != Some(thread) || self.open_origin() != origin {
            self.router.borrow_mut().opened(thread, origin);
            return self.open_thread(thread);
        }
        self.back.set(None);
        if self.view.borrow_mut().set_focus(None) {
            self.focus_changed();
        }
    }

    /// Shows no thread.
    pub fn close_thread(&self) {
        self.open.set(None);
        self.back.set(None);
        self.focus_when_open.set(None);
        self.new_in.set(None);
        *self.view.borrow_mut() = ChatView::new("");
        self.reset_chat();
        self.refresh_thread();
        self.share_known();
        self.send(Command::CloseThread);
        if self.open_origin.replace(Origin::Here) != Origin::Here {
            self.refresh_thread();
        }
    }

    /// An empty chat in a project; the thread is made by its first message.
    pub fn new_thread(&self, project: Id) {
        let key = match self.shown_profile() {
            Some(profile) if self.scratch.get() == Some(project) => profile,
            _ => project,
        };
        let thread = self.new_threads.borrow_mut().for_project(key, |thread| self.exists(thread));
        self.router.borrow_mut().expect(thread, project);
        self.open_thread(thread);
        self.new_in.set(Some(project));
        self.refresh_thread();
    }

    /// How many threads a project has, for the question before removing it: those the sidebar
    /// shows, its tasks going with their parents.
    pub fn threads_in(&self, project: Id) -> usize {
        let origin = self.router.borrow().project(project);
        self.with(&origin, |_, threads| threads.iter().filter(|view| view.thread.project == project && !view.is_task()).count())
    }

    pub fn new_scratch_chat(&self) {
        if let Some(scratch) = self.scratch.get() {
            self.new_thread(scratch);
        }
    }

    /// Deletes `thread`, the one that `origin` has.
    pub fn delete_thread(&self, origin: &Origin, thread: Id) {
        let away = self.not_connected(origin);
        if !away.is_empty() {
            return self.set_problem(away);
        }
        if self.open.get() == Some(thread) && self.open_origin() == *origin {
            self.close_thread();
        }
        self.send_as(origin.clone(), Command::DeleteThread { thread });
        self.removed.borrow_mut().push(Removed { origin: origin.clone(), project: None, threads: vec![thread] });
    }

    /// Removes `project` and its threads, and what was typed for them.
    pub fn remove_project(&self, project: Id) {
        let origin = self.router.borrow().project(project);
        let away = self.not_connected(&origin);
        if !away.is_empty() {
            return self.set_problem(away);
        }
        let threads = self.with(&origin, |_, threads| threads.iter().filter(|view| view.thread.project == project).map(|view| view.thread.id).collect());
        self.send_as(origin.clone(), Command::RemoveProject { project });
        self.removed.borrow_mut().push(Removed { origin, project: Some(project), threads });
    }

    /// `origin` said what it has: the drafts of what was removed there go, once it is gone. Until
    /// then it may be refused, and they stay.
    pub(super) fn forget_removed(&self, origin: &Origin) {
        let gone: Vec<Removed> = {
            let mut removed = self.removed.borrow_mut();
            let is_gone = |removed: &mut Removed| {
                removed.origin == *origin
                    && self.with(origin, |projects, threads| match removed.project {
                        Some(project) => !projects.iter().any(|known| known.id == project),
                        None => !threads.iter().any(|view| removed.threads.contains(&view.thread.id)),
                    })
            };
            removed.extract_if(.., is_gone).collect()
        };
        for Removed { project, mut threads, .. } in gone {
            // Its new thread, which nobody else knows of.
            threads.extend(project.and_then(|project| self.new_threads.borrow_mut().by_project.remove(&project)));
            if self.open.get().is_some_and(|open| threads.contains(&open)) {
                self.close_thread();
            }
            threads.into_iter().for_each(|thread| self.forget_draft(thread));
        }
    }

    /// `origin` refused something: what was to be removed there may stay for good.
    pub(super) fn keep_removed(&self, origin: &Origin) {
        self.removed.borrow_mut().retain(|removed| removed.origin != *origin);
    }

    /// A message to `thread` came back while another is shown: it is `thread`'s draft again, before
    /// what was typed for it since.
    fn return_draft(&self, thread: Id, text: String, images: Vec<PastedImage>, files: Vec<AttachedFile>) {
        let Draft { text: since, images: more_images, files: more_files } = self.draft(thread);
        let text = [text, since].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n");
        self.keep_draft_text(thread, &text);
        self.keep_draft_held(thread, images.into_iter().chain(more_images).collect(), files.into_iter().chain(more_files).collect());
        self.save_drafts();
    }

    fn shown_place(&self) -> Option<Back> {
        Some(Back { thread: self.open.get()?, focus: self.view.borrow().focus() })
    }

    /// Shows the subagent the open thread's call `item` started: the task's thread if it was a
    /// Kapelle task, else its view in the thread.
    pub fn open_subagent(&self, item: &str) {
        let Some(item) = id(item) else { return };
        let Some(here) = self.shown_place() else { return };
        let task = self.with_threads(|threads| threads.iter().find(|view| view.thread.task.as_ref().is_some_and(|task| task.parent == here.thread && task.item == Some(item))).map(|view| view.thread.id));
        if let Some(task) = task {
            self.open_beside(task);
            self.back.set(Some(here));
            return;
        }
        if here.focus == Some(item) || !self.view.borrow_mut().set_focus(Some(item)) {
            return;
        }
        self.back.set(Some(here));
        self.focus_changed();
    }

    /// Whether there is somewhere to go back to: a subagent or a task is shown.
    pub fn can_go_back(&self) -> bool {
        self.shown.thread.with(|shown| !shown.subagent_of.is_empty())
    }

    /// Leaves a subagent's view.
    pub fn go_back(&self) {
        let Some(here) = self.shown_place() else { return };
        let kept = self.back.take().filter(|back| back.thread == here.thread || self.exists(back.thread));
        let parent = || {
            let task = self.thread(here.thread)?.thread.task?;
            self.exists(task.parent).then_some(Back { thread: task.parent, focus: None })
        };
        let Some(back) = kept.or_else(|| here.focus.map(|_| Back { thread: here.thread, focus: None })).or_else(parent) else { return };
        if back.thread != here.thread {
            self.open_beside(back.thread);
            self.focus_when_open.set(back.focus);
            return;
        }
        if self.view.borrow_mut().set_focus(back.focus) {
            self.focus_changed();
            // Back from a subagent's view: its row, in the middle.
            if let Some(sub) = here.focus {
                self.scroll_chat_to(sub, 0.5);
            }
        }
    }

    /// Asks `question` in a dialog over the window before doing what it says.
    pub fn ask(&self, question: super::dialogs::Ask) {
        self.shown.ask.set(Some(Rc::new(question)));
    }

    /// Asks the chat to bring `item`'s row into view, `align` saying where.
    pub fn scroll_chat_to(&self, item: Id, align: f32) {
        let Some(at) = self.view.borrow().row_of(item) else { return };
        let n = self.shown.scroll_to.get_untracked().0 + 1;
        self.shown.scroll_to.set((n, at, align));
    }

    /// What the row of a tool call offers to copy: what the tool was given or answered, as JSON.
    pub fn call_json(&self, item: &str, which: kapelle_core::window::chat::Copy) -> Option<String> {
        self.view.borrow().json_of(id(item)?, which)
    }

    /// A message's Markdown, for copying; none for anything else.
    pub fn message_markdown(&self, item: &str) -> Option<String> {
        self.view.borrow().markdown_of(id(item)?)
    }

    fn focus_changed(&self) {
        self.reset_chat();
        self.refresh_thread();
        self.refresh_background();
    }

    // ---- Sending

    /// Hands `what` to the composer.
    fn fill_composer(&self, what: ToComposer) {
        let handler = self.to_composer.borrow().clone();
        if let Some(handler) = handler {
            handler(what);
        }
    }

    /// Puts `text` at the end of what the composer holds, on a line of its own.
    pub fn append(&self, text: String) {
        self.fill_composer(ToComposer::Append(text));
    }

    /// Puts a passage quoted from a file after what the composer holds, a blank line before it.
    pub fn append_quote(&self, quote: String) {
        self.fill_composer(ToComposer::Quote(quote));
    }

    /// `thread`'s notification was clicked: if it is the one shown, the keyboard goes to the first
    /// secret it asks for, if it does, even over a draft; the user comes to answer it.
    pub fn answer_notified(&self, thread: Id) {
        if self.open.get() == Some(thread) {
            self.fill_composer(ToComposer::AnswerSecret);
        }
    }

    /// Images and files join the composer's message; `problem` says what couldn't.
    pub fn attach(&self, images: Vec<PastedImage>, files: Vec<AttachedFile>, problem: String) {
        let n = self.shown.attached.with_untracked(|attached| attached.n) + 1;
        self.shown.attached.set(Attached { n, images, files, problem });
    }

    /// The user's message for the open thread, with the images and files it holds. A command
    /// Kapelle carries out itself (`/model`, `/effort`, `/clear`, `/rename`) is carried out
    /// instead. `Err`: why it wasn't sent.
    pub fn send_message(&self, text: String, images: Vec<PastedImage>, files: Vec<AttachedFile>) -> Result<(), String> {
        let Some(thread) = self.open.get() else { return Err("Open a thread first.".into()) };
        let reason = self.shown.thread.with_untracked(|shown| shown.read_only.clone());
        if !reason.is_empty() {
            return Err(reason);
        }
        let away = self.unreachable(&self.open_origin());
        if !away.is_empty() {
            return Err(away);
        }
        if let Some(local) = local_command(&text) {
            if !images.is_empty() || !files.is_empty() {
                let command = text.split_whitespace().next().unwrap_or_default();
                let what = if files.is_empty() { "Images" } else { "Attached files" };
                return Err(format!("{what} can't go with {command}."));
            }
            return self.run_local(thread, local);
        }
        let project = self.open_project();
        let picked = self.picked.borrow().clone();
        match (project, picked) {
            (Some(project), Some((model, permission_mode))) => {
                let profile = self.shown_profile();
                // With its first message, not when it is switched: the service keeps nothing of a
                // chat that has none.
                if !self.exists(thread) && let Some(&on) = self.review_new.borrow().get(&thread) {
                    self.send(Command::SetReviewEdits { thread, on });
                }
                self.send(Command::Send { thread, project, text, images, files, model, permission_mode, profile });
                Ok(())
            }
            _ => Err("Kapelle isn't ready yet.".into()),
        }
    }

    fn run_local(&self, thread: Id, local: Local) -> Result<(), String> {
        let picked = self.picked.borrow().clone();
        let exists = self.exists(thread);
        match local {
            Local::Model(name) | Local::Effort(name) if name.is_empty() => {
                self.shown.picker_asked.update(|n| *n += 1);
                Ok(())
            }
            Local::Model(name) => {
                let Some((current, mode)) = picked else { return Err("Kapelle isn't ready yet.".into()) };
                let wanted = name.to_lowercase();
                let found = self.shown.thread_providers.with_untracked(|providers| {
                    providers
                        .iter()
                        .filter(|provider| provider.id == current.provider)
                        .flat_map(|provider| &provider.models)
                        .find(|model| model.id.to_lowercase() == wanted || model.name.to_lowercase() == wanted)
                        .cloned()
                });
                let Some(model) = found else { return Err(format!("There is no model called “{name}”.")) };
                let options = model
                    .options
                    .iter()
                    .filter_map(|option| {
                        let now = current.options.get(&option.id).filter(|value| option.values.contains(value));
                        now.or(option.default.as_ref()).or(option.values.first()).map(|value| (option.id.clone(), value.clone()))
                    })
                    .collect();
                self.pick(ModelChoice { provider: current.provider.clone(), model: model.id.clone(), options }, mode);
                Ok(())
            }
            Local::Effort(level) => {
                let Some((mut current, mode)) = picked else { return Err("Kapelle isn't ready yet.".into()) };
                let option = self.shown.thread_providers.with_untracked(|providers| {
                    providers
                        .iter()
                        .filter(|provider| provider.id == current.provider)
                        .flat_map(|provider| &provider.models)
                        .find(|model| model.id == current.model)
                        .and_then(|model| model.options.iter().find(|option| option.id == "effort"))
                        .cloned()
                });
                let Some(option) = option else { return Err("This model has no effort to set.".into()) };
                let Some(value) = option.values.iter().find(|value| value.eq_ignore_ascii_case(&level)) else {
                    return Err(format!("The effort can be {}.", option.values.join(", ")));
                };
                current.options.insert("effort".into(), value.clone());
                self.pick(current, mode);
                Ok(())
            }
            Local::Clear => match self.open_project() {
                Some(project) => {
                    self.new_thread(project);
                    Ok(())
                }
                None => Err("This thread has no project.".into()),
            },
            Local::Rename(title) if title.is_empty() => Err("Say the new name after /rename.".into()),
            Local::Rename(_) if !exists => Err("A thread can be renamed once it has a message.".into()),
            Local::Rename(title) => {
                self.send(Command::RenameThread { thread, title });
                Ok(())
            }
        }
    }

    /// The model and mode for the open thread's next message.
    pub fn pick(&self, model: ModelChoice, permission_mode: PermissionMode) {
        *self.picked.borrow_mut() = Some((model.clone(), permission_mode));
        self.shown.picked.set(Some((model.clone(), permission_mode)));
        let exists = self.open.get().filter(|thread| self.exists(*thread));
        if let Some(thread) = exists {
            self.send(Command::SetThreadOptions { thread, model, permission_mode });
        } else {
            self.refresh_thread();
        }
    }

    pub fn stop(&self) {
        if let Some(thread) = self.open.get() {
            self.send(Command::Stop { thread });
        }
    }

    /// Shows the open thread's task `task` (its thread); back leads to what is shown now.
    pub fn open_task(&self, task: &str) {
        let Some(task) = id(task) else { return };
        let Some(here) = self.shown_place() else { return };
        let ours = self.with_threads(|threads| threads.iter().any(|view| view.thread.id == task && view.thread.task.as_ref().is_some_and(|link| link.parent == here.thread)));
        if ours {
            self.open_beside(task);
            self.back.set(Some(here));
        }
    }

    /// Shows `item`'s row, opened: in the thread's view or a subagent's of it, wherever it is (a
    /// command in the strip of running work may be a subagent's); back leads to what is shown
    /// now. (Scrolling the chat to it is the chat's.)
    pub fn reveal(&self, item: &str) {
        let Some(item) = id(item) else { return };
        // Further back than what was read of the thread.
        let missing = {
            let view = self.view.borrow();
            !view.knows(item) && view.earlier()
        };
        if missing {
            return self.read_until(item);
        }
        let place = if self.view.borrow().row_of(item).is_some() { None } else { self.view.borrow().focus_of(item) };
        if let Some(place) = place {
            let here = self.shown_place();
            if self.view.borrow_mut().set_focus(place) {
                self.back.set(if place.is_some() { here } else { None });
                self.focus_changed();
            }
        }
        let ops = self.view.borrow_mut().expand(item);
        self.apply(ops);
        // A message is read from its beginning, and may be higher than the window.
        let message = self.view.borrow().markdown_of(item).is_some();
        self.scroll_chat_to(item, if message { 0.0 } else { 0.5 });
    }

    /// Stops a Kapelle task of the open thread's (its thread `task`).
    pub fn stop_task(&self, task: &str) {
        let Some(task) = id(task) else { return };
        let open = self.open.get();
        let ours = self.with_threads(|threads| threads.iter().any(|view| view.thread.id == task && view.thread.task.as_ref().is_some_and(|link| Some(link.parent) == open)));
        if ours {
            self.send(Command::Stop { thread: task });
        }
    }

    /// Restarts the service this window is onto as the program now on disk: at once (the window
    /// says so until it is back), or once no thread works.
    pub fn restart_service(&self, when_idle: bool) {
        if !when_idle {
            self.restarting.set(true);
            self.shown.outdated.set(None);
            self.shown.service.set("Kapelle is restarting…".into());
        }
        self.send(Command::StopService { restart: true, when_idle });
    }

    pub fn answer_approval(&self, item: &str, allow: bool) {
        if let (Some(thread), Some(item)) = (self.open.get(), id(item)) {
            self.send(Command::AnswerApproval { thread, item, allow });
        }
    }

    pub fn answer_question(&self, item: &str, answers: std::collections::BTreeMap<String, Vec<String>>) {
        if let (Some(thread), Some(item)) = (self.open.get(), id(item)) {
            self.send(Command::AnswerQuestion { thread, item, answers });
        }
    }

    pub fn send_queued_now(&self, queued: &str) {
        if let (Some(thread), Some(queued)) = (self.open.get(), id(queued)) {
            self.send(Command::SendQueuedNow { thread, queued });
        }
    }

    pub fn remove_queued(&self, queued: &str) {
        if let (Some(thread), Some(queued)) = (self.open.get(), id(queued)) {
            self.send(Command::RemoveQueued { thread, queued });
        }
    }

    /// Takes a waiting message out of the queue and gives its text, for editing.
    pub fn take_queued(&self, queued: &str) -> String {
        let text = self.view.borrow().shown_rows().iter().rev().find(|row| row.kind == RowKind::Queued && row.item == queued).map(|row| row.text.clone()).unwrap_or_default();
        self.remove_queued(queued);
        text
    }

    pub fn give_secret(&self, ask: &str, value: String) {
        if let (Some(thread), Some(ask)) = (self.open.get(), id(ask)) {
            self.send(Command::GiveSecret { thread, ask, value: kapelle_core::secrets::Secret(value) });
        }
    }

    pub fn refuse_secret(&self, ask: &str) {
        if let (Some(thread), Some(ask)) = (self.open.get(), id(ask)) {
            self.send(Command::RefuseSecret { thread, ask });
        }
    }

    /// What was typed and attached for `thread` and not sent.
    pub fn draft(&self, thread: Id) -> Draft {
        self.drafts.borrow_mut().get(thread)
    }

    pub fn keep_draft_text(&self, thread: Id, text: &str) {
        self.drafts.borrow_mut().keep_text(thread, self.new_under(thread), text);
    }

    pub fn keep_draft_held(&self, thread: Id, images: Vec<PastedImage>, files: Vec<AttachedFile>) {
        self.drafts.borrow_mut().keep_held(thread, self.new_under(thread), images, files);
    }

    /// `thread` was sent to, or is gone.
    pub fn forget_draft(&self, thread: Id) {
        self.drafts.borrow_mut().forget(thread);
    }

    /// Writes the drafts changed to the disk.
    pub fn save_drafts(&self) {
        self.drafts.borrow_mut().save();
    }

    /// What `thread` is kept under among the new threads, if it is one.
    fn new_under(&self, thread: Id) -> Option<Id> {
        let new = self.new_threads.borrow();
        new.by_project.iter().find(|(_, new)| **new == thread).map(|(under, _)| *under).filter(|_| !self.exists(thread))
    }

    // ---- Files, machines, jobs

    /// Asks for a file for the reader: the one `target` means in the open thread's project. The
    /// reader shows once it is read.
    pub fn read_file(&self, target: String) {
        let Some(project) = self.open_project() else { return };
        let open = self.open.get();
        let own = open.is_some_and(|open| self.thread(open).is_some_and(|view| view.thread.folder.is_some()));
        let request = Id::new();
        *self.reading.borrow_mut() = Some((request, project, target.clone()));
        self.send(Command::ReadFile { request, project, thread: open.filter(|_| own), target });
    }

    /// The files of the open thread's folder, to be named in a message, as last listed; asked for
    /// when they aren't known, and as a word is `begun` once they are `FILES_KEPT` old.
    pub fn files(&self, begun: bool) -> Option<Rc<Vec<String>>> {
        let place = self.picture_place()?;
        // A scratch chat not sent to yet has no folder; the one it will be in holds the others'.
        if self.shown.thread.with_untracked(|shown| shown.is_new) && self.project(place.0).is_some_and(|project| project.scratch) {
            return None;
        }
        let asked = self.files_asked.get().filter(|(_, of, _)| *of == place).map(|(_, _, at)| at.elapsed());
        if asked.is_none_or(|ago| begun && ago > FILES_KEPT) {
            let request = Id::new();
            self.files_asked.set(Some((request, place, std::time::Instant::now())));
            self.send(Command::ListFiles { request, project: place.0, thread: place.1 });
        }
        self.shown.files.with(|listed| listed.as_ref().filter(|(of, _)| *of == place).map(|(_, paths)| paths.clone()))
    }

    /// Where the open thread's pictures are read: its project, and the thread if it has a folder
    /// of its own.
    fn picture_place(&self) -> Option<FilesPlace> {
        let project = self.open_project()?;
        let open = self.open.get();
        let own = open.is_some_and(|open| self.thread(open).is_some_and(|view| view.thread.folder.is_some()));
        Some((project, open.filter(|_| own)))
    }

    /// The open thread's picture `target` (as its Markdown wrote it): asked for the first time
    /// it is wanted, `Shown::pictures` telling when it comes.
    pub fn picture(&self, target: &str) -> Picture {
        let Some(place) = self.picture_place() else { return Picture::Problem("has no project".into()) };
        let key = (place, target.to_string());
        if let Some(known) = self.images.borrow().get(&key) {
            return known.clone();
        }
        self.images.borrow_mut().insert(key, Picture::Asked);
        self.send(Command::ReadImage { project: place.0, thread: place.1, target: target.to_string() });
        Picture::Asked
    }

    /// Reads the reader's file again.
    pub fn reload_file(&self) {
        let target = self.reading.borrow().as_ref().map(|(_, _, target)| target.clone());
        if let Some(target) = target {
            self.read_file(target);
        }
    }

    /// Runs a machine's Test (`Shown::tests` has what it found).
    pub fn test_machine(&self, name: String) {
        self.shown.tests.update(|tests| {
            tests.insert(name.clone(), None);
        });
        self.send(Command::TestMachine { name });
    }

    /// Shows the output of the open thread's job `job` (`Shown::job_outputs`), or stops showing it.
    pub fn watch_job(&self, job: Id, watch: bool) {
        let Some(thread) = self.open.get() else { return };
        self.shown.job_outputs.update(|shown| {
            if watch {
                shown.insert(job, String::new());
            } else {
                shown.remove(&job);
            }
        });
        self.send(Command::WatchJob { thread, job, watch });
    }

    /// Asks for a folder on this computer (Plasma's dialog, else GTK's): `folder_was_picked`.
    pub fn pick_local_folder(&self) {
        let Some(sender) = self.folder_picked.borrow().clone() else { return };
        std::thread::spawn(move || {
            let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
            let asked = std::process::Command::new("kdialog")
                .args(["--title", "Add a project", "--getexistingdirectory", &home])
                .output()
                .or_else(|_| std::process::Command::new("zenity").args(["--file-selection", "--directory", "--title=Add a project"]).output());
            match asked {
                Ok(out) if out.status.success() => {
                    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    if !path.is_empty() {
                        sender.send(PathBuf::from(path));
                    }
                }
                Ok(_) => {}
                Err(err) => log::warn!("couldn't ask for a folder (neither kdialog nor zenity ran): {err}"),
            }
        });
    }

    /// A folder picked on this computer: it goes in the Add project page's field, or, picked
    /// without that page, becomes a project of the profile shown.
    pub fn folder_was_picked(&self, path: PathBuf) {
        if self.shown.page.with_untracked(|page| matches!(page, Page::AddProject { .. } | Page::WhereItRuns { .. })) {
            let n = self.shown.folder_chosen.with_untracked(|(n, _)| n + 1);
            return self.shown.folder_chosen.set((n, path.to_string_lossy().into_owned()));
        }
        self.send(Command::AddProject { path, profile: self.shown_profile(), machine: None, screen: false });
    }

    /// The window shows `page` in place of the chat.
    pub fn show_page(&self, page: Page) {
        if matches!(page, Page::Computers | Page::AddProject { .. } | Page::WhereItRuns { .. }) {
            self.send(Command::CheckComputers);
        }
        let before = self.shown.page.get_untracked();
        if before != page {
            *self.adding.borrow_mut() = None;
            *self.page_back.borrow_mut() = None;
            *self.came_from.borrow_mut() = before;
        }
        self.shown.page.set(page);
        // A page about a computer connects to it while it shows.
        self.sync_computers();
    }

    /// The page shown before this one.
    pub fn came_from(&self) -> Page {
        self.came_from.borrow().clone()
    }

    /// Back from the page shown (Esc, its head's button): what the page says, else the chat.
    pub fn leave_page(&self) {
        let hook = self.page_back.borrow().clone();
        if hook.is_some_and(|hook| hook()) {
            return;
        }
        self.show_page(Page::Chat);
    }

    // ---- The sidebar

    /// Folds or unfolds a project (`project:<id>`) or a project's "Settled" group
    /// (`settled:<id>`). Not while filtering.
    pub fn toggle_fold(&self, row: &str) {
        if self.shown.filter.with_untracked(|filter| !filter.trim().is_empty()) {
            return;
        }
        let Some((what, project)) = row.split_once(':').and_then(|(what, project)| Some((what, id(project)?))) else { return };
        {
            let mut state = self.state.borrow_mut();
            let set = match what {
                "project" => &mut state.folds.closed_projects,
                "settled" => &mut state.folds.open_settled,
                _ => return,
            };
            if !set.remove(&project) {
                set.insert(project);
            }
        }
        self.save_state();
        self.refresh_sidebar();
    }

    /// Plasma's current activity is `activity` now: its profile, if one is tied to it, is shown.
    /// Heard before the profiles are known, it is shown once they are.
    pub fn activity_changed(&self, activity: String) {
        let profile = profiles::for_activity(&self.profiles(), &activity);
        *self.activity.borrow_mut() = Some(activity);
        if self.settings.borrow().is_some() && !self.threads.borrow().is_empty() {
            self.activity_applied.set(true);
        }
        if let Some(profile) = profile {
            self.show_profile(profile);
        }
    }

    /// The profile of the activity heard at start, once the profiles and threads are known.
    fn apply_start_activity(&self) {
        if self.activity_applied.get() || self.settings.borrow().is_none() || self.threads.borrow().is_empty() {
            return;
        }
        self.activity_applied.set(true);
        // Taken out first: `activity_changed` sets it again.
        let activity = self.activity.borrow().clone();
        if let Some(activity) = activity {
            self.activity_changed(activity);
        }
    }

    /// Folds an agent's limits in the usage meter to one line, or opens them.
    pub fn fold_usage(&self, provider: &str, folded: bool) {
        {
            let mut state = self.state.borrow_mut();
            if folded {
                state.folded_usage.insert(provider.to_string());
            } else {
                state.folded_usage.remove(provider);
            }
            self.shown.folded_usage.set(state.folded_usage.clone());
        }
        self.save_state();
    }

    /// Whether the window is narrow: the sidebar is a drawer.
    pub fn is_narrow(&self) -> bool {
        self.narrow.borrow().as_ref().is_some_and(|narrow| zax::reactive::untrack(|| narrow()))
    }

    /// The line saying the service keeps running was put away: for good.
    pub fn service_note_seen(&self) {
        self.shown.service_note.set(false);
        self.state.borrow_mut().service_note_seen = true;
        self.save_state();
    }

    /// The sidebar was dragged to `width` (logical pixels): kept for the next start.
    pub fn set_sidebar_width(&self, width: f32) {
        let width = width.round().max(1.0);
        self.shown.sidebar_width.set(width);
        if self.state.borrow().sidebar_width != Some(width as u32) {
            self.state.borrow_mut().sidebar_width = Some(width as u32);
            self.save_state();
        }
    }

    pub fn set_sidebar_hidden(&self, hidden: bool) {
        self.shown.sidebar_hidden.set(hidden);
        self.state.borrow_mut().sidebar_hidden = hidden;
        self.save_state();
    }

    pub fn set_use_plasma_colors(&self, use_plasma: bool) {
        self.shown.use_plasma_colors.set(use_plasma);
        if self.state.borrow().use_plasma_colors != use_plasma {
            self.state.borrow_mut().use_plasma_colors = use_plasma;
            self.save_state();
        }
    }

    /// Shows `profile`'s projects, and the thread it had open when another was shown.
    pub fn show_profile(&self, profile: Id) {
        // What is open now is remembered by the profile
        // it is in (its project may have moved since); if that is `profile`, it stays open. An
        // unsent new chat is remembered too, and comes back with its profile.
        let shown = self.shown_profile();
        if shown == Some(profile) || !self.profiles().iter().any(|known| known.id == profile) {
            return;
        }
        let open = self.open.get();
        let open_in = match (open, self.new_in.get()) {
            (Some(thread), _) if self.exists(thread) => {
                let of = self.profile_of_thread(thread);
                if let Some(of) = of {
                    self.state.borrow_mut().open_threads.insert(of, thread);
                    self.unsent_open.borrow_mut().remove(&of);
                }
                of
            }
            (Some(thread), Some(project)) => {
                let of = self.profile_of_unsent(project);
                if let Some(of) = of {
                    self.unsent_open.borrow_mut().insert(of, (thread, project));
                    self.state.borrow_mut().open_threads.remove(&of);
                }
                of
            }
            _ => None,
        };
        self.state.borrow_mut().profile = Some(profile);
        self.save_state();
        if open.is_none() || open_in != Some(profile) {
            let unsent = self.unsent_open.borrow_mut().remove(&profile);
            let remembered = self.state.borrow().open_threads.get(&profile).copied();
            let known = remembered.and_then(|thread| self.outside_tasks(thread)).filter(|thread| self.profile_of_thread(*thread) == Some(profile));
            match (unsent, known) {
                (Some((thread, project)), _) => {
                    self.open_thread(thread);
                    self.new_in.set(Some(project));
                    self.refresh_thread();
                }
                (None, Some(thread)) => self.open_thread(thread),
                (None, None) if open.is_some() => self.close_thread(),
                (None, None) => {}
            }
        }
        self.refresh_sidebar();
    }

    /// The profile a thread is listed in.
    pub fn profile_of_thread(&self, thread: Id) -> Option<Id> {
        let view = self.thread(thread)?;
        if self.router.borrow().thread(thread) != Origin::Here {
            return self.profile_of_shown(view.thread.project);
        }
        let projects = self.projects.borrow();
        profiles::of_thread(&self.profiles(), &view.thread, projects.iter().find(|project| project.id == view.thread.project))
    }

    /// The profile a paired computer's project is listed in here, if it is.
    fn profile_of_shown(&self, project: Id) -> Option<Id> {
        let state = self.state.borrow();
        let shown = state.shown.iter().find(|shown| shown.project == project)?;
        profiles::resolve(&self.profiles(), shown.profile)
    }

    /// `thread`, or if it is a task its parent (a task isn't opened from a profile's memory);
    /// `None` when the parent is gone.
    fn outside_tasks(&self, thread: Id) -> Option<Id> {
        match self.thread(thread).and_then(|view| view.thread.task) {
            Some(task) => self.exists(task.parent).then_some(task.parent),
            None => Some(thread),
        }
    }

    /// The profile a new thread, not sent to yet, will be in: its project's, or for a scratch
    /// chat the one shown.
    fn profile_of_unsent(&self, project: Id) -> Option<Id> {
        if self.router.borrow().project(project) != Origin::Here {
            return self.profile_of_shown(project);
        }
        let projects = self.projects.borrow();
        match projects.iter().find(|known| known.id == project) {
            Some(known) if !known.scratch => profiles::of_project(&self.profiles(), known),
            _ => self.shown_profile(),
        }
    }

    pub(super) fn save_state(&self) {
        let text = serde_json::to_string_pretty(&*self.state.borrow()).unwrap_or_default();
        let saved = self.ui_file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&self.ui_file, text));
        if let Err(err) = saved {
            log::warn!("couldn't save {}: {err}", self.ui_file.display());
        }
    }
}

/// What a Test of the machine named `name` found, a line each.
fn test_lines(name: &str, check: &MachineCheck) -> Vec<String> {
    let gpus = if check.gpus.is_empty() { "no GPU found".to_owned() } else { check.gpus.join(", ") };
    let lingering = if check.lingering { "Lingering: on" } else { "Lingering: off — work there stops when you log out of it" };
    let waypipe = match (check.waypipe_here, check.waypipe_there) {
        (_, None) => format!("waypipe on {name}: unknown (its Kapelle is older)"),
        (true, Some(true)) => "waypipe: on both".to_owned(),
        (true, Some(false)) => "waypipe: only on this computer".to_owned(),
        (false, Some(true)) => format!("waypipe: only on {name}"),
        (false, Some(false)) => "waypipe: on neither".to_owned(),
    };
    vec![
        format!("Kapelle {}", check.kapelle),
        format!("{}, {} CPUs, {gpus}", check.os, check.cpus),
        format!("Its id {}", check.id),
        lingering.to_owned(),
        waypipe,
        kapelle_core::machine::screen_report(name, check.screen_there, &check.screen_missing),
    ]
}

/// The Tests kept by machine name, after the machines went from `before` to `now`: a machine
/// renamed (the same id) takes its Test along, one removed lets go of it.
fn follow_tests(before: &[MachineView], now: &[MachineView], tests: HashMap<String, Option<Tested>>) -> HashMap<String, Option<Tested>> {
    let mut followed = HashMap::new();
    for (name, test) in tests {
        let id = before.iter().find(|machine| machine.name == name).and_then(|machine| machine.id);
        let found = now.iter().find(|machine| machine.name == name).or_else(|| now.iter().find(|machine| id.is_some() && machine.id == id));
        if let Some(machine) = found {
            followed.insert(machine.name.clone(), test);
        }
    }
    followed
}

/// Makes `rows` hold `new`, a row kept wherever its `key` is still found: one that moved is moved
/// with its view, and the rows it passes keep theirs (a thread going to the top of the sidebar
/// changes one row, not every row between).
pub fn sync_rows<T: PartialEq + Clone + 'static, K: PartialEq>(rows: Rows<T>, new: Vec<T>, key: impl Fn(&T) -> K) {
    let n = new.len();
    for (i, row) in new.into_iter().enumerate() {
        let k = key(&row);
        let found = (i..rows.len_untracked()).find(|&j| rows.row(j).with_untracked(|old| key(old) == k));
        match found {
            Some(j) => {
                rows.move_row(j, i);
                rows.set(i, row);
            }
            None => rows.insert(i, row),
        }
    }
    // What is left after them is no longer there.
    while rows.len_untracked() > n {
        rows.remove(n);
    }
}

/// An `Rc<Win>` the views share.
pub type Shared = Rc<Win>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syncing_rows_moves_a_row_that_moved_and_keeps_the_others() {
        let rows = Rows::new(["a", "b", "c", "d"].map(|k| (k, 0)));
        let signal = |k: &str| (0..rows.len_untracked()).map(|i| rows.row(i)).find(|row| row.with_untracked(|r| r.0 == k)).unwrap();
        let (b, c) = (signal("b"), signal("c"));
        // `c` goes up and changes, `b` stays as it was, `d` goes, `e` comes.
        sync_rows(rows, vec![("c", 1), ("a", 0), ("b", 0), ("e", 0)], |row| row.0);
        let now: Vec<(&str, i32)> = (0..rows.len_untracked()).map(|i| rows.get_untracked(i)).collect();
        assert_eq!(now, [("c", 1), ("a", 0), ("b", 0), ("e", 0)]);
        assert!(signal("b") == b && signal("c") == c, "moved, not made again");
    }
}
