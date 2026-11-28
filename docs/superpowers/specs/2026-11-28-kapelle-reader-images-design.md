# Images in the reader

## Why

On a project on another machine, an agent renders images and reads them
(Read on `…/render/test_tkaniny.png`) to check its work. Clicking the
file's name in the Read row opens the reader, which says "This isn't a
text file", and on a PC there is no "Open in another app" either: the
user can't see what the agent is looking at. The reader should show the
picture, on this computer and on a PC alike.

## Goals

- A file the reader opens that is an image is shown as one: fitted to
  the window, never enlarged past its own size until zoomed.
- Zoom to look at detail, and move around the zoomed picture.
- Reload reads the file again, as for text: after the agent renders over
  it, Reload shows the new render.
- Clicking an image an agent showed in its Markdown opens it in the
  reader too (today it opens another app here, and nothing on a PC).

## Non-goals

- Keeping what the agent saw at each read: the reader shows the file as
  it is now. Two Read rows of one file show the same, newest image.
- Showing the image inside the expanded Read row (can come later).
- Editing, or Mention, for images.

## Anti-goals

- A PC running an older Kapelle stops serving the reader: what the PC is
  asked stays as it is (`ReadFile` with a larger `max`, as chat images
  already ask).
- Storing anything new: no database change.

## Approaches

1. **The reader shows images** (chosen). The service tells an image from
   its name before reading, reads it as chat images are read (up to
   `MAX_IMAGE_BYTES` here, `MAX_IMAGE_ASKED` from a PC), and answers the
   reader with an image body.
2. The window asks for the image after the text read failed: two trips to
   the PC per image, and renders over 2 MB first come back as too large.
3. The picture inline in the expanded Read row: chat width, no zoom; may
   be added on top of 1 later.

## Design

- **Protocol:** `FileBody` gains `Image { url }` (a `data:` URL, as
  `ImageBody::Image`). Only the window and service in one Kapelle see it.
- **Telling an image:** by extension, case-insensitively: `png`, `jpg`,
  `jpeg`, `gif`, `webp`, `bmp`, `svg`. Such a file is read as an image
  (`files::read_image` here; `ReadFile` with `MAX_IMAGE_ASKED` on a PC,
  answered through `files::image_body`). A file without such a name that
  isn't text but whose bytes begin as an image does (`image_type`) is
  shown as one too, here and on a PC, up to the text limit (2 MB) it was
  read with; a larger one stays "too large" (asking again would be a
  second trip).
- **What the reader says otherwise:** an image too large says "This file
  is too large to show here"; a file named like an image that isn't one
  says it isn't an image Kapelle can show; missing and unreadable as now.
- **The reader page:** state `image`; the picture centred, fitted to the
  window (never above 100 % when fitted). Ctrl+wheel, Ctrl++ / Ctrl+−
  zoom around the pointer or the centre; Ctrl+0 goes back to fitting; an
  action toggles Fit / 100 %. Zoomed past the window, it is dragged and
  scrolled with scroll bars. The header keeps Reload and (here only)
  Open in another app; Source and Mention are hidden.
- **Reload** of the same file keeps the zoom and where it is; another
  file starts fitted.
- **Chat images:** a click on an `ImageRow` opens the image's address in
  the reader (`Backend.openFile`), here and on a PC, instead of another
  app.
- **Version:** a patch bump at merge (no database or PC protocol change).

## Left to the builder

- How the window holds the image's URL (its own property or `readerText`).
- Whether the image's size in pixels shows anywhere (e.g. the header).
- Tests: the service's choice of image or text, here and through a test
  PC, and the larger `max` asked of a PC.
