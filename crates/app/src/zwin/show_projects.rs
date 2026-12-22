//! "Show projects…": the projects a paired computer has, each with a switch for listing it in its
//! section of the sidebar here, in the profile shown. The window is connected to that computer
//! while the page shows (`Win::sync_computers`).

use kapelle_core::model::Project;
use kapelle_core::window::computers::{Reach, is_shown};
use zax::reactive::{effect, signal, untrack};
use zax::{AnyView, View, ViewExt, button, column, rich, row, space, span, spinner, switch, text, toggle};

use super::machines::{page_body, page_frame};
use super::parts::{hairline_panel, letter_tile, page_head, section_overline, typo};
use super::state::Shared;

/// `key`: the computer.
pub fn page(win: Shared, key: String) -> impl View + use<> {
    let theme = super::theme_now();
    let (access, computers) = (win.shown.remote_access, win.shown.computers);
    let paired = {
        let key = key.clone();
        move || access.with(|access| access.as_ref().and_then(|access| access.paired.iter().find(|paired| paired.key == key).map(|paired| (paired.name.clone(), paired.allows))))
    };
    let name = {
        let paired = paired.clone();
        move || paired().map(|(name, _)| name).unwrap_or_default()
    };
    // What the page says: it lets nothing be seen, isn't reached, or its projects.
    let state = {
        let (key, paired) = (key.clone(), paired.clone());
        move || {
            let refused = paired().and_then(|(_, allows)| allows).is_some_and(|allows| !allows.steer);
            let computer = computers.with(|all| all.iter().find(|computer| computer.key == key).map(|computer| (computer.reach.clone(), computer.seen, computer.projects.clone())));
            (refused, computer)
        }
    };
    let body = {
        let (win, name) = (win.clone(), name.clone());
        switch(state, move |(refused, computer)| {
            let name = untrack(&name);
            if refused {
                return AnyView::new(text(format!("{name} doesn't let this computer see its threads. Turn that on in Settings → Computers on {name}.")).dim());
            }
            let (reach, seen, mut projects) = computer.unwrap_or((Reach::Connecting, false, Vec::new()));
            if let Reach::Unreachable(why) = reach {
                let (win, key) = (win.clone(), key.clone());
                return AnyView::new(row((column((text(format!("{name} isn't reachable")), text(why).dim().size(typo::META.size))).gap(2.0).grow(1.0).min_width(0.0), button("Retry").small().on_click(move || win.retry_computer(&key)))).gap(space::S).align_center());
            }
            if !seen {
                return AnyView::new(row((spinner(), text(format!("Connecting to {name}…")).dim())).gap(space::S).align_center());
            }
            projects.retain(|project| !project.scratch);
            if projects.is_empty() {
                return AnyView::new(text(format!("{name} has no projects yet. Add one there, or with Add project here.")).dim());
            }
            projects.sort_by_key(|project| std::cmp::Reverse(project.last_used_at));
            let rows: Vec<AnyView> = projects.into_iter().map(|project| project_line(&win, &key, project)).collect();
            AnyView::new(column((section_overline("SHOWN HERE"), hairline_panel(rows))).gap(space::S))
        })
    };
    page_frame(column((page_head(win, move || format!("Projects on {}", name())), page_body(body)))).background(theme.canvas)
}

fn project_line(win: &Shared, key: &str, project: Project) -> AnyView {
    let theme = super::theme_now();
    let shown = win.shown.shown_projects;
    let is_on = {
        let (win, key, id) = (win.clone(), key.to_string(), project.id);
        move || shown.with(|shown| is_shown(shown, &key, id, win.shown_profile(), &win.profiles()))
    };
    // The switch follows what is shown, and the user's flips change it.
    let on = signal(untrack(&is_on));
    effect(move || {
        let now = is_on();
        untrack(|| {
            if on.get() != now {
                on.set(now);
            }
        });
    });
    {
        let (win, key, project) = (win.clone(), key.to_string(), project.clone());
        effect(move || {
            let now = on.get();
            untrack(|| win.show_project(&key, &project, now));
        });
    }
    let (title, colour) = (project.title.clone(), project.color.map_or(-1, i32::from));
    let path = project.path.display().to_string();
    let words = column((rich(vec![span(project.title.clone()).weight(500)]).size(typo::UI).elide(), text(path).size(typo::META.size).color(theme.text_dim).elide())).gap(1.0).grow(1.0).min_width(0.0);
    AnyView::new(row((letter_tile(&theme, move || title.clone(), move || colour, 18.0), words, toggle(on))).gap(space::S).align_center().padding_xy(space::M, space::S))
}
