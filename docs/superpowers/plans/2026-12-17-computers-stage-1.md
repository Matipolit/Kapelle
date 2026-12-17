# Computers, stage 1: switches and the Computers page — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every paired key carries three switches that the service enforces, and one Settings page, Computers, replaces Machines and Remote access.

**Architecture:** The switches (`Allows`) live on each `Device` in `config.json`; `Service::command_from` sorts every command from a paired key into steer / projects / files / only-here and refuses what the key's switches don't allow. Pairing becomes two-sided: a computer that takes a link gets the other as a device with every switch off, and tells it how to reach it back. The window's page merges devices, hosts and ssh machines into one row per computer (by key, and by the service id the welcome now carries).

**Tech Stack:** Rust (kapelle-core service, serde), Qt/QML with Kirigami FormCard (crates/app).

**Spec:** `docs/superpowers/specs/2026-12-17-kapelle-computers-design.md` (sections "Settings → Computers", "The three switches", "Pairing", "What a user of today's Kapelle sees after the update").

## Global Constraints

- The UI never says "machine" or "remote"; it says "computer", "this computer", "device".
- A paired key may never change settings, pairing, the switches, the relay, computers, import chats, or quit Kapelle.
- Upgrading: a device in today's config gets steer **on**, add projects **on**, files **off**. No key gains anything.
- Config stays readable by 0.8.14 (new fields only, unknown fields ignored); this is a patch bump (0.8.15).
- `for` in the hello, the `work` and `stream` connections are stage 2: here "Use files and run commands" only widens the reader.
- Never `cargo fmt`; integration tests run as `cargo test -p kapelle-core --test integration <file>::`.

## Review Focus

1. A key with steer off is let in anyway (its connection must be refused at the hello, with words).
2. A switch turned off while the key is connected doesn't take effect until it reconnects (steer off must cut it at once; files off must apply to the next command).
3. A reader link with `..`, `~`, or an absolute path, or a symlink inside the project pointing out, escapes the steer-only folder limit.
4. Pairing events (the link, its QR code, the device list) reach a paired client.
5. A config of today's shape, saved by this build and read back, changes what any key may do.

---

### Task 1: The switches in the config

**Files:**
- Modify: `crates/core/src/config.rs`

**Interfaces:**
- Produces: `pub struct Allows { pub steer: bool, pub files: bool, pub projects: bool }` (serde camelCase, `Copy`, `Default` = all off); `Allows::PHONE` (steer, projects), `Allows::LEGACY` = `PHONE`; `Allows::any(&self) -> bool`.
- `Device` gains `#[serde(default = "legacy")] pub may: Allows` and `#[serde(default)] pub computer: bool`.
- `RemoteHost` gains `#[serde(default)] pub id: Option<Id>` and `#[serde(default)] pub allows: Option<Allows>` (what it lets this computer do, as last told).

- [ ] Test `a_device_of_today_keeps_what_it_could_do`: `{"remoteAccess":{"devices":[{"name":"Pixel","key":K}]}}` loads with `may == Allows { steer: true, files: false, projects: true }`, `computer == false`; saved and loaded again it is equal.
- [ ] Extend `save_then_load_is_identity` with non-default `may`, `computer`, `id`, `allows`.
- [ ] Implement; run `cargo test -p kapelle-core config::`.

### Task 2: The protocol

**Files:**
- Modify: `crates/core/src/access/mod.rs`, `crates/core/src/protocol.rs`, `crates/core/src/access/client.rs`

**Interfaces:**
- `Hello.reach: Option<Reach>` with `pub struct Reach { pub direct: Vec<String>, pub relay: Option<String> }` (skip if none): a Kapelle with remote access on says how to reach it back.
- `Welcome.id: Option<Id>` (the service's machine id, `Store::machine()`), `Welcome.allows: Option<Allows>` (what the client's key may do there).
- `Command::PairDevice { #[serde(default)] may: Option<Allows> }` (`None`: `Allows::PHONE`).
- `Command::SetAllows { key: String, may: Allows }`.
- `RemoteAccessView.paired: Vec<PairedView>`: `PairedView { name, key, computer, connected: u32, paired: i64, may: Allows, allows: Option<Allows>, direct: Vec<String>, relay: Option<String>, host: bool, machine: Option<String> }` — one per key among devices and hosts; `machine`: the ssh machine whose id is the host's.
- `client::pair(link, me, name, reach: Option<Reach>) -> Result<RemoteHost, Refusal>` keeps the welcome's `id` and `allows`.

