//! Adding a project: where its folder is, and where its agent runs; and changing that for one there
//! is (`moving`). The folder is typed or walked
//! to, listed by the computer it is on; that computer's answer is the path the project is kept
//! by. What can be picked, and why not, is `kapelle_core::window::add_project`'s to say.

use std::rc::Rc;

use kapelle_core::model::Id;
use kapelle_core::protocol::Command;
use kapelle_core::window::add_project::{Choice, FolderPlace, Lister, agent_choices, existing, folder_choices};
use kapelle_core::window::computers::{Origin, Reach};
use kapelle_core::window::moving::said_before;
use zax::reactive::{effect, signal, untrack};
use zax::{AnyView, Icon, Signal, Tone, View, ViewExt, banner, button, column, icon, radius, rich, row, scroll, space, span, spinner, switch, text, text_input};

use super::machines::{fit, on_enter, page_body, page_frame};
use super::parts::{nothing, page_head, section_title, tinted, typo, when};
use super::state::{FoldersShown, Page, Shared, Win};

/// How much of the folders shows at once, logical pixels.
const LISTED: f32 = 260.0;

/// A project being added: its folder is asked for first, for its path as its computer has it.
pub struct Adding {
    pub request: Id,
    folder: FolderPlace,
    /// Its agent runs where its folder is, on another computer.
    agent_there: bool,
    /// A project there is already, which is to run there from now on.
    moving: Option<Id>,
}

/// A project being added on a paired computer, shown here once that computer says it has it.
pub struct Awaited {
    pub(super) key: String,
    path: String,
    profile: Option<Id>,
    /// The computer said something was wrong since.
    pub(super) answered: bool,
}

/// How long a computer has to say that it has a project it was asked to add.
const ADDED_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

impl Win {
    /// "Add project": the two questions, once there is another computer to ask them of; else a
    /// folder picked on this one.
    pub fn add_project(&self) {
        if self.other_computers() {
            self.show_page(Page::AddProject { on: None });
        } else {
            self.pick_local_folder();
        }
    }

    /// Asks `from` for the folders in `path` (`Shown::folders` has them once they come).
    pub fn list_folders(&self, from: Lister, path: String) -> Id {
        let request = Id::new();
        self.shown.folders.set(FoldersShown { request: Some(request), from: Some(from.clone()), path: path.clone(), folders: Vec::new(), problem: String::new(), waiting: true });
        match from {
            Lister::Service(machine) => self.send_to(&Origin::Here, Command::ListFolders { request, machine, path }),
            Lister::Computer(key) => self.send_to(&Origin::Computer(key), Command::ListFolders { request, machine: String::new(), path }),
        }
        request
    }

    /// Adds the folder `path` of `folder` as a project, its agent there or here, once its computer
    /// has said that it is one; or has the project `moving` run there.
    pub fn add_folder(&self, folder: FolderPlace, agent_there: bool, path: String, moving: Option<Id>) {
        // Its own computer is asked, whoever will work on it.
        let from = match (&folder, agent_there) {
            (FolderPlace::There { key: Some(key), .. }, true) => Lister::Computer(key.clone()),
            _ => folder.lister(),
        };
        let request = self.list_folders(from, path);
        *self.adding.borrow_mut() = Some(Adding { request, folder, agent_there, moving });
    }

    /// The folder asked for as `request` is `path` on its computer: if it is the one being added,
    /// it is.
    pub(super) fn folder_found(&self, request: Id, path: &str) {
        if self.adding.borrow().as_ref().is_none_or(|adding| adding.request != request) {
            return;
        }
        let Some(adding) = self.adding.take() else { return };
        if let Some(project) = adding.moving {
            return self.begin_move(project, adding.folder, adding.agent_there, path);
        }
        let profile = self.shown_profile();
        let add = |machine: Option<String>| Command::AddProject { path: path.into(), profile, machine, screen: false };
        match adding.folder {
            FolderPlace::There { key: Some(key), .. } if adding.agent_there => {
                self.awaited.borrow_mut().push(Awaited { key: key.clone(), path: path.to_owned(), profile, answered: false });
                // One it has already is shown, not added again.
                if !self.show_awaited(&key) {
                    self.send_to(&Origin::Computer(key.clone()), Command::AddProject { path: path.into(), profile: None, machine: None, screen: true });
                    if let Some(win) = self.this.borrow().upgrade() {
                        let path = path.to_owned();
                        let _ = zax::reactive::timeout(ADDED_WAIT, move || win.give_up_awaited(&key, &path));
                    }
                }
            }
            FolderPlace::There { machine, .. } => self.send_to(&Origin::Here, add(machine)),
            FolderPlace::Here => self.send_to(&Origin::Here, add(None)),
        }
        self.show_page(Page::Chat);
    }

