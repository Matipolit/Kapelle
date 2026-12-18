//! From the service's thread to Qt's: events wait in a queue the pump empties on the Qt thread.

use super::*;
use kapelle_core::model::{Item, QueuedMessage};

// ---- From the service's thread to Qt's

pub(super) enum UiEvent {
    Service(Event),
    /// A thread was read: its rows, built where they were read.
    Opened { thread: Id, view: Box<ChatView> },
    /// A file was read: what the service said, and for a Markdown file
    /// its rows, built where it was read.
    File {
        request: Id,
        path: PathBuf,
        display: String,
        line: Option<u32>,
        markdown: bool,
        body: FileBody,
        rows: Vec<ReaderRow>,
    },
    /// Another Kapelle on this data started, with a request.
    Instance(instance::Request),
}

/// `thread`'s rows, built on the service's thread when it was read, so that
/// opening a long thread doesn't hold up the window; with what the window
/// knows of it (`Ui::share_known`), so that they needn't be built again on
/// the Qt thread. Should that have changed by the time they are taken in,
/// what changed is rendered anew there.
pub(super) fn opened(known_open: &Mutex<Option<(Id, Known)>>, thread: Id, items: Vec<Item>, queue: Vec<QueuedMessage>) -> UiEvent {
    let known = match &*known_open.lock().unwrap() {
        Some((open, known)) if *open == thread => known.clone(),
        _ => Known::default(),
    };
    UiEvent::Opened { thread, view: Box::new(ChatView::open_with(known, items, queue)) }
}

/// Adds `event` to what waits for the Qt thread. A job's output joins the
/// piece of the same job still waiting, when only other jobs' output came
/// after it: the window takes it in at once rather than a piece at a time.
pub(super) fn enqueue(queue: &mut Vec<UiEvent>, event: UiEvent) {
    if let UiEvent::Service(Event::JobOutput { thread, job, text }) = &event {
        for waiting in queue.iter_mut().rev() {
            match waiting {
                UiEvent::Service(Event::JobOutput { thread: held_thread, job: held_job, text: held }) if held_thread == thread && held_job == job => {
                    held.push_str(text);
                    return;
                }
                UiEvent::Service(Event::JobOutput { .. }) => {}
                _ => break,
            }
        }
    }
    queue.push(event);
}

/// Applies what the service says, on the Qt thread.
pub struct Pump {
    pub(super) queue: Arc<Mutex<Vec<UiEvent>>>,
    pub(super) scheduled: Arc<AtomicBool>,
    pub(super) ui: Rc<Ui>,
}

#[qobject(NoQmlElement)]
impl Pump {
    #[qslot]
    pub(super) fn pump(&self) {
        self.scheduled.store(false, Ordering::Release);
        let events = std::mem::take(&mut *self.queue.lock().unwrap());
        for event in events {
            self.ui.handle(event);
        }
    }
}


impl Default for Backend {
    fn default() -> Backend {
        let start = START.lock().unwrap().take().expect("ui::START must be set before QML loads");
        let session = Session::default_with_attached_qobject();
        let sidebar = SidebarModel::default_with_attached_qobject();
        let chat = ChatModel::default_with_attached_qobject();
        let reader = ReaderModel::default_with_attached_qobject();
        let ui = Rc::new(Ui {
            open_file: RefCell::new(start.open_file),
            send_first: RefCell::new(start.send),
            attach_first: RefCell::new(start.attach),
            open_newest: Cell::new(start.open_newest),
            ..Ui::new(session.clone(), sidebar.clone(), chat.clone(), reader.clone(), start.ui_file)
        });

        let queue: Arc<Mutex<Vec<UiEvent>>> = Arc::default();
        let scheduled = Arc::new(AtomicBool::new(false));
        let pump = Rc::new(RefCell::new(Pump { queue: queue.clone(), scheduled: scheduled.clone(), ui: ui.clone() }));
        Pump::attach_qobject(&pump);
        // Posts `pump` to the Qt thread. A panic in it must not unwind into
        // Qt's event loop: it is caught here and said.
        let handle = pump.borrow().get_thread_handle();
        let deliver: Arc<dyn Fn(UiEvent) + Send + Sync> = Arc::new(move |event: UiEvent| {
            enqueue(&mut queue.lock().unwrap(), event);
            if !scheduled.swap(true, Ordering::AcqRel) {
                handle.invoke(|pump| {
                    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| pump.pump())).is_err() {
                        eprintln!("kapelle: applying the service's events panicked; the ones it held are lost");
                    }
                });
            }
        });
        let sink: EventSink = {
            let deliver = deliver.clone();
            let known_open = ui.known_open.clone();
            Arc::new(move |event| {
                deliver(match event {
                    Event::ThreadOpened { thread, items, queue, .. } => opened(&known_open, thread, items, queue),
                    Event::FileOpened { request, path, display, line, markdown, body } => {
                        let rows = match &body {
                            FileBody::Text { text } if markdown => reader::reader_rows(text),
                            _ => Vec::new(),
                        };
                        UiEvent::File { request, path, display, line, markdown, body, rows }
                    }
                    event => UiEvent::Service(event),
                });
            })
        };
        let started = match start.service {
            Backing::Local(config) => service::spawn(config, sink),
            Backing::Remote { host, identity, name } => {
                {
                    let mut session = ui.session.borrow_mut();
                    session.remote_host = host.name.clone();
                    session.remote_state = format!("Connecting to {}…", host.name);
                }
                kapelle_core::access::client::spawn(host, identity, name, sink)
            }
            Backing::Service { socket } => {
                ui.onto_service();
                kapelle_core::local::client::spawn(socket, sink)
            }
        };
        if let Some(problem) = start.problem {
            ui.set_problem(problem);
        }
        match started {
            Ok(service) => *ui.commands.borrow_mut() = Some(service),
            Err(err) => ui.set_problem(format!("Kapelle couldn't start: {err}")),
        }
        if let Some(instance) = start.instance {
            instance.serve(move |request| deliver(UiEvent::Instance(request)));
        }
        // Profiles follow Plasma's activity.
        *ui.activity.borrow_mut() = crate::activities::current();
        let weak = Rc::downgrade(&ui);
        crate::activities::watch(move |activity| {
            if let Some(ui) = weak.upgrade() {
                ui.activity_changed(activity);
            }
        });
        Backend { session, sidebar, chat, reader, ui, _pump: pump }
    }
}
