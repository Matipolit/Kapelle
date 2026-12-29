//! Remote access in the service: the clients beside the window (another Kapelle's window, the
//! Android app), each with its own open thread, and the settings that let them in.
//!
//! Events go through the `Hub`: to the window and to each client, those of one thread only to
//! whoever has that thread open.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::time::Instant;

use super::{EventSink, Internal, Service};
use crate::access::host::{Admitted, ClientId, Host, Places, Tell, ToService, WINDOW, WorkPlace};
use crate::access::pairing::{self, PairingLink, host_name, qr_png};
use crate::access::{Hello, Identity, Key, PROTOCOL, Purpose, Show, Welcome};
use crate::config::{Allows, Device, RemoteHost};
use crate::model::Id;
use crate::protocol::{Command, Event, PairedView, PairingView, RemoteAccessView};

/// The window's number among the clients.
pub(super) const WINDOW_CLIENT: ClientId = WINDOW;

/// Where the service's events go.
pub(crate) struct Hub {
    window: EventSink,
    /// The thread each client has open; the window's under `WINDOW`.
    views: HashMap<ClientId, Id>,
    /// The clients other than the window.
    clients: HashMap<ClientId, UnboundedSender<Event>>,
    /// Of `clients`, the windows onto this service on this computer (`service::windows`): told
    /// what the window is told.
    windows: HashSet<ClientId>,
    /// While set, events go to this client alone.
    only: Option<ClientId>,
    /// Who asked for each file and each list of folders or files (by request) and each image
    /// being read: told it alone.
    asked_files: RefCell<HashMap<Id, ClientId>>,
    asked_images: RefCell<Vec<(ImageAsk, ClientId)>>,
    /// Who last asked for an edit's proposal, or answered one: told of it alone, within that
    /// command.
    asked_proposal: Cell<ClientId>,
}

/// An image asked for, as `ImageRead` names it.
type ImageAsk = (Id, Option<Id>, String);

/// The thread an event is about, when only those showing that thread are to have it.
fn scope(event: &Event) -> Option<Id> {
    match event {
        Event::ItemAdded { item } | Event::ItemChanged { item } => Some(item.thread),
        Event::ThreadOpened { thread, .. } | Event::TextAppended { thread, .. } | Event::QueueChanged { thread, .. } | Event::JobOutput { thread, .. } => Some(*thread),
        _ => None,
    }
}

impl Hub {
    pub(crate) fn new(window: EventSink) -> Hub {
        Hub { window, views: HashMap::new(), clients: HashMap::new(), windows: HashSet::new(), only: None, asked_files: RefCell::default(), asked_images: RefCell::default(), asked_proposal: Cell::new(WINDOW) }
    }

    fn wants(&self, client: ClientId, scope: Option<Id>) -> bool {
        self.only.is_none_or(|only| only == client) && scope.is_none_or(|thread| self.views.get(&client) == Some(&thread))
    }

