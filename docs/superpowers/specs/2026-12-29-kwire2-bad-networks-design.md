# kwire2: remote access on a bad mobile network

2026-12-29. Approved by the user as laid out in the conversation; what is marked *(my call)* was
decided while writing it down.

## Why

The phone is to stay fast and connected on very poor mobile data. kwire1's live stream is 0.7% of
its JSON already; what costs is around it, measured on this computer's database and log:

- A connection that breaks starts over: the sidebar (29 kB) and the open thread again. 198 logged
  connections of remote clients sent 118 MB, 174 KiB at the median; 64 of 274 ended "it went quiet".
- An opening is mostly what the phone shows folded. Over 57 threads of more than 300 items, the last
  150 rows are 84 kB at the median and 1.6 MB at most; without tools' input and output and subagents'
  steps, 16 kB and 33 kB.
- Only a whole message counts as a sign of life, and the host doesn't read while it sends: what takes
  over 75 s to arrive is cut off, and asked for again from its start.
- A command written to a connection that is dying is lost, and nothing says so.
- A streamed piece of text is about 37 bytes in about 74 of framing, TCP and IP.

## What it does

1. **Signs of life.** Any byte received counts, on every codec, and a side goes on reading while it
   sends.
2. **Resume.** What two sides say is one stream of bytes each way that outlives its connection. After
   a break the client says what it has, the host what it has, and each goes on from there. A command
   is done once. The host keeps a client's place for 10 minutes *(my call)*; after that, or when it
   was restarted, the client starts anew as today, and a message it sent that was never confirmed
   goes back to the composer with a word that it may have arrived. For the first minute of a break
   what the user does is taken all the same, and goes with the next connection *(my call, while
   building it: refusing it for the second or two of a reconnect had no reason any more)*.
3. **Lean threads,** for a client that asks (the app; not another Kapelle's window): a tool call comes
   without its input and output, a subagent's steps not at all but for what they ask the user, and
   unfolding the row asks for them.
4. **It adapts.** While much is on its way unconfirmed, what waits is merged: text to text, an item's
   newer version over its older, one sidebar instead of several. What waits goes together. On a slow
   link streamed text is gathered for up to 250 ms; anything the user waits for goes at once.
5. **A bad network to test on:** delay, bandwidth and cuts, with the numbers before and after in
   `PERF_LEDGER.md`.

## Constraints

- An older app or Kapelle goes on with kwire1; the relay isn't changed or redeployed.
- No new dependency. The database is untouched. The version moves as a patch: an older one follows.
- The format is in `docs/kwire.md`; Rust is the reference, and the app is held to its fixture.
- A key's switches hold for a session whose connection broke: removed, or no longer let steer, its
  session ends at once.

Non-goals: the `work` and `stream` connections; QUIC; the thinking text, folded on the phone too but
not part of what was agreed.

## Approaches

- **Tighten the encoding only.** Small; but it saves a few percent of what is already the smallest
  part.
- **Resume, lean threads and adapting, over the TCP there is. Picked:** it goes at what costs, and the
  relay stays as it is.
- **QUIC.** Survives a change of network by itself, but not a restart of the app's process or a long
  absence, and needs a new relay on every relay's computer.

## How

**Negotiation.** The hello offers `["kwire2", "kwire1"]`, and may have `"lean": true` and
`"resume": {"session": <token>, "have": <n>}`. The welcome names the codec and has `"session"`, a
random token, and on a resumed one `"resumed": <n>`: how much of the client's stream the host has.
No `resumed`: a new session, and the client forgets the old.

**Records.** After the welcome each Noise message is a record: a byte of marks (1: an acknowledgement
follows, a varint of how many more bytes of the other's stream are had; 2: a ping; 4: a pong; 8: it
is over, don't keep my place), then up to 8 KiB of the stream. So a break loses at most a record of what had
arrived. The stream is batches: a varint length, then that many bytes, compressed as kwire1's frames
are, of one or more frames back to back.

**Text frame.** Frame kind 2: an item's id and text added to its end. The thread is the kept item's.
The text isn't numbered: kwire1 fills the table of strings with pieces of prose, which a session that
lives for days can't afford.

**Pace.** Constants, *(my calls)*: a new batch waits while 32 KiB are unconfirmed; 256 KiB at most are
on their way; an acknowledgement goes with whatever goes, else after 1 s or 16 KiB; the round trip is
measured by pings, with data at most each 15 s. A side that waits for an answer and hears nothing for
25 s gives the connection up (a new one costs little now); an idle one is pinged after 30 s.

**Who keeps what.** The host's task for a connection owns its session: the codec's state, the
unconfirmed bytes, the client's events. When the connection breaks it goes on without one, merging
what comes, until a new connection's task asks for the session by its token, with the same key. Over
8 MiB waiting, or with four more of the same key, the oldest place is given up. The service is told a client
is away, and back; an away one isn't counted as connected.
