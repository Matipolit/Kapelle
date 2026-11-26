# Claude Code 2.1.332's Read, Edit, Write and Bash, recorded

Made by `tools/probe_claude.py --raw DIR tools` (Haiku, `bypassPermissions`,
`--strict-mcp-config --setting-sources ""`, one exact tool call per turn),
then copied from `DIR/{read,edit,write,bash}.json` unchanged. Each step's
text was checked against the tool_result Claude Code sent to the API (from
the session transcript); they were identical. The edit and write groups were
also run in `acceptEdits`, with identical results. NOTES.md, "Claude Code's
file and shell tools (2.1.332)", says what the recordings show.

## Format

Each file is a JSON array of cases:

```json
{"name": "edit-changed-on-disk",
 "setup": {"files": {"moving.txt": "one\n"}},
 "steps": [{"tool": "Read", "input": {...}, "output": "...", "is_error": false},
           {"disk": {"files": {"moving.txt": "one\ntwo\n"}}},
           {"tool": "Edit", "input": {...}, "output": "...", "is_error": false}],
 "after": {"files": {"moving.txt": "ONE\ntwo\n"}}}
```

- A case runs in a new empty folder, `$DIR`, with `setup.files` written into
  it (paths relative to `$DIR`), and in a new session: nothing has been read
  before its first step. In the recording all cases of a file shared one
  session and one folder, with file names unique per case, so no case saw
  another's files or reads. The Bash cases also shared one shell: each
  started in `$DIR`.
- A file's content is a string (UTF-8), `{"base64": "..."}` for other bytes,
  or `{"generated": ...}` for a big file, made as:
  - `{"lines": N, "prefix": P, "width": W, "suffix": S}`: lines 1 to N, each
    `P` + the number zero-padded to `W` digits (`0`: no padding) + `S` + `\n`.
  - `{"png": [w, h], "rgb": [r, g, b], "zlib_level": 0}`: a PNG of one colour,
    8-bit RGB, no interlace, one IDAT of the rows (filter byte 0 each)
    compressed at that zlib level. Any zlib encoder will do: only the size
    matters (3 961 468 bytes from Python's zlib for 1200x1100 at level 0).
- A step is a tool call (`tool`, `input`, `output`, `is_error`) or a change
  made between two calls: `{"disk": {"files": {...}}}` writes those files,
  `{"disk": {"touch": [path, ...]}}` moves their mtime forward without
  changing them. The recording waited 1.1 s before each change.
- `input` is what the model sent, with `$DIR` for the folder. The model added
  `"replace_all": false` to every Edit it was not asked to give it.
- `output` is the tool_result text the model got. When the result held other
  blocks, `content` lists them: an image is
  `{"type": "image", "media_type": "image/png", "data": D}` where `D` is
  `$FILE_BASE64:<path>` (exactly the base64 of that setup file) or `$ANY` (a
  re-encoded image); `output` is then the blocks' text joined (here empty).
- `reminder` is text Claude Code sent next to the result, in the same user
  message, as a `<system-reminder>` (not inside the tool_result). Kapelle's
  MCP tools can only answer with the result, so a reminder that matters has
  to become part of the result's text.
- `exact: false` marks a step whose output depends on Anthropic's tokenizer
  (Read cut by a token count); its `output` keeps the first lines and ends
  in `$REST`.
- `after.files` is every file the case set up or changed, as it was after
  the last step; `after.gone` lists set-up files that no longer existed.
- `notice` (Bash) is the message Claude Code put in the conversation when a
  background command ended. Claude Code then started a turn by itself.

## Placeholders

Everything that changed from run to run is replaced; comparing a recording
with Kapelle's text means turning the recording into a pattern:

- `$DIR`: the case's folder (absolute, no trailing slash).
- `$ANY`: any non-empty text within one line, matched lazily (regex
  `[^\n]+?`). Used for job ids, Claude Code's own output-file paths, tool-use
  ids, and the token counts and line numbers of a token-cut Read.
- `$REST`: any text to the end, newlines included (regex `[\s\S]*`).
- In `content`, `$FILE_BASE64:<path>` and `$ANY` as described above.

Everything else is literal. Two runs (23:3x and 23:4x on 2026-11-25) gave the
same text after these replacements.