    /// Hands `event` to everyone it is for.
    /// A database call's result; a failure is told and logged, and `None`.
    pub(crate) fn check<T>(&self, result: crate::store::StoreResult<T>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(err) => {
                log::error!("{err}");
                self.emit(Event::Problem { message: format!("Kapelle couldn't save: {err}") });
                None
            }
        }
    }

    /// Notes who asked for a file or an image, to be the one told it.
    pub(crate) fn asked(&self, client: ClientId, command: &Command) {
        match command {
            Command::ReadFile { request, .. } | Command::ListFolders { request, .. } | Command::ListFiles { request, .. } => {
                self.asked_files.borrow_mut().insert(*request, client);
            }
            Command::ReadProposal { .. } | Command::AnswerEdit { .. } => self.asked_proposal.set(client),
            Command::ReadImage { project, thread, target } => self.asked_images.borrow_mut().push(((*project, *thread, target.clone()), client)),
            _ => {}
        }
    }

    pub(crate) fn emit(&self, event: Event) {
        // A file or an image read goes to whoever asked; to the window if nobody is known to.
        match &event {
            Event::FileOpened { request, .. } | Event::Folders { request, .. } | Event::FilesListed { request, .. } => {
                let client = self.asked_files.borrow_mut().remove(request).unwrap_or(WINDOW);
                return self.emit_to(client, event);
            }
            Event::Proposal { .. } => return self.emit_to(self.asked_proposal.get(), event),
            Event::ImageRead { project, thread, target, .. } => {
                let ask = (*project, *thread, target.clone());
                let mut asked = self.asked_images.borrow_mut();
                let mut clients: Vec<ClientId> = asked.iter().filter(|(known, _)| *known == ask).map(|(_, client)| *client).collect();
                asked.retain(|(known, _)| *known != ask);
                drop(asked);
                if clients.is_empty() {
                    clients.push(WINDOW);
                }
                clients.dedup();
                for client in clients {
                    self.emit_to(client, event.clone());
                }
                return;
            }
            _ => {}
        }
        let scope = scope(&event);
        for (client, events) in &self.clients {
            if self.wants(*client, scope) {
                let _ = events.send(event.clone());
            }
        }
        if self.wants(WINDOW, scope) {
            (self.window)(event);
        }
    }

    /// Hands `event` to `client` alone; what is for the window, to every window.
    pub(crate) fn emit_to(&self, client: ClientId, event: Event) {
        if client == WINDOW {
            for window in &self.windows {
                if let Some(events) = self.clients.get(window) {
                    let _ = events.send(event.clone());
                }
            }
            (self.window)(event);
        } else if let Some(events) = self.clients.get(&client) {
            let _ = events.send(event);
        }
    }

    pub(crate) fn add_window(&mut self, client: ClientId, events: UnboundedSender<Event>) {
        self.clients.insert(client, events);
        self.windows.insert(client);
    }

    pub(crate) fn remove_window(&mut self, client: ClientId) {
        self.clients.remove(&client);
        self.windows.remove(&client);
    }

    /// Lets every window go: their events end with what was sent them.
    pub(crate) fn remove_windows(&mut self) {
        for window in std::mem::take(&mut self.windows) {
            self.clients.remove(&window);
        }
    }

    pub(crate) fn is_window(&self, client: ClientId) -> bool {
        self.windows.contains(&client)
    }

    /// How many windows are open onto this service.
    pub(crate) fn windows(&self) -> u32 {
        self.windows.len() as u32
    }

    /// Whether a window or a client is connected: the window of the service's own isn't counted.
    pub(crate) fn anyone(&self) -> bool {
        !self.clients.is_empty()
    }

    /// Whether anyone has `thread` open.
    pub(crate) fn is_open(&self, thread: Id) -> bool {
        self.views.values().any(|open| *open == thread)
    }

    /// Who has `thread` open.
    pub(crate) fn viewers(&self, thread: Id) -> Vec<ClientId> {
        self.views.iter().filter(|(_, open)| **open == thread).map(|(client, _)| *client).collect()
    }

    /// The threads someone has open.
    pub(crate) fn open_threads(&self) -> HashSet<Id> {
        self.views.values().copied().collect()
    }

    pub(crate) fn view(&mut self, client: ClientId, thread: Option<Id>) {
        match thread {
            Some(thread) => self.views.insert(client, thread),
            None => self.views.remove(&client),
        };
    }

    /// Forgets `thread` in every view: it is gone.
    pub(crate) fn forget(&mut self, thread: Id) {
        self.views.retain(|_, open| *open != thread);
    }
}

/// What the service keeps of remote access.
#[derive(Default)]
pub(super) struct Access {
    identity: Option<Identity>,
    host: Option<Host>,
    /// Why clients can't be taken as the settings ask.
    problem: Option<String>,
    relay: Option<(bool, Option<String>)>,
    /// The clients connected, with their keys.
    clients: HashMap<ClientId, Key>,
    /// Those of them whose connection broke, and whose place is kept.
    away: HashSet<ClientId>,
    next_client: ClientId,
    pairing: Option<pairing::PairingSecret>,
    /// What the device the pairing link pairs may do.
    pairing_may: Allows,
    pairing_with_host: bool,
    paired_with_host: Option<String>,
    /// What each Kapelle this one opens said when last asked, when it didn't welcome it.
    said: HashMap<Key, String>,
    /// And the version it said it is.
    kapelle: HashMap<Key, String>,
    /// The `work` and `stream` connections, each with what closes it when dropped and the switch
    /// it needs.
    carrying: HashMap<ClientId, (UnboundedSender<Event>, Needed)>,
}

