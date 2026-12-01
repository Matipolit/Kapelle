# Kapelle: the composer shows Markdown as it will look

Date: 2026-12-01 · Status: approved

## Intent

Today the composer colours its text with KSyntaxHighlighting's Markdown
definition, which is Kate's and is meant for `.md` files. In a chat message
it misfires: the first line `Question: …` is taken as file metadata,
`foo::bar` as an emoji, `Vec<String>` as an HTML tag, and `2*3*4` turns
italic. Its colours come from a code theme, and its rules aren't the ones
the sent message is rendered by (`pulldown-cmark`). It feels random.

The composer should instead look like the message will: bold is bold,
`# A heading` is a larger heading, a link shows as its text. The Markdown
symbols are hidden on every line except the one the cursor is on, where
they show, dimmed, for editing (as in Obsidian's live preview). A
throwaway test (scratchpad, 2026-12-01) showed the hiding works, and the
user found it much better than today's.

## Goals

- What is typed is what is sent: the text stays plain Markdown, and only
  how it is drawn changes.
- Styled by the same parser and options as sent messages
  (`crates/core/src/markdown.rs`), so the composer and the chat agree.
- The symbols of inline Markdown take no room on lines the cursor isn't
  on, and show dimmed on the cursor's line.
- No added latency you could feel. Styling is applied in the same step
  that inserts the character, never a frame later. The test measured
  ~1.2 ms from key press to frame with styling, against ~1.0 ms without.
  Kapelle's own window is measured the same way before this is merged,
  with the agent idle and with it streaming.
- Colours and fonts from the Kirigami theme, light and dark.

## Non-goals

- Editing rendered text (Typora-style). Converting rich text back to
  Markdown rewrites what was typed.
- Drawing what plain text can't show: bullets in place of `-`, quote bars,
  table grids, images.
- Language colours inside fenced code. Kapelle reaches KSyntaxHighlighting
  only through its QML module, and the C++ headers aren't a build
  dependency today. This can come later.

## Approaches

1. **Character formats on the plain-text box**: chosen. A
   `QSyntaxHighlighter` on the `TextArea`'s document applies formats that
   Rust works out with `pulldown-cmark`. Symbols are hidden with a
   negative letter spacing equal to their own width, plus a transparent
   colour. The test proved this.
2. A rendered layer drawn over the text box: dropped. Clicks, the cursor
   and selections would have to be mapped between two layouts.
3. One editor per line: dropped. It breaks selecting across lines,
   multi-line paste and undo.

## What is styled

| Markdown | Shown as | Symbols (off the cursor's line) |
|---|---|---|
| `**x**`, `*x*`, `~~x~~` | bold, italic, struck through | hidden |
| `` `x` `` | monospace on a faint background | backticks hidden |
| `# x` … `###### x` | bold; H1 1.5×, H2 1.3×, H3 1.15×, H4–6 1× | `#`s and the space hidden |
| `[text](url)`, `<url>`, `![alt](path)` | text in the link colour, underlined | brackets and URL hidden |
| `\*` (escapes) | the character | backslash hidden |
| fenced code (lines between fences) | monospace | fence lines always shown, dimmed |
| `- `, `1. `, `> `, `[ ]`, table pipes, `---` | as typed | always shown, dimmed |

"The cursor's line" is the logical line (between newlines), however many
rows it wraps to. Inline symbols are found generically: inside a paragraph
or heading, any character that no text or break event covers is a symbol,
and so are the backticks at the ends of an inline code event. That covers
emphasis, headings' `#`s, links, escapes and whatever else the parser
adds, without a rule per construct.

## How it is built

- **`kapelle-core`**: `markdown::styles(source) -> Vec<Style>`, the
  same parser and options as `placed`. Each entry is a range in UTF-16
  units (Qt's string positions) with a kind: strong, emphasis, strike,
  code, heading level, link, code block, symbol (hidden off the cursor's
  line), or block symbol (always dimmed). Unit-tested on its own,
  including text with characters outside the Basic Multilingual Plane
  and Polish letters.
- **`crates/app`**: `composer_style.{h,cpp,rs}`, following the pattern
  of `clipboard` and `activities`. A `QSyntaxHighlighter` subclass, moc'd
  as `activities_watcher.h` is, and registered as a QML type before
  `Main.qml` loads. It takes the `TextArea`'s `textDocument`, its cursor
  position, and the theme's colours and fixed-width font. It reaches the
  parser through a cxx `extern "Rust"` function.
- **Order of work on a key press**, all inside the document's
  `contentsChange`, before anything is drawn:
  1. The whole text is parsed again. A message is small; the test
     measured 12 µs of styling per key press.
  2. The new formats are compared with the last ones, line by line.
  3. The highlighter styles the edited line, then re-styles only the
     other lines whose formats changed (an opened or closed fence, a
     `**` closed on a later line).

  Neighbouring ranges with the same format are merged, so Qt lays each
  line out in as few pieces as it can.
- **Cursor moves** re-style only the line left and the line entered.
- **`Composer.qml`**: the `Loader` of `rows/Highlighter.qml` is replaced
  by the new type. `Highlighter.qml` stays for code rows.
- **`build.rs`**: adds the new files, the moc run, and Qt's `Quick`
  module (for `QQuickTextDocument`).

## Left to the builder

- Exact colours: dimmed symbols in the theme's disabled text colour,
  links in its link colour, the code background as a faint tint of the
  text colour.
- When a very long draft (a pasted log of hundreds of kilobytes) makes
  the parse on every key press measurable, re-parse only from the
  edited block's top-level element. Measure first; don't build it ahead
  of need.
