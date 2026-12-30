# kwire2 for bad networks: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:executing-plans. Executed inline, in the
> session that wrote it: the user approved the design and asked for it to be run.

**Goal:** Remote access that survives breaks, sends far less when a thread opens or a connection
comes back, and adapts to a slow link.

**Architecture:** kwire gets batches and a text frame. A new sans-I/O `Steady` holds one side's two
streams across connections; `talk` drives it over a Noise connection, the same for host and client.
The host's `Outbox` merges waiting events and `Lean` trims them. The app mirrors `Steady` and `Lean`'s
other end.

**Tech Stack:** Rust (tokio, snow, flate2, serde_json), Kotlin (kotlinx.serialization, java.util.zip).

**Spec:** `docs/superpowers/specs/2026-12-29-kwire2-bad-networks-design.md`

## Global Constraints

- Work in `/home/m.polito/Personal-projects/kapelle-kwire2`, branch `kwire2`; `target` is a symlink.
- kwire1, JSON, `work` and `stream` connections go on as they are; the relay isn't changed.
- No new dependency; never `cargo fmt` or `cargo clean`; no Claude credit in commits.
- What the user reads says "computer". New integration test files go in `tests/main.rs`.
- Constants: record 8 KiB, batch window 32 KiB, send window 256 KiB, ack 1 s or 16 KiB, gather
  half a round trip up to 250 ms (none under 80 ms), give up after 25 s waiting, ping after 30 s idle,
  place kept 10 min, 4 a key, 8 MiB waiting.

## Review Focus

1. The phone changes network while the host still thinks the old connection lives: the new one takes
   the session over at once (Task 4).
2. A key removed, or its steering turned off, while its connection is broken: no resuming (Task 4).
3. A cut inside a large opening: what arrived isn't sent again, and what is read is whole (Task 2).
4. A message sent just as the link dies: done once if resumed, handed back if not (Tasks 4, 5, 6).
5. A subagent, not unfolded, asks for an approval: the phone shows it, under the right row (Task 3).

### Task 1: signs of life (kwire1 and JSON too)

**Files:** `access/noise.rs`, `access/relay.rs`, `access/host.rs`, `access/client.rs`.

**Produces:** `Receiver::heard_at() -> Instant` (any byte read); `Sender::enqueue(&Message)`,
`Sender::enqueue_bytes(&[u8])`, `Sender::pending() -> bool`, `Sender::write_some()` (cancel-safe).

- [ ] Test, paused time, over a pipe of 2 kB/s: `a_message_slower_than_the_patience_arrives` (host
  `serve` sends 400 kB of an opening; the client's `connected` and the host both stay to its end).
- [ ] See it fail with "went quiet"; make `serve` and `connected` read while they write; see it pass.
- [ ] Commit.

### Task 2: kwire2's frames and `Steady`

**Files:** `access/kwire.rs`; create `access/steady.rs`; `tests/fixtures/kwire/batches.hex`.

**Produces:** `kwire::NAME2 = "kwire2"`; `Encoder::second()`, `Decoder::second()`;
`Encoder::batch(&[Value]) -> Vec<u8>`; `Decoder::read_batch(&[u8]) -> Result<Vec<Value>, Broken>`;
`Steady::{put(&[Value]), record(marks) -> Vec<u8>, take(&[u8]) -> Result<Taken, Broken>, have() -> u64,
resume(theirs: u64) -> Result<(), Broken>, unsent(), outstanding(), unsaid(), unconfirmed()}`.

- [ ] Tests: `text_goes_as_its_own_frame_and_isnt_numbered`; `a_cut_anywhere_loses_nothing` (cut after
  every record of a conversation, both directions, all messages come once and in order);
  `a_position_never_sent_is_refused`; `an_unknown_mark_is_refused`; the fixture.
- [ ] Implement; run; commit.

### Task 3: `Outbox` and `Lean`

**Files:** create `access/outbox.rs`, `access/lean.rs`; `protocol.rs` (`Command::ReadItem { thread,
item }`, `Event::ItemRead { thread, items }`), `service/turns/viewers.rs`, `service/dispatch.rs`.

**Produces:** `Outbox::{push(Event), take() -> Vec<Event>, is_empty(), soft() -> bool, weight() -> usize}`;
`Lean::{trim(&mut Value) -> bool, open(item: &str)}` (false: it isn't sent at all). A trimmed tool call
has `"more": true` in its body.

- [ ] Outbox tests: text joins text, and the item it is for; a newer version replaces the older and the
  text between; the sidebar is replaced in its place, before its `Notify`; nothing is merged across an
  opening of the same thread; what the thread's opening replaces goes; everything else stays, in order.
  And a property test: any sequence, applied merged and unmerged, ends in the same state.
- [ ] Lean tests: input and output go and `more` says so; a step goes, its approval stays under the
  top row; an opened row's steps come; a long title is cut at 200 characters.
- [ ] Service test: `ReadItem` gives the item whole and those directly under it.
- [ ] Implement; run; commit.

### Task 4: the host keeps a client's place

**Files:** `access/steady.rs` (`talk`, trait `Speaker`), create `access/places.rs`; `access/host.rs`,
`access/mod.rs` (`Hello::{resume, lean}`, `Welcome::{session, resumed}`), `service/access.rs`
(`ToService::Away`, `ToService::Back { client, reply }`).

- [ ] Integration tests: a client that breaks off without a word resumes with no sidebar and gets what
  happened meanwhile; a second connection takes the session over while the first lives; another key
  can't take it; a removed key's place is gone; an away one isn't counted as connected.
- [ ] Implement; run; commit.

### Task 5: another Kapelle's window resumes

**Files:** `access/client.rs`.

- [ ] Integration tests, through a proxy that cuts: the thread isn't sent again; a command in flight at
  the cut is done once; with the host gone meanwhile, an unconfirmed `Send` comes back as `SendFailed`.
- [ ] Implement; run; commit.

### Task 6: the app

**Files:** `protocol/Kwire.kt`, `protocol/Protocol.kt`, create `transport/Steady.kt`,
`transport/Connection.kt`, `transport/Framing.kt`, `model/HostSession.kt`, `model/HostState.kt`,
`ui/Rows.kt`, `ui/ThreadScreen.kt`; tests `KwireTest.kt`, `SteadyTest.kt`, `LeanTest.kt`.

- [ ] Tests: the batches fixture byte for byte; a cut anywhere loses nothing; any byte is a sign of
  life; `ItemRead` puts a row's steps under it; an unconfirmed message goes back to the composer.
- [ ] Implement; unfolding a row with `more` asks for it; `askAllows` only asks; run; commit.

### Task 7: measured, documented, checked

**Files:** `access/bad_network.rs` (tests), `PERF_LEDGER.md`, `docs/kwire.md`, `README.md`,
`android/README.md`, `NOTES.md`, `tools/kwire-corpus.py`.

- [ ] The corpus over a simulated link (delay, bandwidth, cuts), kwire1 beside kwire2: bytes and time
  to connect, open, stream a turn and come back.
- [ ] The app's own code against a real host through a cutting proxy.
- [ ] Every test of both crates, and the app's; a review by a fresh reader; findings fixed.