/// The switch a connection needs to stay.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Needed {
    Steer,
    Files,
}

impl Needed {
    fn of(hello: &Hello) -> Needed {
        match (hello.purpose, &hello.show) {
            (Purpose::Steer, _) | (Purpose::Stream, Some(Show::Job { .. })) => Needed::Steer,
            (Purpose::Work | Purpose::Stream, _) => Needed::Files,
        }
    }
}

impl Access {
    /// A number for a new client, remote or a window: never one given before.
    pub(super) fn new_client(&mut self) -> ClientId {
        self.next_client += 1;
        self.next_client
    }
}

impl Service {
    /// This Kapelle's key pair, for dialing a paired computer.
    pub(super) fn paired_identity(&mut self) -> Result<Identity, String> {
        self.identity()
    }

    fn identity(&mut self) -> Result<Identity, String> {
        if let Some(identity) = &self.access.identity {
            return Ok(identity.clone());
        }
        let path = self.paths.data_dir.join("remote-access/key");
        let identity = Identity::load_or_make(&path).map_err(|err| format!("couldn't read or make this Kapelle's key at {}: {err}", path.display()))?;
        self.access.identity = Some(identity.clone());
        Ok(identity)
    }

    fn tell(&self) -> Tell {
        let internal = self.internal.clone();
        Arc::new(move |message| {
            let _ = internal.send(Internal::Access(message));
        })
    }

    /// Takes clients as the settings say, or stops. What the settings leave as it was goes on.
    pub(super) fn start_access(&mut self) {
        self.access.problem = None;
        let settings = self.config.remote_access.clone();
        if !settings.enabled {
            self.access.host = None;
            self.access.relay = None;
            self.let_clients_go(|_| true);
            return self.emit_remote_access();
        }
        match self.identity() {
            Err(err) => self.access.problem = Some(err),
            Ok(identity) => {
                let places = Places {
                    listen: settings.listen.filter(|a| !a.trim().is_empty()),
                    relay: settings.relay.filter(|a| !a.trim().is_empty()),
                    relay_password: settings.relay_password,
                };
                if places.listen.is_none() && places.relay.is_none() {
                    self.access.problem = Some("Give an address to listen on or a relay, or nothing can reach this Kapelle.".into());
                }
                let tell = self.tell();
                let host = self.access.host.get_or_insert_with(|| Host::new(identity, tell));
                if host.relay_address() != places.relay.as_deref() {
                    self.access.relay = None;
                }
                if let Err(err) = host.update(&places) {
                    self.access.problem = Some(err);
                }
            }
        }
        self.emit_remote_access();
    }

    /// Cuts off the clients whose keys `which` picks.
    fn let_clients_go(&mut self, which: impl Fn(&Key) -> bool) {
        let gone: Vec<ClientId> = self.access.clients.iter().filter(|(_, key)| which(key)).map(|(client, _)| *client).collect();
        for client in gone {
            self.client_gone(client);
        }
    }

    pub(super) fn access_message(&mut self, message: ToService) {
        match message {
            ToService::Hello { key, hello, reply } => {
                let asking = hello.asking;
                let working = hello.purpose != Purpose::Steer;
                let admitted = self.admit(key, hello);
                let client = admitted.as_ref().ok().map(|admitted| admitted.client);
                if reply.send(admitted).is_err()
                    && let Some(client) = client
                {
                    self.client_gone(client);
                    return;
                }
                match client {
                    // Only asking, or paired by a link that lets it see nothing: welcomed, so that
                    // it knows who this is and what it may do, and let go.
                    Some(client) if asking => self.client_gone(client),
                    Some(_) if working => self.emit_remote_access(),
                    Some(client) if !self.may(client).is_some_and(|may| may.steer) => self.client_gone(client),
                    Some(client) => self.greet(client),
                    None => {}
                }
            }
            ToService::Command { client, command } => {
                if self.access.clients.contains_key(&client) {
                    self.command_from(client, command);
                }
            }
            ToService::Gone { client } => self.client_gone(client),
            ToService::Away { client } => {
                if self.access.clients.contains_key(&client) {
                    self.access.away.insert(client);
                    // A window that lost its connection takes its move for lost.
                    self.mover_gone(client);
                    self.emit_remote_access();
                }
            }
            ToService::Back { client, reply } => {
                let welcome = self.access.clients.get(&client).copied().and_then(|key| self.welcome(key).ok());
                if self.access.away.remove(&client) {
                    self.emit_remote_access();
                }
                let _ = reply.send(welcome);
            }
            ToService::Listen { problem } => {
                if self.access.host.is_some() {
                    self.access.problem = Some(problem);
                    self.emit_remote_access();
                }
            }
            ToService::Relay { up, reason } => {
                if self.access.host.is_some() {
                    self.access.relay = Some((up, reason));
                    self.emit_remote_access();
                }
            }
        }
    }

