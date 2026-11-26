# Kapelle: scratch chats

Date: 2026-11-26 · Status: approved by the user

## Intent

A chat that belongs to no project, for the machine chores and questions
the user used T3 Code's "No project" for (the TV, Teams, the SSD,
Tempo: 48 such chats in T3). Each gets its own empty folder, as in T3, so
what an agent writes for one chat stays apart from the next. Built before
the T3 import (`2026-11-26-kapelle-t3-import-design.md`), which brings
T3's scratch chats into it, each with its existing folder.

## Goals

- A "Scratch" group in the sidebar, made and kept by Kapelle: listed like
  a project, its threads under it, a `+` on it. It can't be renamed or
  removed and has no folder to pick.
- "New scratch chat" at the top of the sidebar, and the group's `+`.
- A scratch chat's folder is made when its first message is sent:
  `<date>-<first words>-<short id>` (T3's naming, e.g.
  `2026-11-26-check-the-lg-tv-3afed489`), under
  `~/.local/share/kapelle/scratch/` (per profile, beside the database).
- A thread can name its own folder, which wins over its project's.
  Only scratch chats set it; the T3 import will set it to the T3 folder.

## Non-goals

- Scratch chats on another machine (remote projects): the Scratch group
  is this machine's.
- Turning a scratch chat into a project, or moving threads between
  projects.
- Cleaning up scratch folders.

## Anti-goals

- **Never delete a scratch folder.** Deleting a chat leaves its folder,
  as removing a project leaves the project's folder (the core design's
  "never change a project's files itself").
- **Never let two chats share a folder.** The short id makes the name
  unique; if it exists anyway, another id is drawn.

## Approaches

1. **A Kapelle-kept Scratch project, and a thread's own folder that wins
   over its project's** — chosen by the user. One sidebar group however
   many chats; each chat still runs in its own folder, so Claude Code's
   sessions (filed by folder) resume, the imported T3 ones included.
2. **One shared scratch folder for all scratch chats.** Simplest, but
   chats' files mix, and imported T3 scratch chats couldn't resume their
   sessions (they ran in separate folders). Rejected.
3. **Each scratch chat a project of its own.** No model change, but up to
   one sidebar project per chat (30 from T3 alone). Rejected.

## Design

- **Model.** `Project` gains a `scratch: bool` (serde default `false`);
  `Thread` gains `folder: Option<PathBuf>` (serde default `None`). Both
  live in the JSON bodies, so no schema change. The thread's working
  folder is `thread.folder` if set, else the project's path, everywhere
  a thread's folder is used (starting the agent, reading files and images
  an agent names, the slash-command list).
- **The Scratch project** is made on first use (the first scratch chat,
  or the import), titled "Scratch", path the scratch root, this machine.
  The window hides Rename, Change colour and Remove for it. *(My call: made
  on first use, so a Kapelle without scratch chats shows no empty group.)*
  Its id is made once per profile and kept in the database (beside the
  machine id), so the window can open an unsent scratch chat before the
  project exists. The sidebar hides it again while it has no threads.
- **The folder** is made when the first message is sent, before the
  agent starts; the first words come from that message, lower-cased,
  non-letters to `-`, at most 5 words. A failure to make it is a send
  failure (text handed back, error shown), as any failed start is.
- **Slash commands** for a scratch chat not yet sent are listed in the
  scratch root.

## Left to the builder

- Where in the sidebar the Scratch group sits relative to projects (by
  last use, as projects are, unless that reads badly).
- How "New scratch chat" opens an unsent thread, following how a
  project's `+` does it today.
