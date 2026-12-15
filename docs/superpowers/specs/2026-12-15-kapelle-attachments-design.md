# Kapelle: attaching files to a message

Date: 2026-12-15 · Status: built overnight, for review (what building it
changed is marked "Built:")

## Intent

The core design's stage 3. Pasting images (2026-11-26) covers
screenshots; a log, a PDF, a CSV or a photo on disk still has to be
described or its path typed. A message should take files the way it takes
pasted images: picked or dropped, shown before it goes, kept in the
thread, and put where the agent can read them.

## Goals

- A paperclip button by the composer opens a file picker (several files
  at once); files dropped on the chat or the composer are attached too.
- Images (that Qt can read) become pasted images, exactly as Ctrl+V's:
  scaled, encoded, shown as thumbnails, sent as image blocks.
- Any other file shows above the composer as a chip (name, size, × to
  remove) until sent, and as a chip in the sent message afterwards, today
  and after a restart.
- Files travel as bytes in `Command::Send`, never as a path on the
  window's machine: a window on another computer (remote access is being
  built alongside) sends them just as well.
- The agent is told the files' paths, names and sizes and reads them with
  its own tools. In a project on another machine the files are first
  copied there, through the link, and the agent is told where they are on
  that machine.
- Queued, held and handed-back messages keep their files; a new session
  given the thread's history sees them named, with their paths.
- The database format doesn't change.

## Non-goals

- Inlining file contents in the message. *(My call: every agent has a
  read tool, Antigravity takes messages of limited length and a handed
  history repeats every message; a path costs a tool call and nothing
  else.)*
- Document blocks for PDFs (the API has them; Claude Code's stream-json
  input isn't documented to pass them on, and Codex/agy have no
  equivalent). Claude Code reads PDFs with Read anyway.
- Deleting the copies on another machine with their thread. *(Built:
  the thread's folder here is deleted with it, as it is the thread's
  alone; pasted images, in one folder for all threads, still stay.)*
- Attaching a folder.

## Approaches

1. **Like pasted images: saved as files, linked from the message's
   Markdown** — chosen. A file is written to
   `data_dir/attached/<thread>/<name>` and a link
   `[name](<path> "size")` joins the message's text, one line per file.
   Everything that carries a message's text (queue, held messages,
   `SendFailed`, the resend after a lost conversation, the handed
   history) carries its files with it, and nothing new is stored.
2. A new `attachments` field on `UserMessage` and `QueuedMessage` with
   serde defaults. No schema bump either, but every path that moves a
   message's text around needs the second field, which is what the
   paste-images design rejected. Rejected for the same reason.

## Design

- **Wire (`model.rs`, `protocol.rs`):** `AttachedFile { name, data }`
  (base64). `Command::Send` gains `files: Vec<AttachedFile>` and
  `Event::SendFailed` gains `files`, both `#[serde(default)]`: an older
  window's commands still read.
- **Limits:** at most 10 MiB per file *(my call: the task suggested
  20 MiB, but the link's frame is 16 MiB and a file for a PC project
  goes in one frame; 10 MiB is also about 14 MB of base64 in a
  command)*. The composer holds at most 14 MiB of base64 across a
  message's images and files, so a `Send` fits a frame. Empty files are
  taken. The service refuses a bigger or broken file with `SendFailed`
  ("report.pdf is too large to attach (12.3 MB; 10.5 MB at most).") and nothing of
  the message is kept.
- **Names:** only the name's last component, with `/`, `\`, `<`, `>`,
  control characters and newlines made `_`; an empty or dot name becomes
  `file`. A name already in the thread's folder gets ` (2)`, ` (3)`… before
  its extension.
- **Service, on `Send`:** after the pasted images, each file is written to
  `attached/<thread>/` and its link added after the text (before it if the
  text leaves a code block open, as for images); a failure removes what
  was written and hands the message back whole. *(Built: so does any
  later refusal, the agent not starting say: what was saved goes, and the
  text, images and files go back as they were sent.)*
- **Telling the agent (`attached::for_agent`):** when the message is
  handed to the agent, its attachment links (only those in the attached
  folder) are taken out of the text and a block is put after it:

  ```
  Attached files (read them with your tools when you need them):
  - report.pdf (12.3 KB): /home/u/.local/share/kapelle/attached/<thread>/report.pdf
  ```

  A file that is gone is listed as missing. Images go as image blocks, as
  before.
- **Projects on another machine:** before the message is handed over,
  each file is sent with a new `Request::PutFile { thread, name, data }`
  (additive, numbered 12) and the PC answers `Reply::FilePath(path)` (13),
  having written it to its own `data_dir/attached/<thread>/<name>`. The
  message goes to the agent when every file is answered, naming the PC's
  paths; a file that couldn't be copied is listed as not copied, with
  why, and the turn goes on. *(Built: each file is waited for the usual
  `ask_wait` plus a second per 100 KB sent before and with it.)* A PC
  whose Kapelle is too old answers that it
  doesn't know the request; the file is then listed as not copied, saying
  that machine's Kapelle needs updating.
- **Handed history:** earlier messages' files are listed after their text
  as `[Attached files: name (size) at path]`, the path on this computer.
  *(My call: good enough for the agent to know what was attached; in a PC
  project it can ask for a file again.)*
- **Reading without asking (built, after a live check):** Claude Code in
  the Ask mode asks before reading outside its folder, so a session here
  gets a read-only rule for `<data_dir>/attached` in its `--settings`. On
  a PC, a `kapelle` `Read` of a path a thread's file was copied to is let
  through unasked.
- **Thread view (`view.rs`):** a user message's links shaped like
  attachments (a title, an absolute path whose folder's folder is named
  `attached`) are taken out of its text and shown as one row of chips
  (`RowKind::Attached`, `data: [{name, size, path}]`). The window doesn't
  know the service's data folder (it may be on another computer), hence
  the shape. Clicking a chip opens the file when it is on this computer.
- **Window:** `Backend.attach(urls)` reads the files: an image Qt reads is
  encoded as a pasted one (`clipboard::image_file`), anything else is read
  whole (refused over 10 MiB, or if it is a folder or unreadable) and
  returned as `{name, size, data}`. The composer keeps pending files per
  thread with the draft, as it keeps images; Send is enabled with text,
  images or files. `Backend.send(text, images, files)`.
- **Titles:** a first message that is only files is titled by the first
  file's name.
- **Queued messages** show their files' names on a last line
  (`Attached: a.txt, b.log`).

## Left to the builder

- Chip look (Kirigami `Chip` or a small frame), the drop highlight.
- Whether the picker remembers its last folder (Qt's default does).