    /// The computer with `key` never said it has the project in `path`.
    fn give_up_awaited(&self, key: &str, path: &str) {
        let given_up = {
            let mut awaited = self.awaited.borrow_mut();
            let at = awaited.iter().position(|awaited| awaited.key == key && awaited.path == path);
            at.map(|at| awaited.remove(at))
        };
        let Some(given_up) = given_up else { return };
        if !given_up.answered {
            let name = self.of_computer(&Origin::Computer(key.to_owned()), |state| state.name.clone()).unwrap_or_default();
            self.set_problem(format!("{name} didn't say that it added {path}. Try again, or look in Show projects…."));
        }
        self.sync_computers();
    }

    /// Shows the projects added on the computer with `key` that it has by now; whether any was.
    pub(super) fn show_awaited(&self, key: &str) -> bool {
        let found: Vec<_> = {
            let states = self.states.borrow();
            let Some(computer) = states.iter().find(|state| state.key == key) else { return false };
            let mut found = Vec::new();
            self.awaited.borrow_mut().retain(|awaited| {
                let project = (awaited.key == key).then(|| existing(computer, &awaited.path)).flatten();
                let project = project.and_then(|project| computer.projects.iter().find(|known| known.id == project));
                found.extend(project.map(|project| (project.clone(), awaited.profile)));
                project.is_none()
            });
            found
        };
        for (project, profile) in &found {
            self.show_project_in(key, project, *profile, true);
        }
        !found.is_empty()
    }
}

/// What a choice is told apart by: a computer's key, or its name over ssh; "" for this one.
fn id_of(place: &FolderPlace) -> String {
    match place {
        FolderPlace::Here => String::new(),
        FolderPlace::There { key: Some(key), .. } => key.clone(),
        FolderPlace::There { name, .. } => name.clone(),
    }
}

