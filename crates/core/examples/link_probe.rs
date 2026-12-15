//! Measures the link to a Kapelle service on another machine, with the profile `default`'s
//! machine id and ssh command:
//! `link_probe <destination> ping <n>` prints the median and 95th percentile of `n` Ping round trips;
//! `link_probe <destination> run '<command>'` runs a foreground job and prints its result when it
//! arrives, however long that takes and across lost connections.

use std::sync::Arc;
use std::time::{Duration, Instant};

use kapelle_core::config::{Config, Paths};
use kapelle_core::machine::link::{LinkConfig, LinkEvent, SshDial, spawn_link};
use kapelle_core::machine::wire::{Outcome, Reply, Request};
use kapelle_core::store::Store;
use tokio::task::LocalSet;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [destination, "ping", n] => match n.parse::<usize>() {
            Ok(n) if n > 0 => probe(destination, Mode::Ping(n)),
            _ => Err("n is a number above 0".to_owned()),
        },
        [destination, "run", command] => probe(destination, Mode::Run((*command).to_owned())),
        _ => Err("usage: link_probe <destination> ping <n> | link_probe <destination> run '<command>'".to_owned()),
    };
    if let Err(message) = result {
        eprintln!("{message}");
        std::process::exit(1);
    }
}

enum Mode {
    Ping(usize),
    Run(String),
}

/// Seconds since the probe started, for the events on stderr.
fn stamp(start: Instant) -> String {
    format!("[{:8.3}s]", start.elapsed().as_secs_f64())
}

fn probe(destination: &str, mode: Mode) -> Result<(), String> {
    let paths = Paths::for_data("default");
    let dial = SshDial::new(&Config::load(&paths.config_file).ssh_command, destination, "default")?;
    let machine = Store::open(&paths.database()).map_err(|err| format!("couldn't open the database: {err}"))?.machine();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|err| format!("couldn't start: {err}"))?;
    LocalSet::new().block_on(&runtime, async {
        let start = Instant::now();
        let (events, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let link = spawn_link(LinkConfig::new(destination, machine, None), Arc::new(dial), events);
        // Prints what happens to the connection while the calls wait.
        tokio::task::spawn_local(async move {
            while let Some(event) = receiver.recv().await {
                match event {
                    LinkEvent::Connected { kapelle, .. } => eprintln!("{} connected (Kapelle {kapelle})", stamp(start)),
                    LinkEvent::Disconnected { reason } => eprintln!("{} disconnected: {reason}", stamp(start)),
                    LinkEvent::Refused { message, .. } => eprintln!("{} refused: {message}", stamp(start)),
                    _ => {}
                }
            }
        });
        match mode {
            Mode::Ping(n) => {
                // The first call waits for the connection; it isn't timed.
                match link.call(Request::Ping).1.await {
                    Ok(Outcome::Done(Reply::Pong)) => {}
                    other => return Err(format!("the first ping got {other:?}")),
                }
                let mut times = Vec::with_capacity(n);
                for _ in 0..n {
                    let began = Instant::now();
                    match link.call(Request::Ping).1.await {
                        Ok(Outcome::Done(Reply::Pong)) => times.push(began.elapsed()),
                        other => return Err(format!("a ping got {other:?}")),
                    }
                }
                times.sort();
                let ms = |at: Duration| at.as_secs_f64() * 1000.0;
                let median = ms(times[times.len() / 2]);
                let p95 = ms(times[((times.len() * 95).div_ceil(100)).clamp(1, times.len()) - 1]);
                println!("{n} pings to {destination}: median {median:.3} ms, p95 {p95:.3} ms, min {:.3} ms, max {:.3} ms", ms(times[0]), ms(times[times.len() - 1]));
                Ok(())
            }
            Mode::Run(command) => {
                let request = Request::RunJob { dir: "/tmp".to_owned(), command, label: "link_probe".to_owned(), thread: None, foreground: true };
                match link.call(request).1.await {
                    Ok(Outcome::Done(Reply::JobFinished { job, tail })) => {
                        println!("{} {:?}", stamp(start), job.status);
                        println!("{}", String::from_utf8_lossy(&tail).trim_end());
                        Ok(())
                    }
                    other => Err(format!("{} the job got {other:?}", stamp(start))),
                }
            }
        }
    })
}
