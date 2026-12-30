# Kapelle for Android

A client of one or more computers running Kapelle: their projects and
threads, live, with the composer, questions, approvals and secret asks,
Stop and settle.

- **Several computers at once:** every paired computer is connected at the
  same time and has a section of its own in one list, its name and how it
  is reached on top, with its own profiles, usage meter and **Add a
  project**. What works on any of them is above the sections, named with
  its computer; **New chat** asks on which. One that can't be reached says
  so, with **Retry**, and shows its last known projects greyed (kept
  between runs too); the others go on. With one computer paired there are
  no sections: the list is that computer's.
- **Computers and settings** (the gear): each computer's row says how it is
  reached and what it lets this phone do, as its welcome says it (asked
  again when the screen opens; a Kapelle before the switches doesn't say).
  Here a computer is added or removed, and the app's own settings are.

- **Above the composer**, the agent and model, the model's effort and the
  permission mode the next message goes with. In a thread that is there a
  change is the thread's from then on, as in the desktop's picker; in a new
  one it goes with the first message.
- **The paperclip** attaches files and images. Images go as images (made
  2000 px at most, and a JPEG when the agent can't take their kind, such
  as a phone's HEIC photo), anything else as a file the agent is told of;
  10 MB a file. They show as chips until sent, and in the sent message.
- **Notifications:** a thread waiting for you (a question, an approval, a
  secret) always says so; one whose turn ended only if its bell, in its
  top bar, is on. The app must be connected for them, and Android cuts a
  background app's network within seconds, so a foreground service keeps
  the connections while the app is away: every computer's (**Stay
  connected in the background**, in Computers and settings, on by
  default), or, turned off, each only while a thread works there. Each
  names its computer, and is told apart by it. The app asks
  once to be let off battery optimization (on a Samsung, also keep it out
  of Sleeping and Deep sleeping apps). A computer unreachable for 10
  minutes is tried every 5 minutes while the app is away. Started anew
  (an update, Android making room), the app connects to its computers
  again. Their buttons answer
  without opening the app: **Allow**, **Deny** or **Stop** on an approval,
  a button for each of a question's options (when it asks one thing),
  with **Answer** for words of your own, **Reply** on a turn that ended.
  The phone has room for two options' buttons, a watch for all of them. For a thread that isn't
  the one open, the app reads its last rows to learn what it waits on (a
  host before 0.8.10: opens it for a moment, then opens again the one that
  was). A button goes to the computer the thread is on and no other,
  connecting to it first if need be. A watch paired with the phone shows the same buttons.
- **Projects:** the folder button adds one, browsed on the host (or one of
  its machines) from its home folder, or typed. Each project's menu
  renames, colours, moves it to another profile or removes it.
- **Profiles:** with more than one, chips under the top bar show one at a
  time, each saying how many of its threads wait for you; the app
  remembers the one picked, by host.
- **Long threads** come a part at a time: the last 150 rows, then the
  ones before as the list is scrolled up to them (from a host before
  0.8.10, whole). What a tool was given and answered, and a subagent's
  steps, come as their row is unfolded: that takes a moment, and a
  connection.
- **A bad network:** a connection that breaks goes on where it was, without
  the threads and the list coming again, if it is back within 10 minutes
  and Kapelle wasn't restarted there. What you do in the first minute of a
  break goes once it is back. A message that may not have arrived comes back
  to its thread's composer, saying so. (Both from the first Kapelle with
  kwire2, `docs/kwire.md`.)
- **Threads:** the thread's menu renames it, has the agent write a new
  title, moves a scratch chat to another profile, or deletes it.
- **The usage meter**, as the desktop's: Claude's 5-hour and weekly
  limits, Codex's and Antigravity's; a tap unfolds or folds it.
- **The magnifier** narrows the list, of every computer, to the threads whose
  title, or whose project's, holds every word typed, as the desktop's
  filter does.
- **In a reply**, Copy under it takes the whole message (its Markdown), and
  Copy on a code block the code; a table is a grid whose cells wrap, or one
  card a row when its columns can't share the screen. A file change opens
  as its diff, red and green, worked out from what the tool was given as
  the desktop does.
- **A restart** of Kapelle on the computer, or its stopping, is said as
  such while the app waits for it, not as a computer that can't be reached.
- **Links to files** in a reply (`src/ui.rs:42`, a Markdown link to a
  path) open in a reader at that line, an image on its own line shows in
  the reply, and a tap on it opens it whole, to be zoomed with two fingers,
  a double tap or the button at the top, and moved with one finger.
- **While a reply is written** the list follows it, until you scroll up:
  what you read then stays where it is, and the arrow over the list goes
  back to the newest message.
- **What was sent** with a message shows under it: images as pictures, files
  by name, a tap opening either in the reader.
- **Tasks** an agent handed to another open from their row, or from above the
  composer, where one that waits for you always shows; Back returns to the
  thread they came from. What an agent's own subagent asks is asked under its
  row.
