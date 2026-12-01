# A file change shows its diff

## Why

Opening an Edit row shows the tool's input as pretty-printed JSON: the old and
new text as escaped strings with `\n` in them. What the agent changed can't be
read at a glance. The user wants to see the change itself: lines taken out in
red, lines put in green.

## Goals

- An opened file-change row shows a diff in place of the Input JSON, for
  every chat, old ones included.
- Removed lines are red with `-`, added lines green with `+`, and lines the
  edit kept as they were are plain context.
- The diff's text can be selected and copied, as the Input can now.

## Non-goals

- Line numbers, and context taken from the file (that would mean keeping
  Claude Code's patch: version B, not chosen).
- Highlighting by language inside the diff.
- Changes to how the row looks while closed (title, `+N −N`, status).

## Approaches

- **A: from the tool's input** (chosen). The diff is worked out from
  `old_string`/`new_string` (or the content written), which every stored
  item already has. Works on all chats, needs no change to what's stored,
  and works for Kapelle's own `mcp__kapelle__Edit`/`Write`, which come
  with no patch. No line numbers.
- **B: keep Claude Code's patch** (not chosen). Line numbers and three lines
  of surrounding file, but only for edits made from now on, and a new
  field in stored items.

## The design

- **Where it's worked out:** in `view.rs`, when a `ToolCall` with
  `ToolKind::FileChange` is rendered opened. The Input JSON is parsed; if
  it holds a change Kapelle understands, a diff row takes the Input row's
  place. If it doesn't parse, or the tool is one it doesn't know, the
  Input shows as now.
- **What it understands:**
  - `Edit` (Claude Code's and `mcp__kapelle__Edit`): a line diff of
    `old_string` against `new_string`. `replace_all: true` gets the same
    diff, its title saying every occurrence was replaced.
  - `Write`: the content, every line added.
  - `NotebookEdit`: `new_source` as added lines. A cell deleted
    (`edit_mode: delete`) says nothing of what it held: Input as now.
  - A unified diff already in a T3-imported change's Output (it has a
    line starting `@@`): shown as the diff row in the Output's place, as
    it is (its `---`/`+++`/`@@` headers included).
- **The line diff:** longest common subsequence over lines, so unchanged
  lines inside an edit show as context rather than as `-` and `+`. Edits
  are small; past a size where that gets slow (say 2000 × 2000 lines) it
  falls back to trimming equal lines at both ends and showing the middle
  as removed then added.
- **Long diffs:** cut to `OUTPUT_LINES` with the existing "Show all (N more
  lines)" button, as Output is.
- **Output:** unchanged; it can carry notes worth seeing (the
  "modified on disk" warning).
- **The row:** a new `RowKind::Diff` titled "Change" ("Change, every
  occurrence" for `replace_all`), its `text` the diff as a unified diff's
  body: each line prefixed `+`, `-` or ` `. A new `rows/DiffRow.qml` draws
  it in the fixed font, each added/removed line with a faint full-width
  tint (`positiveBackgroundColor` / `negativeBackgroundColor`), the text
  coloured by KSyntaxHighlighting's Diff definition where it's installed
  (as code is). Selectable with the chat's one selection, as Input is;
  copied, it's the text as shown.

## Left to the builder

- How the QML draws per-line tints while staying selectable (a `TextEdit`
  over a column of tint rectangles laid out by line, or rich text).
- The exact size limit for the fallback.