    /// A paired computer said how to reach it: it is kept as a host this one can open, under its
    /// device's name, with what is known of it.
    fn keep_reach(&mut self, key: Key, said: &str, reach: &crate::access::Reach) {
        let name = self.config.remote_access.devices.iter().find(|device| device.key == key).map_or_else(|| said.to_string(), |device| device.name.clone());
        let name = self.unique_name(&name, key);
        match self.config.remote_hosts.iter_mut().find(|host| host.key == key) {
            Some(host) if host.direct == reach.direct && host.relay == reach.relay => return,
            Some(host) => {
                host.direct = reach.direct.clone();
                host.relay = reach.relay.clone();
            }
            None => {
                self.config.remote_hosts.push(RemoteHost { name, key, direct: reach.direct.clone(), relay: reach.relay.clone(), id: None, allows: None });
            }
        }
        self.save_config();
        self.redial_paired(key);
    }

    /// `wanted`, or `wanted (2)` and on, so that no device or host of another key has it: a
    /// row is found by its name too (Open, Remove).
    fn unique_name(&self, wanted: &str, key: Key) -> String {
        let taken = |name: &str| {
            self.config.remote_access.devices.iter().any(|device| device.key != key && device.name == name)
                || self.config.remote_hosts.iter().any(|host| host.key != key && host.name == name)
        };
        (1..).map(|n| if n == 1 { wanted.to_string() } else { format!("{wanted} ({n})") }).find(|name| !taken(name)).expect("a free name")
    }

    /// What the client's key may do here, as the switches say now; `None`: it isn't paired.
    pub(super) fn may(&self, client: ClientId) -> Option<Allows> {
        let key = self.access.clients.get(&client)?;
        self.config.remote_access.devices.iter().find(|device| device.key == *key).map(|device| device.may)
    }

