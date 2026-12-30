# kwire2: channels, and the work connection in them

2026-12-30. The direction is the user's: one connection that carries everything, where nothing waits
behind something large and one fault doesn't take the rest with it. The rest is a proposal: **not
approved yet**. What is marked *(my call)* is theirs to change.

## Why

A kwire2 conversation (`docs/kwire.md`, `crates/wire/src/steady.rs`) is one stream of bytes each way.
Two things don't fit it:

- **What is large holds up what is urgent.** An image or a file opened on the phone goes as text
  (base64, a third larger) inside the stream of events: until it is through, no approval and no word of
  a reply gets past it. A photo sent from the phone does the same the other way.
- **Work has a connection of its own** (another computer's files and commands: the machine link's CBOR
  through one deflate stream). When it breaks, a large answer starts again from its beginning, and two
  connections to one computer share a slow link without knowing of each other. On 2026-12-30 such a
  connection broke by a fault in the compression (0.11.6 fixed it); in one stream with the chats, it
  would have ended those too.

## What it does

A connection carries a few **channels**, each a stream of its own: its own place, compression and
tables, its own limit of what is on its way. A fixed set *(my call: no general system)*:

| channel | carries | how |
|---|---|---|
| 0, talk | events and commands | kwire2 as it is |
| 1, bodies | images and files opened, photos and files sent | raw bytes, compressed only where that helps |
| 2, work | the machine link's CBOR | one deflate stream, as today |
| 3, once | a call that holds a secret | as 2, but never kept: a break loses it |

- **Talk goes first.** A record is at most 8 KiB, and of what waits the lowest channel's goes next;
  bodies and work take turns.
- **Large things leave room.** What is already with the network can't be overtaken, so bodies and work
  have on their way only what the link carries in about 250 ms, and at least 256 KiB: a quick network
  is filled, a slow one never holds talk up for longer than that.
- **A fault stays where it is.** A channel that is out of step begins again, the others go on.
- **A break costs what was on its way,** in every channel.

## How

**Agreeing.** kwire2 can go out before this. The hello lists `"channels": [0, 1, 2, 3]`, the welcome
those both know; without it there is channel 0 alone, and the bytes are today's. No kwire3.

**Records.** Mark 16: a varint follows, of the channel the record is of; none: channel 0. What the
record confirms and carries is of that channel. So a conversation that only talks sends what it does
now. The hello's `resume` and the welcome's `resumed` have a place for each channel.

**Begin again.** Mark 8 on a channel other than 0: it is over, and begins anew at 0. The other side
answers the same, and what comes before that answer is dropped. Its user is told: bodies are asked for
again, the machine link reconnects as it does today.

**Bodies.** `imageRead`, `fileOpened` and a `send` name their bodies by number instead of holding them;
the receiver puts them together again before anyone sees them, so neither the window nor the app
changes. An answer waits for its body and lets others pass. A **message** with a photo holds back what
is said after it *in the same thread*, so messages keep their order.

**Work.** The machine link goes on as it is, over a pipe: `ssh` stays another way there, and its own
care for calls and results (kept 7 days) stays. A break of up to 10 minutes is no longer a break to it:
the pipe waits, and whoever writes into it waits for room. After a longer one the pipe ends and the
link does what it does today.

**Secrets.** The link writes a secret once and never keeps it. Channels 0 to 2 keep what they said
until it is confirmed, so a call that holds one goes by channel 3, which keeps nothing and begins anew with
each connection; a break fails the call, as now.

**Who may.** A channel is refused or ended by the same switches as today: 2 and 3 need "use files and
run commands" at each opening and resume, and end at once when it is turned off, while talk goes on.

**One connection to a computer.** The laptop's window and its machine link dial by themselves today.
They get one owner that dials once and lends each its channels *(my call: last, on its own; the rest
is worth having without it, over two connections)*.

**Older Kapelles** go on with kwire1 or JSON, and with `work` over deflate as it is. That code stays.

## Stages

Each is measured, reviewed and fit to be released by itself.

1. **kwire2 on the shared Rust**: done on the branch `kwire2-shared`; goes out first.
2. **Channels and bodies**, 0 and 1: the phone feels it.
3. **Work and secrets**, 2 and 3, over a connection of their own.
4. **One connection to a computer.**

## Measured by

On the simulated networks of `access/bad_network.rs`, and between the laptop and the PC:

- a streamed word while a 5 MB image comes: at most 0.3 s later than without it on 3G and LTE;
- a 100 MB answer from the PC over the LAN: at least 90 % of today's speed;
- a 50 MB answer cut halfway: at most 1 MB goes twice;
- talk alone: not a byte more than kwire2 without channels.

A stage that misses its number is brought back with the numbers before it goes on.

## What this doesn't do

- **A lost packet still stops every channel** until it is sent again: that is TCP's. QUIC alone would
  help, and needs a new relay on every relay's computer.
- `stream` connections (Show me) stay as they are.
- It isn't smaller: work is 28.8 % of its size now and will be.

## What can go wrong

- **More to get wrong than two connections.** Against it: a fixed set of channels, talk's bytes held to
  the fixture, and a test that cuts, resets and reorders at random and ends with both sides equal.
- **A sender that is starved:** a phone that streams for minutes on a slow link leaves nothing for
  bodies. Bodies get one record in four even then *(my call)*.
- **Memory:** each channel keeps what isn't confirmed. Bodies and work keep no more than their window
  and wait for room, so a slow phone doesn't fill the host's memory with a large file.
