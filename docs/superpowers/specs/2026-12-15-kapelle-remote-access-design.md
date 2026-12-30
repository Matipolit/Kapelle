# Kapelle, the last stage: remote access

Date: 2026-12-15 · Status: approved (the user asked for remote access, the
relay and the Android app to be built overnight; the calls below marked
*(my call)* were made without them and are theirs to change)

## Intent

The core design's stage 6: one Kapelle viewing and driving the threads of
another, from another Kapelle's window or from an Android phone. Machines
pair by key and talk end-to-end encrypted, directly (LAN, Tailscale) or
through a relay on a server with a public address that forwards sealed
traffic and can't read it. Chats stay on the machine that runs them.

The core kept this an addition: the window and the service exchange plain
`Command`s and `Event`s (`crates/core/src/protocol.rs`) that are JSON, and
the window reads the service's state no other way. A remote client is one
more sender of those commands and reader of those events.

## Words

- **Host**: a Kapelle whose service runs the threads (with its window, or
  `--headless`).
- **Client**: a Kapelle window started with `--remote <host>`, or the
  Android app.
- **Relay**: `kapelle-relay` on a server both can reach.
- **Device**: a client a host has paired with.

## Goals

- A host can be opened from a client: the client's window shows the host's
  projects and threads, and everything in it works as on the host (send,
  stop, answer, settle, the reader, settings), the agents running on the
  host.
- Several clients at once, beside the host's own window, each with its own
  open thread.
- Pairing: the host shows a one-time link (and a QR code of it); the client
  takes it. Afterwards the client connects with no secret typed.
- Direct connections and connections through the relay, with the same
  end-to-end encryption; the relay learns only which host a client asks
  for, and when and how much is sent.
- An Android app, a client of the same protocol: the threads of a host,
  live, with the composer, questions and approvals, stop, and a
  notification when a thread waits for the user while the app is away.
- `--headless` serves clients too, so a machine with no window can be a
  host.

## Non-goals

- Copies of chats on the relay or on clients for reading offline.
- One client window showing several hosts at once (one host per window;
  several windows are fine).
- Push notifications through Google (the app notifies only while its
  connection is up, kept by a foreground service while a thread works).
- Remote clients' own agents: a client runs nothing.
- NAT traversal beyond the relay.

## Anti-goals

- **Nothing reaches the network unless the user turns it on.** Remote
  access is off until Settings → Remote access turns it on; the host then
  listens only where told and dials only the relay it is given.
- **The relay can't read or change anything.** Everything between client
  and host is encrypted and authenticated end to end with keys the relay
  never has.
- **No account, no server of Kapelle's.** The relay is the user's own,
  `kapelle-relay` on a box of theirs.

## Keys

Each installation (each data folder, `--data`) has a static X25519 key
pair, made on first use: `<data dir>/remote-access/key`, 32 secret bytes,
mode 0600 in a 0700 folder. Its public key, 64 lowercase hex digits, is
the installation's **key**: what pairing pins and what the relay routes by.
The Android app keeps its own in its private storage.

## Settings

In `config.json` *(my call: the same file as the rest; the window writes
it)*:

```json
{
  "remoteAccess": {
    "enabled": false,
    "listen": "0.0.0.0:47100",
    "relay": null,
    "devices": [{ "name": "Pixel", "key": "<64 hex>", "paired": 1765756800 }]
  },
  "remoteHosts": [
    { "name": "laptop", "key": "<64 hex>", "direct": ["192.168.1.20:47100"], "relay": "relay.example.org:47101" }
  ]
}
```

- `enabled`: serve clients at all. `listen`: the address to accept direct
  connections on (`null`: none). `relay`: `host:port` of a relay to be
  reachable through (`null`: none).
- `devices`: the clients allowed in; removing one shuts it out (its open
  connection is closed at once).
- `remoteHosts`: the hosts this Kapelle can open as a client. `direct`:
  addresses tried first, in order; then `relay`.

## Pairing

1. On the host, Settings → Remote access → Pair a device makes a one-time
   secret (16 random bytes), good for 10 minutes or one pairing, and shows
   the **pairing link** and a QR code of it:

   ```
   kapelle://pair?v=1&k=<host key hex>&s=<secret hex>&n=<host name, percent-encoded>&d=<addr>,<addr>&r=<relay addr>
   ```

   `d` (direct addresses: the listen port on each of the host's non-loopback
   addresses) and `r` are left out when there are none.