    fn admit(&mut self, key: Key, hello: Hello) -> Result<Admitted, String> {
        if !self.config.remote_access.enabled {
            return Err("That computer doesn't let paired devices and computers in.".into());
        }
        // One that only asks is told what it may do, whatever that is.
        if let Some(device) = self.config.remote_access.devices.iter().find(|device| device.key == key)
            && hello.purpose == Purpose::Steer
            && !hello.asking
            && !device.may.steer
        {
            return Err(format!("{} doesn't let this computer see its threads; turn that on in Settings → Computers there.", host_name()));
        }
        let known = self.config.remote_access.devices.iter().any(|device| device.key == key);
        if !known {
            let now = Instant::now();
            let kept = self.paths.data_dir.join("remote-access/pairing");
            let by_link = hello.pair.as_deref().is_some_and(|given| self.access.pairing.as_ref().is_some_and(|secret| secret.matches(given, now)));
            let paired = by_link || hello.pair.as_deref().is_some_and(|given| pairing::take_secret_file(&kept, given, self.clock.now() / 1000));
            if !paired {
                return Err(match hello.pair {
                    Some(_) => "The pairing link is wrong or no longer good; make a new one.".into(),
                    None => "This device isn't paired with that Kapelle; pair it first.".into(),
                });
            }
            let name: String = hello.name.trim().chars().take(60).collect();
            let name = if name.is_empty() { format!("Device {}", key.short()) } else { name };
            let name = self.unique_name(&name, key);
            log::info!("remote access: paired with {name} ({})", key.short());
            self.access.pairing = None;
            // A link from `--pair-device` lets in what a phone needs.
            let may = if by_link { self.access.pairing_may } else { Allows::PHONE };
            self.config.remote_access.devices.push(Device { name, key, paired: self.clock.now() / 1000, may, computer: hello.reach.is_some(), id: None });
            self.save_config();
        }
        // Checked once the key is paired, also when it paired in this hello: a link's switches
        // say what its device may do from the first connection on.
        let may = self.config.remote_access.devices.iter().find(|device| device.key == key).map(|device| device.may).unwrap_or_default();
        let needs = Needed::of(&hello);
        if needs == Needed::Files && !hello.asking && !may.files {
            return Err(format!("{} doesn't let this computer use its files and commands; turn that on in Settings → Computers there.", host_name()));
        }
        let show = match (hello.purpose, &hello.show) {
            (Purpose::Stream, _) if hello.asking => None,
            (Purpose::Stream, None) => return Err(crate::access::STREAM_REFUSED.into()),
            (Purpose::Stream, Some(_)) if needs == Needed::Steer && !may.steer => {
                return Err(format!("{} doesn't let this computer see its threads; turn that on in Settings → Computers there.", host_name()));
            }
            (Purpose::Stream, Some(what)) => Some(self.place_to_show(what)?),
            _ => None,
        };
        if let Some(reach) = &hello.reach {
            self.keep_reach(key, &hello.name, reach);
        }
        self.learned_device_id(key, hello.id);
        let client = self.access.new_client();
        let (events, receiver) = unbounded_channel();
        let work = match hello.purpose {
            // One that only asks is welcomed and let go, for whatever it is.
            _ if hello.asking => {
                self.sink.clients.insert(client, events);
                None
            }
            Purpose::Steer => {
                self.sink.clients.insert(client, events);
                None
            }
            // Nothing is sent to these; dropping `events` ends them.
            Purpose::Stream => {
                self.access.carrying.insert(client, (events, needs));
                None
            }
            Purpose::Work => {
                self.access.carrying.insert(client, (events, needs));
                Some(WorkPlace { socket: self.paths.remote_socket(), starter: self.machine_starter.clone() })
            }
        };
        self.access.clients.insert(client, key);
        log::info!("remote access: client {client} ({}, {}) connected, speaking {}", hello.name, key.short(), hello.codec().unwrap_or("JSON"));
        Ok(Admitted { client, events: receiver, welcome: self.welcome(key)?, work, show })
    }

    /// What a client with `key` is told of this Kapelle, and of what it may do here now.
    fn welcome(&mut self, key: Key) -> Result<Welcome, String> {
        Ok(Welcome {
            protocol: PROTOCOL,
            name: host_name(),
            kapelle: env!("CARGO_PKG_VERSION").into(),
            key: self.identity()?.key(),
            codec: None,
            id: Some(self.store.machine()),
            allows: self.config.remote_access.devices.iter().find(|device| device.key == key).map(|device| device.may),
            session: None,
            resumed: None,
        })
    }

    /// What a client just let in is told first: what the window is told at the start.
    pub(super) fn greet(&mut self, client: ClientId) {
        self.sink.only = Some(client);
        self.emit(Event::Providers { providers: self.providers.clone() });
        self.emit_settings();
        self.emit_machines();
        self.emit_sidebar();
        self.emit_usage_now();
        self.sink.only = None;
        self.emit_remote_access();
    }

    /// The device with `key` goes by `id` on its own computer. Paired again, it is no longer one
    /// that left.
    fn learned_device_id(&mut self, key: Key, id: Option<Id>) {
        let access = &mut self.config.remote_access;
        let left = access.departed.len();
        let id = id.or_else(|| access.departed.iter().find(|gone| gone.key == key).map(|gone| gone.id));
        access.departed.retain(|gone| gone.key != key);
        let changed = access.departed.len() != left;
        let device = access.devices.iter_mut().find(|device| device.key == key).filter(|device| id.is_some() && device.id != id);
        let learned = device.map(|device| device.id = id).is_some();
        if changed || learned {
            self.save_config();
            self.watch_jobs_here();
        }
    }

    fn client_gone(&mut self, client: ClientId) {
        if self.access.clients.remove(&client).is_none() {
            return;
        }
        self.access.away.remove(&client);
        self.sink.clients.remove(&client);
        if self.access.carrying.remove(&client).is_some_and(|(_, needs)| needs == Needed::Files) {
            self.read_jobs_here();
        }
        self.mover_gone(client);
        self.forget_search(client);
        self.close_thread_for(client);
        self.emit_remote_access();
    }

