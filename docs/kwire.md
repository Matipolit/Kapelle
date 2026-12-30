# kwire1

What a remote client (the Android app, or another Kapelle's window) and its host send each other
after the welcome, when both speak it. The messages are the same JSON values as before
(`docs/superpowers/specs/2026-12-15-kapelle-remote-access-design.md`); kwire makes them small:

1. **Patches.** A message that is a new version of one the other side has (the sidebar, an item,
   an open thread) goes as what changed: fields, a string's added end, a list's elements by id.
   The sidebar, sent whole after each step of a turn, becomes a few bytes.
2. **A binary value.** Keys, short strings and ids are numbered the first time they go and named
   by their number after; numbers are varints; times are the change since the last time.
3. **One deflate stream** for the connection, flushed after each message.

On a turn replayed from a real thread (`tools/kwire-corpus.py`), 39.4 MB of JSON became 246 KB:
0.6%.

Both sides keep the same tables and states, changed the same way by each message, in order. A
frame can only be read after every frame before it, and one that can't be read ends the
connection. The codec is `crates/wire/src/kwire.rs`, the Android app's too. Apps up to 0.11.4
have one of their own, so its frames must stay as they are, byte for byte: a test holds them to
the fixture in `crates/wire/tests/fixtures/kwire` (written with `KWIRE_BLESS=1 cargo test -p
kapelle-wire --lib kwire`).

## Negotiation

The client's hello lists `"codecs": ["kwire1"]`; a host that speaks it answers with `"codec":
"kwire1"` in its welcome (both still JSON). From the next message on, in both directions, each
message (still a 4-byte big-endian length, then that many bytes) is a kwire frame. Each direction
has its own stream, tables and states.

## The stream

Each frame is a raw deflate stream (RFC 1951, no zlib or gzip header) going on from the frame
before it in the same direction, compressed and then flushed with a sync flush. The flush's last
four bytes, always `00 00 FF FF`, are left off; the reader puts them back before inflating. What
inflates is the frame proper, at most 64 MiB.

## The frame

The first byte says what follows:

- `0` **whole**: a value, the message.
- `1` **patched**: a string (the kind), a value (the subject: a string, or `null` for none), then a
  patch. The message is `{"event": E}`, where E is the patch applied to what is kept under the key
  `kind` (no subject) or `kind:subject`. Nothing kept under the key: the frame can't be read.

Nothing may follow the message.

## Varints

Unsigned, LEB128: seven bits a byte, least significant first, the high bit set on all but the
last byte. At most ten bytes (64 bits).

## Values

A tag byte, then:

| Tag | Value | Then |
|---|---|---|
| 0 | `null` | |
| 1 | `false` | |
| 2 | `true` | |
| 3 | an integer ≥ 0 | varint |
| 4 | an integer < 0 | varint: its magnitude (2^63 for the least) |
| 5 | another number | 8 bytes: an IEEE 754 double, little-endian |
| 6 | a string | varint: its length in bytes, then its UTF-8 |
| 7 | a string numbered before | varint: its number |
| 8 | an id | 16 bytes: the id's hex digits as bytes |
| 9 | an id numbered before | varint: its number |
| 10 | an array | varint: its length, then that many values |
| 11 | an object | varint: its size, then for each a key then a value |
| 12 | a time | varint: zigzag of the change since the last time read in this direction |

- **Strings** of tag 6 of at most 40 bytes of UTF-8 get the next number of the strings table, from
  0, as they are read.
- **Ids** are strings of 36 characters: lowercase hex digits with `-` at 8, 13, 18 and 23 (as
  Kapelle writes ids); any other string goes as a string. An id of tag 8 gets the next number of
  the ids table, from 0, and reads back in that form.
- **Keys** are a varint: 0, then a varint length and the key's UTF-8 (the key gets the next number
  of the keys table, from 1), or the number of a key read before.
- **Times**: the last time starts at 0. The value is the last time plus the change (zigzag:
  `(n >> 1) ^ -(n & 1)`), which becomes the last time. A writer sends as times the integers from
  10^12 to 10^14 (milliseconds since 1970).
- Each table holds 65536 entries at most; past that, nothing more is numbered and whatever would
  have been goes whole.

Which encoding a writer picks where there is a choice (a time or an integer, an id or a string) is
its own; what the reader does with each tag is the format. Kapelle's two writers pick alike.

## Patches

A patch turns a value the reader has (the old) into the new one. A tag byte, then:

| Tag | Patch | Then |
|---|---|---|
| 13 | the same | |
| 14 | set | a value: the new one |
| 15 | fields | varint n, then n times a key and a patch of the old's field (a field the old lacks: a set); then varint m, then m keys: fields taken out |
| 16 | append | a string value: the new is the old (a non-empty string) followed by it |
| 17 | by id | varint n, then n times a string (an element's `id`) and a patch of the old's element with that `id` (none: a set): the new array, in this order |
| 18 | at | varint n, then n times a varint (an index of the old array) and a patch of that element: the old array with those elements patched |

The old for a patch of an object's field, or an array's element, is that field or element. Tags
17 and 18 patch arrays whose elements are all objects with a string `id`.

## What is kept

Each side keeps values under keys, at most 4096: putting a new key when 4096 are kept first takes
out the oldest key put. Putting a key already kept changes its value and keeps its place.

After each message `{"event": E, …}` (whole or patched), in this order:

1. E of `"type": "textAppended"`: if `item:<E.item>` is kept and its `item.body.text` is a string,
   `E.delta` is added to its end.
2. E of type `threadOpened` or `itemsRead` with more than 2000 `items`: nothing more.
3. E is put under its key, if it has one:

   | E's `type` | Key |
   |---|---|
   | `itemAdded`, `itemChanged` | `item:<E.item.id>` |
   | `threadOpened` | `opened:<E.thread>` |
   | `itemsRead` | `read:<E.thread>` |
   | `sidebar`, `settings`, `providers`, `machines`, `usage` | the type |

4. E of type `threadOpened` or `itemsRead`: each of its items with a string `id` is put under
   `item:<id>` as `{"type": "itemAdded", "item": <the item>}`.

A writer may send an event whose key is kept as a patch against what is kept, or whole.

## The work connection

A `work` connection (another computer's files and commands: the machine link's CBOR messages) isn't
kwire. A kwire2, with a value for raw bytes, was to carry it if it gained enough. Measured on 6,000
tool calls of real threads (`tools/work-corpus.py`; `PERF_LEDGER.md`, "The work connection"), it
doesn't: CBOR through one deflate stream is 28.8% of the CBOR, the same messages as kwire values
through one 28.7%. The messages are a tool's input and its answer, text that deflate takes care of;
CBOR's fields are numbered already, and there is nothing to patch, as no message is a new version of
one before.

So the bytes go as they are, through deflate: the client's hello lists `"codecs": ["deflate"]`, the
welcome names it, and from then on each Noise message's bytes are one more piece of its direction's
raw deflate stream, sync-flushed, the flush's `00 00 FF FF` left off, as kwire's frames are
(`access::deflate`). A side that doesn't offer it, or doesn't know it, sends the bytes as they are.
