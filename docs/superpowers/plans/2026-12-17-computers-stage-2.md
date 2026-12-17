# Computers, stage 2: work without ssh — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A project's folder can be on a paired computer that lets this one use its files and commands, reached over the paired connection (directly or through the relay) instead of ssh.

**Architecture:** A hello says what the connection is `for`: `steer` (today's), `work` or `stream`. A `work` connection is `kapelle --serve` without ssh: after the welcome the host pipes its bytes to its own machine service's socket (starting the service if need be), so the machine link, its service, jobs and screens are unchanged. On the other side a `PairedDial` (a `machine::link::Dial`) dials the paired computer, says hello `for: work`, and bridges the Noise byte messages to an in-memory duplex pipe. A machine in `config.json` gains `paired: <key>`; such a machine is dialed the paired way first and over ssh (if it has a destination) after.

**Tech Stack:** Rust, tokio, the existing Noise transport (`access::noise::{Sender::send_bytes, Receiver::recv_bytes}`), `machine::serve`.

**Spec:** `docs/superpowers/specs/2026-12-17-kapelle-computers-design.md` ("Connections", "What is there today", build order stage 2).

## Global Constraints

- Hellos without `for` mean `steer`; a 0.8.15 host refuses nothing new (it ignores `for` and treats the connection as steer — the client then fails at the machine link's hello, with words).
- `work` needs "Use files and run commands"; `steer` needs "See and steer threads". A switch turned off closes the connections that need it at once.
- Jobs started over a `work` connection outlive it (the machine service already keeps them).
- The UI says "computer", never "machine" or "remote".
- Never `cargo fmt`; integration tests: `cargo test -p kapelle-core --test integration <file>::`.

## Review Focus

1. A `work` hello from a key whose files switch is off is piped anyway.
2. Files turned off while a `work` connection is open leaves it open.
3. The host's machine service isn't running and can't be started: the client must get words, not a hang.
4. A paired machine whose computer is unreachable directly falls back to the relay, then to ssh when it has a destination.
5. A `work` client receives steer events (sidebar, threads) through the Hub.

---

### Task 1: `for` in the hello

**Files:** `crates/core/src/access/mod.rs`

- `pub enum Purpose { Steer, Work, Stream }` (serde lowercase, `Default` = Steer); `Hello.purpose: Purpose` serialized as `"for"`, skipped when Steer.
- Test `a_hello_says_what_it_is_for`: `{"protocol":1,"name":"x"}` reads as Steer; `{"for":"work",…}` as Work; a Steer hello writes no `for`.

### Task 2: The host pipes a `work` connection to its machine service

**Files:** `crates/core/src/access/host.rs`, `crates/core/src/service/access.rs`, `crates/core/src/service/mod.rs` (`ServiceConfig.machine_starter: Option<Arc<dyn Starter>>`), `crates/core/src/machine/serve.rs` (`Starter: Send + Sync`; `pub async fn connect(socket, starter: Option<&dyn Starter>)`), `crates/app/src/main.rs` and test constructors.

- `admit`: Steer needs `may.steer`; Work needs `may.files` ("<name> doesn't let this computer use its files and commands; turn that on in Settings → Computers there."); Stream needs files (stage 2: no job stream yet).
- `Admitted.work: Option<WorkPlace>` (`socket: PathBuf`, `starter`); the session, for Work, connects and copies `recv_bytes` → socket and socket reads → `send_bytes` (chunks ≤ 64 KiB) until either ends or the service lets it go (its events channel closes).
- A work client isn't in the Hub (no events); it is in `access.clients` (counted connected) with its purpose; `set_allows` cuts work clients when files goes off, steer clients when steer goes off.
- Tests in `service_access.rs` (an echo listener at the host's `remote.sock`): `a_work_connection_is_piped_to_the_machine_service`, `work_needs_files`, `turning_files_off_ends_work_connections`, `a_work_client_gets_no_events`.

### Task 3: A paired computer as a project's folder

**Files:** `crates/core/src/access/client.rs` (`PairedDial`), `crates/core/src/config.rs` (`MachineConfig.paired: Option<Key>`), `crates/core/src/service/machines.rs` (dialing), `crates/core/src/service/access.rs` (machine entries).

- `PairedDial { host: RemoteHost, me: Identity, name: String, ssh: Option<Arc<dyn Dial>> }`: `client::dial` then hello `for: work`; a refusal is the dial's error, with the host's words; on failure to reach, `ssh` is tried when there is one.
- The service dials a machine with `paired` through a `PairedDial` built from the `RemoteHost` with that key; a machine whose key has no host says so.
- When a check or a pairing learns that a computer lets this one use its files: the ssh machine with its id gains `paired`; else a machine `{ name: <host name, unique>, ssh: "", paired: key, id }` is made. Turning it off there keeps the machine (its projects stay; dialing is refused with its words).
- Test `a_project_folder_on_a_paired_computer`: two harnesses paired by link; the PC lets files; the PC's machine service runs on the PC harness's paths with its id (in-process); the laptop gets machine `PC`; `ListFolders { machine: "PC" }` answers the PC's folders; `AddProject { machine: Some("PC") }` makes a project there.

### Task 4: The page and Add project

**Files:** `ComputersPage.qml`, `crates/core/src/protocol.rs` (`PairedView.projects: u32`)

- A paired row that holds projects of this computer's says "Its files and commands hold N projects here".
- Add project's "On {name}…" lists the paired computer as it lists ssh ones (it is a machine), greyed with its reason when it is refused.

### Task 5: Docs and release

- README, CHANGELOG 0.8.16, version, tag, sweep. Show me over a `stream` connection and "jobs it started" on the host's row are said as still to come (stage 2b) if not done.