/// `on`: the computer picked at first, by name. `moving`: the page is "Where it runs…" of this
/// project, its answers as they are now.
pub fn page(win: Shared, on: Option<String>, moving: Option<Id>) -> impl View + use<> {
    let theme = super::theme_now();
    let (access, machines, computers, folders) = (win.shown.remote_access, win.shown.machines, win.shown.computers, win.shown.folders);
    let paired = move || access.with(|access| access.as_ref().map(|access| access.paired.clone()).unwrap_or_default());
    let reach = move |key: &str| computers.with(|all| all.iter().find(|computer| computer.key == key).map_or(Reach::Connecting, |computer| computer.reach.clone()));
    let places = move || folder_choices(&paired(), &machines.get(), &reach);
    // The folder's computer, and whether the agent is to run there: as picked.
    let now = moving.and_then(|project| win.runs_now(project));
    let picked = signal(now.as_ref().map(|now| now.folder_on.clone()).unwrap_or_default());
    let there = signal(now.as_ref().is_some_and(|now| now.agent_there));
    // What was listed for another page isn't this one's.
    folders.set(FoldersShown::default());
    if let Some(name) = on {
        // Once it can be: the service has said its computers, and that one is reached.
        let done = signal(false);
        effect(move || {
            if done.get() {
                return;
            }
            if let Some(choice) = places().into_iter().find(|choice| choice.label == name && choice.why.is_none()) {
                untrack(|| {
                    done.set(true);
                    picked.set(id_of(&choice.place));
                });
            }
        });
    }
    let place = move || {
        let picked = picked.get();
        places().into_iter().find(|choice| id_of(&choice.place) == picked)
    };
    let agents = move || agent_choices(&place().map_or(FolderPlace::Here, |choice| choice.place), &paired(), &machines.get(), &reach);
    // The agent as picked, or where it can run when that is only one place.
    let agent_there = move || {
        let agents = agents();
        let can = |there: bool| agents.iter().any(|choice| (choice.place != FolderPlace::Here) == there && choice.why.is_none());
        if can(there.get()) { there.get() } else { can(true) }
    };

    let path = signal(now.as_ref().map(|now| now.path.clone()).unwrap_or_default());
    let browsing = signal(false);
    let lister = move || place().map_or(Lister::Service(String::new()), |choice| choice.place.lister());
    let list: Rc<dyn Fn(String)> = {
        let win = win.clone();
        Rc::new(move |at: String| {
            browsing.set(true);
            win.list_folders(untrack(lister), at);
        })
    };
    // Another computer: its folders, from its home on.
    {
        let list = list.clone();
        let mut before = picked.get_untracked();
        effect(move || {
            let now = picked.get();
            if now != before {
                before = now;
                untrack(|| {
                    path.set(String::new());
                    folders.set(FoldersShown::default());
                    if browsing.get() {
                        list(String::new());
                    }
                });
            }
        });
    }
    // Each answer's path, as its computer has it, is what the field says then.
    effect(move || {
        let found = folders.with(|shown| (!shown.waiting && shown.problem.is_empty()).then(|| shown.path.clone()));
        if let Some(found) = found.filter(|found| !found.is_empty()) {
            untrack(|| path.set(found));
        }
    });
    let waiting = move || folders.with(|shown| shown.waiting);
    // A move under way, whichever project's, and why this one's ended.
    let (move_shown, where_runs) = (win.shown.moving, win.shown.where_runs);
    let going = move || move_shown.with(|shown| shown.as_ref().is_some_and(|shown| shown.going));
    let failed = move || move_shown.with(|shown| shown.as_ref().filter(|shown| !shown.going && Some(shown.project) == moving).map(|shown| shown.said.clone()).unwrap_or_default());
    let problem = move || Some(folders.with(|shown| shown.problem.clone())).filter(|problem| !problem.is_empty()).unwrap_or_else(failed);

    let where_folder = {
        let win = win.clone();
        switch(places, move |choices| choices_view(&win, choices, picked, move || picked.get(), |id| id))
    };
    let field = {
        let list = list.clone();
        text_input().value(path).placeholder("A folder: ~/code/project").on_key(on_enter(move || list(path.get_untracked().trim().to_string()))).grow(1.0).min_width(0.0)
    };
    let browse = {
        let (list, win) = (list.clone(), win.clone());
        button("Browse").on_click(move || {
            // Here, the desktop's own dialog; its folder comes back into the field.
            if picked.get_untracked().is_empty() {
                win.pick_local_folder();
            } else if browsing.get_untracked() {
                browsing.set(false);
            } else {
                list(path.get_untracked().trim().to_string());
            }
        })
    };
    {
        let chosen = win.shown.folder_chosen;
        effect(move || {
            let (_, chosen) = chosen.get();
            if !chosen.is_empty() {
                untrack(|| path.set(chosen));
            }
        });
    }
    let listing = {
        let (list, theme) = (list.clone(), theme.clone());
        when(move || browsing.get() && !picked.get().is_empty(), move || {
            let (list, theme) = (list.clone(), theme.clone());
            let up = {
                let list = list.clone();
                button("Up").small().ghost().enabled(move || folders.with(|shown| parent_folder(&shown.path) != shown.path)).on_click(move || list(parent_folder(&folders.with_untracked(|shown| shown.path.clone()))))
            };
            let home = {
                let list = list.clone();
                button("Home").small().ghost().on_click(move || list(String::new()))
            };
            let rows = switch(move || folders.get(), move |shown| {
                if shown.waiting {
                    return AnyView::new(row((spinner(), text("Asking…").dim())).gap(space::S).align_center().padding(space::M));
                }
                if shown.path.is_empty() {
                    return nothing();
                }
                if shown.folders.is_empty() {
                    return AnyView::new(row((text("No folders here").dim(),)).padding(space::M));
                }
                let rows: Vec<AnyView> = shown
                    .folders
                    .into_iter()
                    .map(|name| {
                        let list = list.clone();
                        let into = if shown.path.ends_with('/') { format!("{}{name}", shown.path) } else { format!("{}/{name}", shown.path) };
                        let inner = row((icon(Icon::Folder).size(16.0).color(theme.text_dim), text(name).elide().grow(1.0).min_width(0.0))).gap(space::S).align_center().padding_xy(space::S, space::XS);
                        AnyView::new(tinted(&theme, inner, || false, signal(false)).cursor(zax::CursorShape::Pointer).on_click(move || list(into.clone())))
                    })
                    .collect();
                AnyView::new(column(rows))
            });
            let border = super::theme_now().border;
            column((row((home, up)).gap(space::XS), scroll(rows).max_height(LISTED).radius(radius::SMALL).border(1.0, border))).gap(space::XS)
        })
    };
    let where_agent = {
        let win = win.clone();
        switch(agents, move |choices| {
            // Picked: the agent as it would run.
            choices_view(&win, choices, there, move || if agent_there() { "there".to_string() } else { String::new() }, |id| !id.is_empty())
        })
    };

    let free = move || !path.get().trim().is_empty() && !waiting() && place().is_some_and(|choice| choice.why.is_none()) && agents().iter().any(|choice| choice.why.is_none());
    let submit = {
        let win = win.clone();
        move || {
            if let Some(choice) = untrack(place) {
                win.add_folder(choice.place, untrack(agent_there), path.get_untracked().trim().to_string(), moving);
            }
        }
    };
    // What the move means, what it waits for, and how it goes.
    let (moves, act): (AnyView, AnyView) = match (moving, now) {
        (Some(project), Some(now)) => {
            let same_agent = {
                let agent = now.agent_there;
                move || agent_there() == agent
            };
            let to = move || if agent_there() { place().map(|choice| choice.label).unwrap_or_default() } else { "this computer".to_string() };
            let changed = {
                let now = now.clone();
                move || !same_agent() || picked.get() != now.folder_on || path.get().trim().trim_end_matches('/') != now.path.trim_end_matches('/')
            };
            let cant = {
                let win = win.clone();
                std::rc::Rc::new(move || {
                    let key = place().filter(|_| agent_there()).and_then(|choice| match choice.place {
                        FolderPlace::There { key, .. } => key,
                        FolderPlace::Here => None,
                    });
                    win.cant_move(&paired(), project, key.as_deref())
                })
            };
            let ready = {
                let (cant, changed) = (cant.clone(), changed.clone());
                move || free() && changed() && !going() && cant().is_empty() && where_runs.with(|shown| shown.busy.threads == 0 && shown.busy.jobs == 0)
            };
            let line = |said: Rc<dyn Fn() -> String>| {
                let shows = said.clone();
                when(move || !shows().is_empty(), move || {
                    let said = said.clone();
                    fit(text(move || said()).size(typo::META.size).dim())
                })
            };
            // Each with the button that ends what it waits for.
            let waits = |said: Rc<dyn Fn() -> String>, jobs: bool| {
                let (win, shows) = (win.clone(), said.clone());
                when(move || !shows().is_empty(), move || {
                    let (win, said) = (win.clone(), said.clone());
                    row((fit(text(move || said()).size(typo::META.size)).grow(1.0).min_width(0.0), button("Stop them").small().on_click(move || win.stop_busy(jobs)))).gap(space::S).align_center()
                })
            };
            let progress = when(going, move || {
                row((spinner(), fit(text(move || move_shown.with(|shown| shown.as_ref().map(|shown| shown.said.clone()).unwrap_or_default())).size(typo::META.size)))).gap(space::S).align_center()
            });
            let said = column((
                line(Rc::new(move || if going() || !changed() { String::new() } else { said_before(where_runs.with(|shown| shown.threads), !same_agent(), &to()) })),
                line(Rc::new(move || cant())),
                waits(Rc::new(move || where_runs.with(|shown| shown.busy.threads_said())), false),
                waits(Rc::new(move || where_runs.with(|shown| shown.busy.jobs_said(&shown.jobs_on))), true),
                progress,
            ))
            .gap(space::S);
            (AnyView::new(said), AnyView::new(button("Move").primary().icon(Icon::FolderInput).enabled(ready).on_click(submit)))
        }
        _ => (nothing(), AnyView::new(button("Add").primary().icon(Icon::Plus).enabled(free).on_click(submit))),
    };
    let cancel = {
        let win = win.clone();
        // One under way goes on: the page only goes.
        button(move || if going() && moving.is_some() { "Close" } else { "Cancel" }.to_string()).ghost().on_click(move || win.leave_page())
    };
    let body = column((
        section_title("WHERE IS THE FOLDER?"),
        where_folder,
        row((field, browse)).gap(space::S).align_center(),
        fit(banner(problem).tone(Tone::Negative).shown(move || !problem().is_empty())),
        listing,
        section_title("WHERE DOES THE AGENT RUN?"),
        where_agent,
        moves,
        row((column(()).grow(1.0), cancel, act)).gap(space::S).align_center(),
    ))
    .gap(space::M);
    let title = move || if moving.is_some() { where_runs.with(|shown| format!("Where {} runs", shown.title)) } else { "Add project".to_string() };
    page_frame(column((page_head(win, title), page_body(body)))).background(theme.canvas)
}