    pub(super) fn set_remote_access(&mut self, enabled: bool, listen: Option<String>, relay: Option<String>) {
        let tidy = |address: Option<String>| address.map(|a| a.trim().to_string()).filter(|a| !a.is_empty());
        let settings = &mut self.config.remote_access;
        settings.enabled = enabled;
        settings.listen = tidy(listen);
        settings.relay = tidy(relay);
        if !enabled {
            self.access.pairing = None;
        }
        self.save_config();
        self.start_access();
    }

    pub(super) fn set_relay_password(&mut self, password: Option<String>) {
        let password = password.filter(|password| !password.is_empty());
        if self.config.remote_access.relay_password == password {
            return;
        }
        self.config.remote_access.relay_password = password;
        self.save_config();
        // Registered again, with the new one.
        self.access.relay = None;
        self.start_access();
    }

    pub(super) fn pair_device(&mut self, may: Allows) {
        if !self.config.remote_access.enabled {
            return self.emit(Event::Problem { message: "Let paired devices and computers in first.".into() });
        }
        self.access.pairing_may = may;
        self.access.pairing = Some(pairing::PairingSecret::new(Instant::now()));
        self.emit_remote_access();
    }

    pub(super) fn cancel_pairing(&mut self) {
        self.access.pairing = None;
        self.emit_remote_access();
    }

    /// What the paired key `key` may do here from now on: steering turned off cuts it off at
    /// once. A key known only as a computer this one opens is kept as a device.
    pub(super) fn set_allows(&mut self, key: &str, may: Allows) {
        let Ok(key) = key.parse::<Key>() else { return };
        match self.config.remote_access.devices.iter_mut().find(|device| device.key == key) {
            Some(device) => device.may = may,
            None => {
                let Some(host) = self.config.remote_hosts.iter().find(|host| host.key == key) else { return };
                let device = Device { name: host.name.clone(), key, paired: self.clock.now() / 1000, may, computer: true, id: None };
                self.config.remote_access.devices.push(device);
            }
        }
        self.save_config();
        // What needs a switch turned off ends now: steering, work, or a program shown.
        let gone: Vec<ClientId> = self
            .access
            .clients
            .iter()
            .filter(|(client, connected)| **connected == key && match self.access.carrying.get(client) {
                Some((_, Needed::Files)) => !may.files,
                _ => !may.steer,
            })
            .map(|(client, _)| *client)
            .collect();
        for client in gone {
            self.client_gone(client);
        }
        self.emit_remote_access();
    }

    pub(super) fn remove_device(&mut self, key: &str) {
        let Ok(key) = key.parse::<Key>() else { return };
        self.departs(key);
        self.config.remote_access.devices.retain(|device| device.key != key);
        self.save_config();
        self.let_clients_go(|connected| *connected == key);
        self.emit_remote_access();
    }

    pub(super) fn pair_with_host(&mut self, link: String) {
        let link = match PairingLink::parse(&link) {
            Ok(link) => link,
            Err(err) => {
                self.access.paired_with_host = Some(err);
                return self.emit_remote_access();
            }
        };
        let identity = match self.identity() {
            Ok(identity) => identity,
            Err(err) => {
                self.access.paired_with_host = Some(err);
                return self.emit_remote_access();
            }
        };
        self.access.pairing_with_host = true;
        self.access.paired_with_host = None;
        self.emit_remote_access();
        let internal = self.internal.clone();
        let reach = self.config.remote_access.reach();
        crate::task::spawn(async move {
            let result = crate::access::client::pair(&link, &identity, &host_name(), reach).await.map_err(|refusal| format!("Couldn't pair with {}: {refusal}", link.name));
            let _ = internal.send(Internal::PairedWithHost(result));
        });
    }

    pub(super) fn paired_with_host(&mut self, result: Result<RemoteHost, String>) {
        self.access.pairing_with_host = false;
        match result {
            Ok(host) => {
                self.access.paired_with_host = Some(format!("Paired with {}.", host.name));
                let key = host.key;
                self.config.keep_paired_host(host, self.clock.now() / 1000);
                self.save_config();
                self.hold_folders_of(key);
                self.redial_paired(key);
            }
            Err(err) => self.access.paired_with_host = Some(err),
        }
        self.emit_remote_access();
    }

