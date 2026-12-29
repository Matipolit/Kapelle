# Kapelle: a default model, drafts that last, `@` files, searching messages

Date: 2026-12-29 · Status: approved

Four small features, built in this order, each in commits of its own. No
change of the database's format; they land together as a patch version.

## 1. Default model

**Why:** a new thread always starts with Claude. The default is in
`config.json` (`defaultModel`) and nowhere in the window.

- Settings → Chats has a row "Default model" *(the user's words)*: the
  agent and its model, and the model's effort where it has one.
- It counts for new threads. Existing ones keep theirs. A project whose
  agent runs on another computer takes that computer's default, as now.
- The `/` list is the thread's own agent's. Until now it was the default
  agent's, for every thread of the project.
- A paired device can't change it, as it can't change any setting.

Non-goals: a default per project; the default permission mode in Settings.

## 2. Drafts

**Why:** what was typed and not sent is lost when the window closes.

- The text, images and files held for each thread are written to the disk
  about a second after the last change, and when the window closes.
- Sending the message, or deleting the thread, removes them.
- The thread "+" opens in a project is remembered as well, or the draft of
  a thread never sent to could not be found again.
- The files are readable by the user alone. They are the window's, not the
  service's: a window on another Kapelle keeps its own.

Non-goals: the phone's drafts; an edit half made in a review card; a
half-typed secret (never written down).

## 3. `@` files

**Why:** naming a file to the agent means typing its path, or opening the
reader.

- `@` at the start of a word in the composer offers the project's files and
  folders, best match first; the one taken is put in as `@path`, from the
  project's folder.
- Hidden files and those git ignores are left out, as Grep leaves them.
- It works for a folder on another computer, whose Kapelle must have this
  version; an older one offers nothing.
- To find out first: what each agent makes of `@path`, above all where its
  own working folder isn't the project's.

Non-goals: files outside the project; the phone.

## 4. Searching messages

**Why:** the filter knows titles only, and a chat is often remembered by
what was said in it.

- "Include message text" is a checkbox under the filter, there while the
  filter is used; off at first, and remembered.
- Searched are the user's messages and the agents' replies: not what tools
  put out, not reasoning, not subagents'.
- A thread matches by its title and project as before, or when one message
  holds every word, in any letter case (Polish letters too). It then has a
  line of the text found, and a click opens the thread at that message.
- It runs beside the service's own work, and a newer search replaces an
  older one.
- Each paired computer searches its own threads; an older one is searched
  by title alone.

Non-goals: the phone; ranking; operators or quotes.

## Approaches

- **Search:** reading the messages at each search (chosen) or a full-text
  index. Measured on the user's database (226 threads, 386 MB, 12 MB of it
  messages), reading takes about 0.3 s. An index is faster, but has to be
  kept in step, and changes the database's format.
- **Drafts:** a file per thread beside the window's own state (chosen), in
  `ui.json`, or in the service's database. `ui.json` is written whole at
  every fold, and a draft may hold 14 MB of images; the database would take
  a protocol of its own for what only one window needs.
- **`@` files:** the list fetched once and matched in the window as one
  types (chosen), or asked of the service at every key. The second is slow
  on another computer.