- **Review edits** (the eye beside the permission mode; for every agent and
  project, or with a host older than 0.11.1 for Claude in projects on the host
  itself) holds each edit until you have seen it. Its
  card has the diff: Accept, Reject (with why), Edit (the whole file, with
  the change in it) or Accept the rest of this turn.
- **Under the title**, how full the model's context is; beside each message
  of yours, when it was sent. What is typed and not sent is kept with its
  thread while the app runs, and Edit on a held message takes it back into
  the composer.
- **A tool call** opens to what it did, as on the desktop: a command with its
  line breaks, an edit's diff, a search's links, a plan's steps, any other
  tool's values by their names. **Copy as JSON** under it has it as it was.
- **Markdown, code, diffs and tool calls** are read by the desktop's own
  Rust (`crates/text`), which the app carries as a library
  (`crates/android`, called in `model/Native.kt`); the app draws them. It is
  asked once for a whole thing, not a line at a time, and calls of more than
  16 KB off the screen's thread.
- **Above the composer**, too: the thread's jobs on its machine (their
  output followed, or stopped) and what its agent runs in the background,
  and the agent's commands while the message is `/` and a word.

## On a watch

The Wear OS app (`wear/`) shows the threads of every computer in the phone
app as one list, waiting ones first, then working ones, then the latest,
each named with its computer when there are several. A thread
shows what it asks (Allow or Deny, a question's options, Answer… by voice
or keyboard), Reply, Stop while it works, and its last lines, newest first.

It has no connection of its own: the phone app tells it over the Wearable
Data Layer (Google Play services, on both), what the two say is in
`wearlink/`. The phone keeps a data item with the threads up to date while
it runs, answers the watch's requests for a thread's lines through its own
session with the thread's computer, and does what is tapped as a
notification's button does, connecting to that computer first if need be.
The id the watch knows a thread by has its computer's key in it, so that a
watch app from before there were several asks the right one too. The two must have one name and
one signing key, so install the watch app from `tools/build-apk.py`
(`kapelle-wear-….apk`) beside the phone's from the same run, or both debug
builds of one computer.

The protocol is the one in
`docs/superpowers/specs/2026-12-15-kapelle-remote-access-design.md`:
Noise XX (`Noise_XX_25519_ChaChaPoly_SHA256`, prologue `kapelle-remote-1`)
and then Kapelle's `Command`s and `Event`s, by the desktop's own Rust
(`crates/wire`). Kotlin, Jetpack Compose, Material 3; minSdk 33.

## Building

Needs an Android SDK with `platforms;android-37.2` (and build tools), a
JDK 17 or newer (JDK 25 works), and for the Rust in it the NDK and Rust's
targets for a phone and an emulator. Point `local.properties` at the SDK:

```sh
sdkmanager --install "ndk;29.0.14206865"
rustup target add aarch64-linux-android x86_64-linux-android
echo "sdk.dir=$HOME/Android/Sdk" > android/local.properties
cd android
./gradlew assembleDebug testDebugUnitTest
```

The APK is `app/build/outputs/apk/debug/app-debug.apk`. Gradle runs cargo,
into the repository's `target/` as everything. A release is for 64-bit
phones only.

`tools/perf/phone.py` measures the app on a phone, as `org.kapelle.android.bench`
beside the Kapelle on it, and over its lock screen: what it shows is made up.

A signed release APK, versioned as Kapelle is (its version, the build's
time and commit), comes from the repository's root:

```sh
tools/build-apk.py          # --test runs the JVM tests first, --install installs them
```

It prints the APKs' paths, in `target/android/`: the phone's, and the
watch's (`kapelle-wear-…`). The first run makes the
release key, `~/.local/share/kapelle/android-release.jks`, with its
password in `android-release.json` beside it: keep a copy of both, since an
update signed with another key won't install over the app.

## Installing

`tools/build-apk.py --install` builds the release APKs and installs them on
every phone and watch adb reaches: the watch's on each watch, the phone's on
the rest. It connects by itself to a device paired once for wireless
debugging (below) whose wireless debugging is on, so its changing port never
needs looking up. An install that fails is told, with why; nothing is
uninstalled, which would lose the app's key and paired hosts.

By hand: with USB debugging on and the phone plugged in,

```sh
~/Android/Sdk/platform-tools/adb install -r app/build/outputs/apk/debug/app-debug.apk
```

On a watch, turn on Developer options (Settings → About watch → Software →
tap the software version five times), then ADB debugging and Wireless
debugging. Pair with the code it shows, once; after that `--install` finds
it. By hand, connect to the address on the Wireless debugging screen (not
the pairing one), and install:

```sh
adb pair <watch>:<pairing port> <code>
adb connect <watch>:<port>
adb -s <watch>:<port> install -r target/android/kapelle-wear-<version>.apk
```