    /// Asks each Kapelle this one opens who it is and what it lets this one do, each on its own.
    pub(super) fn check_computers(&mut self) {
        self.read_jobs_here();
        if self.config.remote_hosts.is_empty() {
            return;
        }
        let identity = match self.identity() {
            Ok(identity) => identity,
            Err(err) => return log::warn!("couldn't ask the paired computers: {err}"),
        };
        let reach = self.config.remote_access.reach();
        for host in self.config.remote_hosts.clone() {
            let (internal, identity, reach) = (self.internal.clone(), identity.clone(), reach.clone());
            crate::task::spawn(async move {
                let result = crate::access::client::check(&host, &identity, &host_name(), reach).await.map_err(|refusal| match refusal {
                    crate::access::client::Refusal::Refused(reason) => reason,
                    crate::access::client::Refusal::Failed(reason) => format!("Not reachable: {reason}"),
                });
                let _ = internal.send(Internal::ComputerChecked { key: host.key, result });
            });
        }
    }

    pub(super) fn computer_checked(&mut self, key: Key, result: Result<Welcome, String>) {
        let Some(host) = self.config.remote_hosts.iter_mut().find(|host| host.key == key) else { return };
        match result {
            Ok(welcome) => {
                self.access.kapelle.insert(key, welcome.kapelle.clone());
                if welcome.allows.is_none() {
                    self.access.said.insert(key, format!("It runs Kapelle {}, which doesn't say what it lets this computer do.", welcome.kapelle));
                } else {
                    self.access.said.remove(&key);
                }
                let (id, allows) = (welcome.id.or(host.id), welcome.allows);
                if (host.id, host.allows) != (id, allows) {
                    (host.id, host.allows) = (id, allows);
                    self.save_config();
                }
                self.hold_folders_of(key);
            }
            Err(said) => {
                self.access.said.insert(key, said);
            }
        }
        self.emit_remote_access();
    }

    /// The links to the machines that are the paired computer with `key` dial it as it is
    /// known now: where it is, whether it is still paired, whether it is that machine.
    fn redial_paired(&mut self, key: Key) {
        let machines: Vec<crate::config::MachineConfig> = self.config.machines.iter().filter(|machine| machine.paired == Some(key)).cloned().collect();
        for machine in machines {
            let Some(link) = self.link_if_any(&machine.name) else { continue };
            match self.dial_for(&machine) {
                Ok(dial) => link.reconfigure(machine.name.clone(), Some(dial), false),
                Err(message) => log::warn!("{}: {message}", machine.name),
            }
        }
    }

    /// A paired computer that lets this one use its files can hold projects' folders: it is a
    /// machine, reached the paired way. The ssh machine that is the same computer (by id) is
    /// that machine; otherwise one is made. Kept when the switch goes off there: its projects
    /// stay, and dialing it says why it can't be used.
    fn hold_folders_of(&mut self, key: Key) {
        let Some(host) = self.config.remote_hosts.iter().find(|host| host.key == key).cloned() else { return };
        if !host.allows.is_some_and(|allows| allows.files) || self.config.machines.iter().any(|machine| machine.paired == Some(key)) {
            return;
        }
        match host.id.and_then(|id| self.config.machines.iter_mut().find(|machine| machine.id == Some(id))) {
            Some(twin) => twin.paired = Some(key),
            None => {
                let taken = |name: &str| self.config.machines.iter().any(|machine| machine.name == name);
                let name = (1..).map(|n| if n == 1 { host.name.clone() } else { format!("{} ({n})", host.name) }).find(|name| !taken(name)).expect("a free name");
                self.config.machines.push(crate::config::MachineConfig { name, ssh: String::new(), profile: None, id: host.id, paired: Some(key) });
            }
        }
        self.save_config();
        self.emit_machines();
        self.redial_paired(key);
    }

    pub(super) fn remove_remote_host(&mut self, name: &str) {
        let gone: Vec<Key> = self.config.remote_hosts.iter().filter(|host| host.name == name).map(|host| host.key).collect();
        self.config.remote_hosts.retain(|host| host.name != name);
        for key in gone {
            self.redial_paired(key);
        }
        self.save_config();
        self.emit_remote_access();
    }

