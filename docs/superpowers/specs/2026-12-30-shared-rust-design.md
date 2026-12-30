# The phone has the desktop's Rust wherever it can

## Why

The user, 2026-12-30: share as much Rust between the desktop and the phone
app as possible, for less code, fewer mismatches between Rust and Kotlin, and
speed. 0.11.4 brought the way (`crates/android` over JNI) with diffs, colours
and tool calls; the phone still has its own copies of about 1,700 lines.

## Goals

- One implementation, in Rust, of everything the desktop has too and that
  isn't the screen's own.
- The Kotlin copies go, not only stop being called.
- Nothing on the phone gets slower: measured on the user's Galaxy S25, before
  and after. A piece that would get slower stays in Kotlin.
- A phone paired before stays paired; every host that works now works.

## What moves

| what | now in Kotlin | then |
|---|---|---|
| The connection: dialling every address with the relay beside them, the Noise handshake, sealing and framing, the hello and its answer, kwire, pings, giving up on a quiet host | `noise/`, `transport/`, `Kwire.kt`: 1,314 lines | the desktop's own, in `crates/wire` |
| Markdown: blocks, inline marks, which words are links to files | 264 lines in `ui/Markdown.kt` | the desktop's parser, in `crates/text`, giving the phone blocks with styled spans |
| Pairing links; which version can what; the app's key | in `Hosts.kt`, `HostSession.kt` | `crates/wire` |
| What was attached to a message; a file's language; cutting long text; usage names, times left and token counts | about 130 lines | `crates/text` |
| Markdown's marks taken out for the watch | the watch app's own rules | the phone does it, by the same parser, before it tells the watch |

## What stays in Kotlin, and why

- **What a host's events change** (`HostState.apply`): it hands Compose new
  immutable values and keeps every unchanged one the very same object, which
  is how the screen knows what not to draw again. Kept in Rust, each streamed
  word would send the thread over JNI.
- **The list of threads** and what profile a thread is in: about 160 lines
  over objects Kotlin holds already. In Rust, every change would copy all
  threads there and back, slower than working it out. Instead **one file of
  cases** (`crates/core/tests/fixtures/sidebar.json`) is read by the tests of
  both, so neither can drift.
- **The types and commands** the screens are written with.
- When to connect, let go and try again (`HostSession`, `Computers`): Android's
  own life of an app.

## How it is made

- **`crates/wire` (`kapelle-wire`)**: `noise`, `kwire`, `deflate`, keys,
  pairing links, dialling, greeting and `Keepalive`, moved out of
  `kapelle-core`, which re-exports them. It knows messages as JSON values; the
  typed `Message` stays in the core.
- **`crates/android`**: one tokio runtime with one thread for every
  connection. A connection is a number, looked up in a table, so a late call
  for one that is gone finds nothing rather than freed memory. Kotlin calls
  `open` (blocks: dials, shakes hands, greets), `next` (blocks for the next
  event), `send` (returns once written) and `close`. Pings are answered and
  sent in Rust. An event comes with its type before its JSON, so that Kotlin
  reads it straight into its class.
- How long a host has been quiet is told by the wall clock: a phone asleep
  stops the other one, and a dead connection would be found late.
- **The tests' host** (`FakeHost`, `DemoHost`) is made of the same Rust, by a
  feature the release doesn't have.

## Limits

As in 0.11.4's design, measured with `tools/perf/phone.py`: each piece no
slower than the Kotlin it replaces, or under 0.1 ms, which nobody sees (a
streamed word is 5 µs today); no more slow frames; a start at most
10 ms longer; the APK at most 1.5 MB over 0.11.4's 4.16 MB.

## Tests

The Rust's own tests move with it. The phone's session tests stay as they are
but for the host they talk to: they say whether the new connection does what
the old did. Then: the phone against this laptop's real Kapelle code
(`LiveHostTest`), pictures of Markdown beside the desktop's, and the watch,
with the user.

## My calls

- No step waits for the user, who asked for the work to go on and will be
  back at the end to connect the watch.
- The user's own Kapelle on the phone isn't replaced before they say so.
