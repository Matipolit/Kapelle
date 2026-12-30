# The phone has the desktop's Rust: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:executing-plans, in this session.

**Goal:** the phone's connection, Markdown and small text rules are the desktop's Rust; the Kotlin copies are gone; nothing is slower.

**Spec:** `docs/superpowers/specs/2026-12-30-shared-rust-design.md`

## Global constraints

- `SCHEMA_VERSION`, `protocol.rs`, kwire's bytes and `Noise_XX_25519_ChaChaPoly_SHA256` with prologue `kapelle-remote-1` stay. The phone's key file (32 bytes, the private key) is read as it is.
- Never `cargo fmt`, never `cargo clean`, no Claude credit. The laptop's network isn't touched. The phone's own Kapelle isn't touched: only `org.kapelle.android.bench`.
- `kapelle-text` may depend on serde, serde_json and pulldown-cmark; `kapelle-wire` on serde, serde_json, snow, flate2, tokio, libc.

## Review focus

1. The phone was asleep, or changed networks, with a connection up: found dead at once, not after 75 more seconds.
2. A connection closed from one thread while another waits in `next`, `send` or `open`: each returns, nothing hangs or crashes.
3. A host that answers with another key; one that refuses; an address that isn't one: the words the user saw before, or better.
4. Markdown half streamed (an open fence, a lone `**`, a table's first line), and Markdown nested as agents write it (code in a list, a list in a quote).
5. Emoji and Polish letters before a bold word or a link.

### Task 1: What it costs now
`SpeedActivity`: a 6 KB reply's Markdown read and styled; 150 rows opened, a sidebar of 200 threads changed, and a streamed word, each from sealed bytes to an `Event`. Run on the phone; keep the APK as `before`.

### Task 2: `kapelle-wire`
Move `access/{noise,kwire,deflate}.rs`, `Key`, `Identity`, `hex`, `random_bytes`, `is_since`; `dial`, `secure`, `greet`, `Refusal` from `client.rs`; `connect`, `join`, `Keepalive` from `relay.rs`; `PairingLink` from `pairing.rs`. `Receiver::recv<M: FromMessage>()`, `Sender::send<M: Serialize>()`. All core tests green, unchanged but for paths.

### Task 3: The phone's connection
`crates/android/src/net.rs` and the feature `testing`; `transport/Connection.kt` over it; `noise/`, `Framing.kt`, `Kwire.kt` and their tests gone; `FakeHost` and `DemoHost` on the Rust host. Every test of `SessionTest` and `ComputersTest` green with its assertions as they were.

### Task 4: Markdown
`markdown.rs` moves to `kapelle-text`; `rich.rs` there gives blocks with spans in UTF-16; `ui/Markdown.kt` draws them. The watch gets plain words.

### Task 5: The small rules, and the list's shared cases

### Task 6: After
Measure on the phone; documents; a fresh review; then the user, for the watch.