2. The client takes the link (Kapelle: `kapelle --pair '<link>' [--name
   <its name>]`, or Settings → Other Kapelles → Add; Android: paste it, or
   open the link), connects as below, checks that the host's static key is
   `k`, and sends `s` in its hello. A MITM can't read the hello, since it is
   encrypted to the pinned key.
3. The host checks the secret, adds the device (its static key from the
   handshake, its name from the hello) to `devices`, and welcomes it. The
   client keeps the host in `remoteHosts`.

## The connection

TCP. **Direct:** the client connects to one of the host's addresses.
**Relay:** below. Then the same on both:

### Handshake

`Noise_XX_25519_ChaChaPoly_SHA256`, prologue the ASCII bytes
`kapelle-remote-1`, the client the initiator. Each handshake message and
each transport message is sent as a 2-byte big-endian length then that
many bytes (at most 65535). After the handshake:

- the client aborts unless the host's static key is the one it pinned;
- the host knows the client's static key, checked at the hello.

### Messages

After the handshake each side's transport messages carry a **byte stream**
(a sender may split it anywhere; a transport message's plaintext is at most
65519 bytes). The stream is a sequence of messages, each a 4-byte
big-endian length then that many bytes of UTF-8 JSON, at most 64 MiB.

A message is a JSON object with exactly one key:

