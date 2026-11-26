# Kapelle: hiding the sidebar

Date: 2026-11-26 · Status: approved

## Intent

The sidebar can be put away to give the chat the whole window, and gets
out of the way by itself when the window is narrow. Built before profiles
(`2026-11-26-kapelle-profiles-design.md`), whose switcher sits in the
sidebar.

## Goals

- A button at the left end of the chat's title bar hides and shows the
  sidebar (`sidebar-collapse-left` / `sidebar-expand-left`), and F9 does
  the same, as in Dolphin. *(My call: F9.)*
- Below a width where the sidebar and a usable chat don't both fit (the
  sidebar's minimum plus about 30 grid units for the chat, ~720 px), the
  sidebar hides by itself. The button then opens it **over** the chat,
  from the left, with the chat dimmed; picking a thread, Esc or a click on
  the chat closes it again.
- Widening the window brings back what the user last chose. Hiding by
  itself doesn't change that choice.
- Kapelle remembers across restarts whether the sidebar is hidden, and
  how wide it was (`ui.json`). *(My call: the width too.)*
- The title bar shows while the sidebar is hidden even with no thread
  open, so the button is always there.
- While the sidebar is hidden, the button carries the number of chats
  waiting for the user (a question or a permission prompt), so nothing
  waits unseen; with profiles, in every profile. *(My call.)*

## Non-goals

- A narrow "icons only" sidebar.
- Hiding anything other than the sidebar.

## Approaches

1. **Keep the split view and add a hide button**: chosen by the user.
   Dragging to resize stays; narrow windows get the sidebar as an
   overlay.
2. **Kirigami's global drawer.** Narrow windows for free, but it loses
   dragging to resize and looks unlike the rest. Rejected.

## Design

- `Main.qml`: a `sidebarHidden` property, saved; a `narrow` one from the
  window's width. The split view's sidebar pane is shown when
  `!sidebarHidden && !narrow`. In narrow windows a `QQC2.Drawer` (edge
  left, modal) holds the sidebar. There is one `Sidebar`, moved between
  the pane and the drawer, so its filter and scroll position are kept.
- The button lives in `ChatView`'s toolbar. In a narrow window it opens
  the drawer, otherwise it flips `sidebarHidden`. A `Shortcut` for F9
  does the same.
- `ui.json` gains `sidebarHidden` and `sidebarWidth` (serde default) next
  to the folds. Older Kapelles ignore them.

## Left to the builder

- Whether the drawer is the sidebar's saved width or a fixed one.
- How the single `Sidebar` moves between the pane and the drawer
  (reparenting, or loading it in one place at a time if that's simpler and
  loses nothing).