    /// Every paired key once: the devices, then the hosts that aren't devices too.
    fn paired_view(&self) -> Vec<PairedView> {
        let connected = |key: &Key| self.access.clients.iter().filter(|(client, known)| *known == key && !self.access.away.contains(client)).count() as u32;
        let machine = |host: Option<&RemoteHost>| {
            let host = host?;
            let paired = self.config.machines.iter().find(|machine| machine.paired == Some(host.key));
            paired.or_else(|| self.config.machines.iter().find(|machine| host.id.is_some() && machine.id == host.id)).map(|machine| machine.name.clone())
        };
        let host_of = |key: &Key| self.config.remote_hosts.iter().find(|host| host.key == *key);
        let devices = self.config.remote_access.devices.iter().map(|device| {
            let host = host_of(&device.key);
            PairedView {
                name: device.name.clone(),
                key: device.key.to_string(),
                computer: device.computer || host.is_some(),
                connected: connected(&device.key),
                paired: device.paired,
                may: device.may,
                allows: host.and_then(|host| host.allows),
                direct: host.map(|host| host.direct.clone()).unwrap_or_default(),
                relay: host.and_then(|host| host.relay.clone()),
                host: host.is_some(),
                machine: machine(host),
                said: self.access.said.get(&device.key).cloned(),
                kapelle: self.access.kapelle.get(&device.key).cloned(),
                jobs_here: self.jobs_here_of(device.id),
                gone: false,
            }
        });
        let hosts = self.config.remote_hosts.iter().filter(|host| !self.config.remote_access.devices.iter().any(|device| device.key == host.key)).map(|host| PairedView {
            name: host.name.clone(),
            key: host.key.to_string(),
            computer: true,
            connected: 0,
            paired: 0,
            may: Allows::default(),
            allows: host.allows,
            direct: host.direct.clone(),
            relay: host.relay.clone(),
            host: true,
            machine: machine(Some(host)),
            said: self.access.said.get(&host.key).cloned(),
            kapelle: self.access.kapelle.get(&host.key).cloned(),
            jobs_here: 0,
            gone: false,
        });
        let departed = self.config.remote_access.departed.iter().map(|gone| PairedView {
            name: gone.name.clone(),
            key: gone.key.to_string(),
            computer: true,
            connected: 0,
            paired: 0,
            may: Allows::default(),
            allows: None,
            direct: Vec::new(),
            relay: None,
            host: false,
            machine: None,
            said: None,
            kapelle: None,
            jobs_here: self.jobs_here_of(Some(gone.id)),
            gone: true,
        });
        devices.chain(hosts).chain(departed.filter(|gone| !self.config.remote_hosts.iter().any(|host| host.key.to_string() == gone.key))).collect()
    }

    pub(super) fn emit_remote_access(&self) {
        let settings = &self.config.remote_access;
        let now = self.clock.now() / 1000;
        let pairing = self.access.pairing.as_ref().filter(|secret| secret.until > Instant::now()).and_then(|secret| {
            let key = self.access.identity.as_ref()?.key();
            let link = pairing::host_link(key, &host_name(), settings, &secret.hex).to_url();
            let left = secret.until.saturating_duration_since(Instant::now()).as_secs() as i64;
            Some(PairingView { qr: qr_png(&link), link, until: now + left })
        });
        let view = RemoteAccessView {
            enabled: settings.enabled,
            listen: settings.listen.clone(),
            relay: settings.relay.clone(),
            key: self.access.identity.as_ref().map(|identity| identity.key().to_string()),
            problem: self.access.problem.clone(),
            relay_up: self.access.relay.as_ref().map(|(up, _)| *up),
            relay_reason: self.access.relay.as_ref().and_then(|(_, reason)| reason.clone()),
            relay_password_set: settings.relay_password.as_deref().is_some_and(|password| !password.is_empty()),
            pairing,
            pairing_with_host: self.access.pairing_with_host,
            paired_with_host: self.access.paired_with_host.clone(),
            paired: self.paired_view(),
            keep_running: self.keep_running_view(),
        };
        // Pairing and the paired keys are this computer's own business.
        self.sink.emit_to(WINDOW_CLIENT, Event::RemoteAccess { view });
    }
}