## Pairing

1. On the host, let paired devices in and make a pairing link (Settings →
   Computers → Pair a phone or computer; a headless host prints one). The link is
   good once, for 10 minutes:
   `kapelle://pair?v=1&k=<host key>&s=<secret>&n=<name>&d=<addr>,…&r=<relay>`
2. On the phone, either open the link (the app takes `kapelle://pair`
   links) or tap **Add a computer** and paste it (a link on the clipboard is
   filled in).
3. The app connects (the direct addresses first, then the relay), checks
   the host's key is the link's, and sends the secret; the host lists the
   phone among its devices. From then on the phone connects with its own
   key, no secret.

The phone's key lives in the app's private storage (`files/remote-key`),
its hosts in `files/hosts.json`, and what each last said of itself (its
projects, what it lets the phone do) in `files/seen.json`. Removing a host
forgets it here; remove the phone on the host too to shut it out.

## How it is laid out

- `transport/` — a connection as the app has it: `Wire` calls the Rust
  (`crates/android/src/net.rs`), where one thread serves them all: dialling
  (every direct address, the relay beside them), the handshake,
  hello/welcome, kwire, pings, giving up on a quiet host. A connection is a
  number there; `next` and `send` block, so each has a thread here. An
  event comes with its type before its JSON, and of the list of threads
  only what changed, the rest as ids. In kwire2 a connection holds a
  conversation, `Talk`, with a number of its own (`talk.rs`): what is said in
  it, what isn't known to have arrived and what came and wasn't read yet
  stay there from one connection to the next.
- `protocol/` — the JSON: events and items read with kotlinx.serialization
  (unknown kinds are kept as "unknown", not errors), commands written.
- `model/` — what the Rust makes of text (`Native`), hosts, the host's state
  (a reducer over events), the session (reconnects with a backoff of 1 s doubling to 30 s,
  and opens the shown thread again), the list's rows. `Computers` holds a
  session for each host, all live at once; a thread is always named by its
  host's key and its id (`ThreadRef`), since two computers may have one of
  the same id, and what is done to it goes to that host's session.
- `ui/` — the list of threads, the computers and settings, the thread view,
  Markdown.
- `service/` — a foreground service that holds the process, so the
  connections (and their notifications) last while the app is away. Not
  staying connected, a computer on which nothing works is let go after 5
  minutes in the background and connected again when the app is opened.

## Tests

`./gradlew testDebugUnitTest` runs on the JVM, with the Rust built for it.
What the Rust does is tested there (`cargo test -p kapelle-text -p
kapelle-wire`, and `-p kapelle-android --features testing`); here, that it
arrives. The hosts the tests talk to are the same Rust, by a feature that
is never in a release (`testing`: `TestWire`, in `src/testing`).

- `ProtocolTest`: events as Kapelle's serde writes them, commands as it
  reads them, pairing links, the reducer.
- `SidebarTest`: the list of threads, on the desktop's own cases
  (`crates/core/tests/fixtures/sidebar.json`).
- `SessionTest`: the whole connection against a host over a real socket:
  pairing, a wrong key, a refusal, the reconnect that opens the thread
  again, ping/pong, the relay's `JOIN`.
- `ComputersTest`: the demo host twice, as two computers with the same ids:
  each one's threads are its own, what is sent or tapped goes only to the
  computer it was meant for, one going away leaves the other working and
  comes back.
- `DemoHost`: not a test but a pretend host for trying the app by hand
  without a Kapelle (projects, every kind of row, a streamed reply,
  questions, approvals, a secret ask, notifications):
  `./gradlew :app:testDebugUnitTest --tests '*DemoHost*' -PkapelleDemo=20`
  serves for 20 minutes and prints a pairing link (also in
  `app/build/demo-link.txt`) with the address `10.0.2.2`, which is this
  computer as an emulator sees it; give `-PkapelleDemoAddress=<LAN address>`
  for a phone. `-PkapelleDemoNames=laptop,PC` serves a computer for each
  name, their links one a line; while `app/build/demo-away.txt` has a name
  in it, that one is away. Open a link on the device with
  `adb shell "am start -a android.intent.action.VIEW -d '<link>'"`.
- `LiveHostTest`: against a real host, only when given a fresh link:
  `./gradlew :app:testDebugUnitTest --tests '*LiveHostTest*' -PkapelleLink='kapelle://pair?…'`
  (add `-PkapelleSay='Reply with one word'` to also run an agent turn in
  the first project, and rename its thread 60 times). For one whose
  connections keep breaking, with a fake agent:
  `PHONE_LINK=<file> PHONE_CUT_MS=600 cargo test -p kapelle-core --test
  integration a_host_for_a_phone -- --ignored --nocapture` writes a link to
  the file and serves until it is deleted.
- `ResumeTest`: a session whose host cuts the connection, loses what is sent,
  or forgets the conversation.
