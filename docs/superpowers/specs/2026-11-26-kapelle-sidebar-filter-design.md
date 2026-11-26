# Kapelle: filtering the sidebar

Date: 2026-11-26 · Status: approved

## Intent

The T3 import brings in about 240 chats, most of them old enough to land
under Settled. Without a way to look a thread up by name, an imported chat
is as good as lost. Needed before the import.

## Goals

- A "Filter threads…" field at the top of the sidebar, under "New scratch
  chat". Ctrl+K puts the cursor in it; Esc clears it.
- While it has text, the sidebar shows only the threads whose title, or
  whose project's title, contains every word typed, in any letter case.
  The Working section is filtered the same way.
- While filtering, every project with a match is open and its Settled
  group unfolded, so every match is in sight; projects without one are
  hidden. Folding is left as it was and comes back when the field is
  cleared; clicking a project or a Settled row while filtering does
  nothing. *(My call.)*
- No match: the list says "No threads match".

## Non-goals

- Searching what was said in a thread (full text). Later, if titles
  aren't enough.
- Remembering the filter across restarts.

## Approaches

1. **Filter in `view::sidebar`, the text kept by the window** — chosen.
   The sidebar's rows are already made from what the service last said,
   in the app (`Ui::refresh_sidebar`); the filter is one more input, and
   is testable in the core without Qt.
2. Filter in QML over the existing rows. Can't unfold groups or hide
   empty projects without re-deriving the row logic. Rejected.
3. Ask the service. It holds nothing the window doesn't. Rejected.

## Design

- `view::sidebar(projects, threads, folds, filter: &str)`. The filter is
  split on whitespace and lower-cased; a thread matches when each word is
  in its title or its project's title (lower-cased). An empty filter
  changes nothing.
- `Ui` keeps the text; a `set_filter(text)` slot stores it and refreshes
  the sidebar; `toggle_fold` does nothing while it is set. The session
  object tells QML whether a filter is set, for the placeholder.
- `Sidebar.qml`: a `Kirigami.SearchField` (its own clear button), the
  Ctrl+K shortcut, Esc clearing it, the empty-list message.
