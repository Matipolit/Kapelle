# Kapelle: pasting images into a message

Date: 2026-11-26 · Status: approved

## Intent

A screenshot says what a paragraph can't: a broken layout, an error
dialog. Ctrl+V in the composer should take an image from the clipboard,
send it to Claude with the message so the model sees it as an image, and
keep it in the thread like any other message.

## Goals

- Ctrl+V (and Shift+Insert) in the composer with an image on the
  clipboard adds it to the message; with text on the clipboard, pasting
  works as before. Several images per message.
- Images waiting to be sent show as thumbnails above the text, each with
  a button to remove it. A message may be images alone.
- Claude gets each image as an image content block, as when pasting into
  Claude Code itself; it doesn't have to read a file.
- The thread shows the images in the message as sent, today and after a
  restart.
- Queued messages, held messages and messages handed back after a
  failure keep their images.
- Works from a remote Kapelle: the image travels in the command, not as
  a path on the window's machine.

## Non-goals

- Dragging image files in, or a file picker. Later, if wanted.
- Deleting pasted images when their thread is deleted; they stay, as
  scratch folders do.
- Images in the history handed to a new session when Claude Code lost
  the conversation: earlier images go as their Markdown links only.

## Approaches

1. **Saved as files, linked from the message's Markdown, attached as
   image blocks when delivered** — chosen. User messages are already
   Markdown and `![alt](/path)` already shows as an image (`ImageRow`),
   so the thread needs nothing new and the database format doesn't
   change. Everything that carries a message's text (queue, held
   messages, `SendFailed`, the resend after a lost conversation) carries
   its images with it.
2. Images as a new field on `UserMessage` and `QueuedMessage`, stored in
   the database. A schema change, and every path that moves text around
   needs a second field. Rejected.
3. Save the file and only put its path in the text; Claude opens it with
   Read. Costs a tool call, maybe a permission prompt, and isn't how
   Claude Code itself does it. Rejected.

## Design

- **Clipboard (app, C++ through cxx, Qt Gui):** a function that returns
  the clipboard's image, if any, encoded: PNG, scaled down to fit
  2000 px on its long edge; JPEG (quality 85) instead when the PNG is
  over 3.75 MB, so its base64 stays under the API's 5 MB per image.
  *(Sizes my call.)*
- **Composer:** Ctrl+V / Shift+Insert asks the backend for a clipboard
  image; if there is one it joins the pending list (`{mediaType, data}`,
  base64) and the key is eaten, else the TextArea pastes text. Pending
  images are kept per thread with the draft while Kapelle runs. Send is
  enabled with text or images. `Backend.send(text, images)`.
- **Protocol:** `Command::Send` gains `images: Vec<PastedImage>`
  (`media_type`, `data` base64), `#[serde(default)]`. The remote link
  doesn't carry `Command` yet, so `PROTOCOL_VERSION` stays; the field is
  only added, so it will travel when it does. A minor version on merge
  (something new to do).
- **Limits:** the service takes `image/png`, `image/jpeg`, `image/gif`
  and `image/webp`, each at most 3.75 MB decoded; anything else is
  refused with `SendFailed`, nothing saved. The composer holds at most
  12 MB of base64 at once, so a message stays under the link's 16 MB
  frame when commands do travel. *(My calls.)*
- **Service, on `Send`:** each image is written to
  `data_dir/pasted/<id>.<ext>` and `![Pasted image](<path>)` is added to
  the text, on its own line after what was written (separated by a blank
  line). If writing fails, the send is refused with the text and images
  untouched. From there the text is the message, as today.
- **Delivering:** `deliver` (and the resend after a lost conversation)
  finds the Markdown images in the message whose path lies in the
  pasted folder, reads them, and sends
  `SessionCommand::User { text, images }`; `wire::user_line` puts an
  image block per image after the text block. Missing or unreadable
  files are left out. Only the pasted folder counts: a path the user
  wrote by hand is never attached.
- **Titles:** a first message that is only images is titled
  "Pasted image" rather than its Markdown.

## Left to the builder

- Exact UI of the thumbnail strip (size, spacing) in Kirigami's idiom.
- Where the "find pasted images in text" helper lives (likely next to
  `files::resolve_image`).
