# Kapelle

A desktop app for working with coding agents, in Rust with a Qt Quick
interface through [qtbridge](https://crates.io/crates/qtbridge). It runs
the agent tools already installed on the machine (Claude Code first) itself;
there is no server to start and nothing to sign up for.

It is being built in stages; `docs/superpowers/specs/` has the design and
`docs/superpowers/plans/` the plan for the stage in progress.

## Running

```sh
cargo run -p kapelle
```

## What it needs

To build: Rust, Qt ≥ 6.10 with `qmake` on `PATH`, Qt's private headers and
`qmlcachegen` (Debian/Ubuntu: `qt6-base-dev qt6-base-private-dev
qt6-declarative-dev qt6-declarative-private-dev qt6-declarative-dev-tools`).

To run: the QML modules `org.kde.kirigami`, `org.kde.kirigamiaddons` and
`org.kde.syntaxhighlighting` (on Plasma they are there already), and
`claude` on `PATH`.

Linux only for now.