| Key | From | Body |
|---|---|---|
| `hello` | client, first | `{"protocol": 1, "name": "<device name>", "client": "<program and version>", "pair": "<secret hex>" or null, "codecs": ["kwire1"]}` (`codecs` optional) |
| `welcome` | host, answer | `{"protocol": 1, "name": "<host name>", "kapelle": "<version>", "key": "<host key hex>", "codec": "kwire1"}` (`codec` only when one of the hello's is spoken) |
| `refused` | host, answer | `{"reason": "<text for the user>"}`, then the host closes |
| `command` | client | a `Command` as JSON (`protocol.rs`, `"type"` tagged, camelCase) |
| `event` | host | an `Event` as JSON (same) |
| `ping` | either | a number; answered by `pong` with the same number |
| `pong` | either | the number |

- The host refuses a client whose key isn't a device and whose `pair`
  doesn't match the pairing secret in force, and a `protocol` it doesn't
  speak (`refused`, with words for the user).
- After `welcome` the host sends the client what the window gets at start:
  `providers`, `settings`, `machines`, `sidebar`, `usage` (when known).
- Each client has its own open thread: item events (`threadOpened`,
  `itemAdded`, `itemChanged`, `textAppended`, `queueChanged`, `background`,
  `jobOutput`) reach only the clients that have that thread open; the
  rest go to every client.
- `shutdown` from a client is ignored. An unknown message key is ignored;
  a command the host can't read is answered with a `problem` event.
- Either side pings after 30 s with nothing received and closes after 75 s
  with nothing received.
- **Codecs** (Kapelle 0.8.14 and later): a hello may list codecs it speaks
  after the welcome; the welcome names the one the host picked. From the
  next message on, both directions carry that codec's frames instead of
  JSON, each still a 4-byte length then the frame (`kwire1`), or go as
  records of a conversation that outlives the connection (`kwire2`, which
  has its own pings): `docs/kwire.md`. A host or client that doesn't know codecs leaves
  them out, and the connection stays JSON.

### The relay

One TCP port. Every connection starts with one ASCII line, ended by `\n`,
of at most 200 bytes:

- `HOST <host key hex>`: a host making itself reachable. The relay and the
  host then run the same Noise XX handshake (the host the initiator, the
  relay with its own static key, which the host doesn't pin), and the relay
  checks the host's static key is the one in the line: so nobody but the
  key's owner registers it. A new registration of a key replaces the old
  one. Over that channel the relay sends `{"incoming": "<token hex>"}` for
  each client wanting in, and both ping as above.
  **With a password** (added 2026-12-15; `kapelle-relay --password-file`),
  the host's first message on that channel is `{"proof": "<hex>"}`:
  HMAC-SHA256, keyed with the password, of the ASCII bytes
  `kapelle-relay-password-1` then the handshake's hash (`h` of Noise), so
  the password never travels and a proof is good for that connection
  alone. A host given no password sends an empty proof. The relay answers
  `"registered"`, or `{"refused": "<why, for the user>"}` and hangs up; a
  relay without a password registers whatever the proof. A host that hears
  neither within 3 s takes an older relay at its word. Clients show
  nothing: they reach only hosts that are registered.
- `JOIN <host key hex>`: a client. The relay answers `NO <reason>\n` and
  closes when the host isn't registered, else makes a 16-byte token, sends
  it to the host, and waits up to 10 s for the host's `ACCEPT`.
- `ACCEPT <token hex>`: the host's new connection for that client. The
  relay writes `OK\n` to both and from then on copies bytes both ways
  untouched until either ends; the client then starts the handshake above
  with the host. A token is good once.

Limits *(my call)*: 16 joins waiting per host, 256 hosts, 1024 spliced
pairs; a line that doesn't come in 10 s closes the connection.

A host with a relay keeps its `HOST` connection up, dialling again after a
loss with a backoff from 1 s to 60 s.

## In Kapelle

- **Core**, module `access` (no Qt): `noise` (the handshake and the framed
  stream, over any `AsyncRead + AsyncWrite`), `pairing` (links, secrets),
  `host` (the listener, the relay registration, a task per client),
  `client` (connects to a host and hands back a `service::Handle` and an
  `EventSink`, exactly what `service::spawn` gives), `relay` (the relay
  server).
- **The service** keeps one open thread per client (`open` becomes a map
  from client to thread), and its sink takes a target: everyone, or one
  client. The window is client 0. A client that leaves closes its thread.
- **The window**: `kapelle --remote <name>` runs the window against a host
  in `remoteHosts`, its own `ui-remote-<name>.json`, the title saying which
  host; while the connection is down it says so and reconnects with the
  same backoff; once back, it opens the thread it had open again. No
  instance lock: it touches no local data but its ui file. Settings gets a
  Remote access page (on/off, listen address, relay, Pair a device with the
  link and its QR code, the devices with Remove) and an Other Kapelles list
  (add a pairing link, open one, remove one).
- **Headless**: `--headless` serves clients when remote access is on.
- **The relay**: `kapelle-relay [--listen <addr>] [--key <file>]` (by
  default `0.0.0.0:47101` and `~/.local/share/kapelle/relay-key`), a crate
  of its own (`crates/relay`) on the core alone, so the server needs no Qt;
  no data, no window. (Built first as `kapelle --relay`; split out the same
  day.)

## The Android app

`android/` in this repository, Kotlin with Jetpack Compose, minSdk 33
(X25519 and ChaCha20-Poly1305 in the platform's own crypto, no
libraries). It keeps its key and its hosts in its private storage.

- **Hosts**: the list of paired hosts; Add takes a pairing link (pasted,
  or a `kapelle://pair` link opened on the phone); remove one.
- **A host**: its projects and threads as the sidebar has them (working,
  waiting for you, active; settled ones folded), a dot for each state.
- **A thread**: its rows: the user's messages, the agent's Markdown
  (headings, emphasis, code), tool calls one line each, tapping one
  opens what went in and came out; questions and approvals answerable
  in place; secret asks with a hidden field; the composer at the
  bottom with Send and Stop; new thread in a project from its menu.
- While a thread works and the app is in the background, a foreground
  service keeps the connection, and a `notify` event shows an Android
  notification that opens the thread.

## Testing

- The framing and handshake against `snow` itself, both ends; a frame
  split anywhere; a message over the limit.
- Pairing: a good secret pairs once; a wrong, used or expired one is
  refused; an unknown key without a secret is refused; a removed device is
  cut off.
- Two clients and the window at once, each with its thread open, each
  getting only its own thread's item events.
- A client through the relay: the relay sees only ciphertext (the test
  checks that a known phrase sent in a message isn't in what it copied);
  a registration by someone without the key is refused.
- The client `Handle` drives a real service in-process, as the window
  does.
- The Android app: unit tests of its Noise and framing against vectors
  made by the Rust side, and a run against a real `kapelle --headless`.