/// One question's computers, one of them picked: each with what picking it means, or, greyed, why
/// it can't be, and Retry for one that may be able to later.
fn choices_view<T: Clone + PartialEq + 'static>(win: &Shared, choices: Vec<Choice>, pick: Signal<T>, now: impl Fn() -> String + Copy + 'static, value: fn(String) -> T) -> AnyView {
    let theme = super::theme_now();
    let of_agent = choices.iter().any(|choice| choice.detail.contains("accounts"));
    let rows: Vec<AnyView> = choices
        .into_iter()
        .map(|choice| {
            let id = id_of(&choice.place);
            // The agent's question has only "here" and "there".
            let mine = if of_agent && !id.is_empty() { "there".to_string() } else { id.clone() };
            let can = choice.why.is_none();
            let on = {
                let mine = mine.clone();
                move || can && now() == mine
            };
            let (accent, border, faint) = (theme.accent, theme.border_strong, theme.text_faint);
            let dot = {
                let (on, ring) = (on.clone(), on);
                column((column(()).size(6.0, 6.0).radius(radius::FULL).background(move || if on() { accent } else { [0.0; 4] }),))
                    .size(14.0, 14.0)
                    .align_center()
                    .justify_center()
                    .radius(radius::FULL)
                    .border(1.5, move || if ring() { accent } else { border })
            };
            let label = rich(vec![span(choice.label.clone()).weight(500)]).size(typo::UI).color(if can { theme.text } else { faint });
            let said = choice.why.clone().unwrap_or_else(|| choice.detail.clone());
            let under: AnyView = if said.is_empty() { nothing() } else { AnyView::new(fit(text(said).size(typo::META.size).color(if can { theme.text_dim } else { faint }))) };
            let words = column((label, under)).gap(2.0).grow(1.0).min_width(0.0);
            let retry: AnyView = match (&choice.why, &choice.place) {
                (Some(why), FolderPlace::There { key: Some(key), .. }) if !why.starts_with("A folder here") => {
                    let (win, key) = (win.clone(), key.clone());
                    AnyView::new(button("Retry").small().ghost().on_click(move || {
                        win.send_to(&Origin::Here, Command::CheckComputers);
                        win.retry_computer(&key);
                    }))
                }
                _ => nothing(),
            };
            let line = row((dot, words, retry)).gap(space::S).align_center().padding_xy(space::S, space::XS);
            if !can {
                return AnyView::new(line);
            }
            AnyView::new(tinted(&theme, line, || false, signal(false)).cursor(zax::CursorShape::Pointer).on_click(move || pick.set(value(mine.clone()))))
        })
        .collect();
    AnyView::new(column(rows).gap(2.0))
}

/// The folder `path` is in: `/a/b` → `/a`.
fn parent_folder(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(at) => match trimmed[..at].trim_end_matches('/') {
            "" => "/".to_owned(),
            parent => parent.to_owned(),
        },
        // `/` itself.
        None if path.starts_with('/') => "/".to_owned(),
        None => trimmed.to_owned(),
    }
}