- [ ] Update the protocol round-trip tests (command and event counts) with the new commands; a welcome without `id`/`allows` and a hello without `reach` still read.
- [ ] Implement; run `cargo test -p kapelle-core protocol:: access::`.

### Task 3: The service enforces the switches

**Files:**
- Modify: `crates/core/src/service/dispatch.rs`, `crates/core/src/service/access.rs`, `crates/core/src/service/reader.rs`
- Test: `crates/core/tests/service_access.rs`

**Interfaces:**
- `enum Needs { Steer, Projects, Files, Here }` and `fn needs(command: &Command) -> Needs` in `dispatch.rs`, per the spec's table: Projects = AddProject, RenameProject, SetProjectColor, RemoveProject, MoveProject, ListFolders, the four profile commands; Here = SetTitleModel, SetTextSize, SetUsageShown, ListT3Chats, ImportT3Chats, Add/Edit/Remove/Accept/TestMachine, SetRemoteAccess, SetRelayPassword, PairDevice, CancelPairing, RemoveDevice, PairWithHost, RemoveRemoteHost, SetAllows, Shutdown; Steer = the rest. ReadFile/ReadImage are Steer, limited to the project's folder without Files.
- Refusal words: `"<this computer's name> doesn't let this device <do it>."` as a `Problem` to that client only.
- `admit` refuses a key whose `may.steer` is off: "<name> doesn't let this computer see its threads; turn that on in Settings → Computers there."
- `SetAllows` saves, emits, and cuts the key's clients when steer goes off. On a key known only as a host, it makes the device (`computer: true`).
- `emit_remote_access` goes to the window only.

- [ ] Tests in `service_access.rs`: `a_paired_key_may_only_what_it_is_allowed` (each Needs class refused/accepted by its switch; `SetTextSize` and `PairDevice` refused even with all on); `a_key_that_may_not_steer_is_not_let_in`; `turning_steer_off_cuts_the_key_at_once`; `a_steer_only_key_reads_only_inside_its_projects` (inside: Text; `../x`, `/etc/hostname`, `~/x`, a symlink out: Unreadable with the words; with files on: read); `pairing_is_told_to_the_window_alone`.
- [ ] Implement; run `cargo test -p kapelle-core --test integration service_access::`.

### Task 4: Pairing both ways

**Files:**
- Modify: `crates/core/src/service/access.rs`, `crates/core/src/access/client.rs`, `crates/app` callers of `client::pair`

**Interfaces:**
- `PairDevice { may }` keeps `may` with the secret; the device made at admit gets it, and `computer = hello.reach.is_some()`.
- At admit, a hello with `reach` from a device saves/updates a `RemoteHost` for it (same key; `allows: None`).
- `paired_with_host`: the host's key is also kept as a device with `Allows::default()` and `computer: true` (unless known).
- The welcome carries `id: Some(store.machine())` and `allows: Some(device.may)`.

- [ ] Tests: `a_computer_that_pairs_is_known_both_ways` (hello with reach → device with computer + host with the reach); `taking_a_link_lets_the_other_do_nothing_yet` (service-level: `paired_with_host(Ok(host))` → device with all off); welcome carries id and allows.
- [ ] Implement; run the access tests.

### Task 5: Settings → Computers

**Files:**
- Create: `crates/app/src/qml/ComputersPage.qml`, `crates/app/src/qml/MachineList.qml` (the cards of `MachinesPage.qml`, with `names` to show and `adding` to offer the add card)
- Delete: `crates/app/src/qml/MachinesPage.qml`, `crates/app/src/qml/RemoteAccessPage.qml`
- Modify: `SettingsPage.qml` (one category `computers`), `Main.qml` (`openSettings("computers")`), `ui/backend.rs` (`pairDevice(steer, files, projects)`, `setAllows(key, steer, files, projects)`), qml resource list.

Layout (as the spec's sketch): "This computer" card (let in; reaching details folded under "Reaching this computer"); "Paired" rows from `remoteAccess.paired` with "It lets this computer: …", three switches, Open / Remove, and the twin ssh machine's card inside; the pairing card with the three switches (phone preset) before "Show the link"; "Add a computer by link…"; "Over ssh" = `MachineList` of the machines no paired row holds.

- [ ] `what_qml_uses_exists` passes; a test that `ComputersPage.qml`'s visible strings say no "machine"/"remote".
- [ ] Shot the page offscreen (`tools/shot.sh`) and look at it.

### Task 6: Release

- [ ] README "Where things are"/settings text, CHANGELOG 0.8.15, `Version: 0.8.15`, tag, sweep.
