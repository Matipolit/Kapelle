//! A bad mobile network, simulated: a pipe with a bandwidth, a delay and cuts, for tests under
//! tokio's paused time, where minutes of waiting take no time at all.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use snow::StatelessTransportState;
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, ReadHalf, WriteHalf, duplex};
use tokio::sync::mpsc::unbounded_channel;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep_until};

use super::Identity;
use super::noise::{self, Receiver, Sender};

/// What a packet carries at most, and what TCP and IP add to each (with timestamps).
const PACKET: usize = 1348;
pub const PACKET_COST: u64 = 52;

#[derive(Clone, Copy)]
pub struct Network {
    /// Bytes a second, each way.
    pub speed: u64,
    /// One way.
    pub delay: Duration,
}

/// EDGE at the edge of its cell.
pub const POOR: Network = Network { speed: 6_000, delay: Duration::from_millis(400) };

/// What went over it, headers included.
#[derive(Clone, Default)]
pub struct Meter {
    pub down: Arc<AtomicU64>,
    pub up: Arc<AtomicU64>,
}

impl Meter {
    pub fn down(&self) -> u64 {
        self.down.load(Ordering::Relaxed)
    }
    pub fn up(&self) -> u64 {
        self.up.load(Ordering::Relaxed)
    }
}

/// A connection over the network: dropping `cut` breaks it off, for both sides at once.
pub struct Cut(Vec<JoinHandle<()>>);

impl Drop for Cut {
    fn drop(&mut self) {
        self.0.iter().for_each(JoinHandle::abort);
    }
}

fn carry(mut from: ReadHalf<DuplexStream>, mut to: WriteHalf<DuplexStream>, network: Network, meter: Arc<AtomicU64>) -> Vec<JoinHandle<()>> {
    let (packets, mut arriving) = unbounded_channel::<(Instant, Vec<u8>)>();
    let sending = crate::task::spawn(async move {
        let mut buffer = [0u8; PACKET];
        let mut free = Instant::now();
        while let Ok(n @ 1..) = from.read(&mut buffer).await {
            let cost = n as u64 + PACKET_COST;
            meter.fetch_add(cost, Ordering::Relaxed);
            free = free.max(Instant::now()) + Duration::from_micros(cost * 1_000_000 / network.speed);
            sleep_until(free).await;
            if packets.send((free + network.delay, buffer[..n].to_vec())).is_err() {
                return;
            }
        }
    });
    let receiving = crate::task::spawn(async move {
        while let Some((at, bytes)) = arriving.recv().await {
            sleep_until(at).await;
            if to.write_all(&bytes).await.is_err() {
                return;
            }
        }
        let _ = to.shutdown().await;
    });
    vec![sending, receiving]
}

/// The two ends of a connection over `network`: the client's, then the host's.
pub fn connection(network: Network, meter: &Meter) -> (DuplexStream, DuplexStream, Cut) {
    // As much as a kernel holds for a connection this slow.
    let (client, near) = duplex(32 * 1024);
    let (host, far) = duplex(32 * 1024);
    let ((near_r, near_w), (far_r, far_w)) = (tokio::io::split(near), tokio::io::split(far));
    let mut tasks = carry(near_r, far_w, network, meter.up.clone());
    tasks.extend(carry(far_r, near_w, network, meter.down.clone()));
    (client, host, Cut(tasks))
}

pub type End = (Receiver<ReadHalf<DuplexStream>>, Sender<WriteHalf<DuplexStream>>);

fn end(state: Arc<StatelessTransportState>, stream: DuplexStream) -> End {
    let (r, w) = tokio::io::split(stream);
    noise::split(state, r, w)
}

/// As `connection`, after the handshake.
pub async fn secured(network: Network, meter: &Meter) -> (End, End, Cut) {
    let (mut client, mut host, cut) = connection(network, meter);
    let (me, them) = (Identity::generate(), Identity::generate());
    let (c, h) = tokio::join!(noise::handshake(&mut client, &me, true), noise::handshake(&mut host, &them, false));
    (end(c.unwrap().1, client), end(h.unwrap().1, host), cut)
}

mod tests {
    use super::*;
    use crate::access::{Message, client, host};
    use crate::model::{Id, Item, ItemBody};
    use crate::protocol::{Command, Event};
    use std::sync::Mutex;
    use tokio::sync::mpsc;

    /// Words that don't compress to nothing.
    pub fn noise_text(bytes: usize) -> String {
        let mut n = 7u64;
        std::iter::repeat_with(|| {
            n = n.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            char::from(b'!' + (n >> 33) as u8 % 90)
        })
        .take(bytes)
        .collect()
    }

    /// Seen on a phone's connection: an opening that takes over a minute was cut off by the side
    /// that waited for it, and asked for again, for ever.
    #[tokio::test(start_paused = true)]
    async fn a_message_slower_than_the_patience_arrives() {
        let ((mut c_recv, mut c_send), (mut h_recv, mut h_send), _cut) = secured(POOR, &Meter::default()).await;
        let (events, mut from_service) = mpsc::unbounded_channel();
        let thread = Id::new();
        let item = Item { id: Id::new(), thread, parent: None, created_at: 0, updated_at: 0, body: ItemBody::notice(noise_text(1_200_000)) };
        events.send(Event::ItemAdded { item: item.clone() }).unwrap();
        let started = Instant::now();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let host = {
            let asked = asked.clone();
            crate::task::spawn(async move {
                let tell: host::Tell = Arc::new(move |said| {
                    if let host::ToService::Command { command, .. } = said {
                        asked.lock().unwrap().push((command, started.elapsed()));
                    }
                });
                host::serve(&mut h_recv, &mut h_send, &mut from_service, 1, &tell).await
            })
        };
        let mut kept = client::Kept::default();
        let (commands, mut to_send) = mpsc::unbounded_channel();
        commands.send(Command::Stop { thread }).unwrap();
        let got = Arc::new(Mutex::new(Vec::new()));
        let sink: crate::service::EventSink = {
            let got = got.clone();
            Arc::new(move |event| got.lock().unwrap().push(event))
        };
        let talk = client::connected(&mut c_recv, &mut c_send, &mut to_send, &mut kept, env!("CARGO_PKG_VERSION"), &sink);
        let ended = tokio::time::timeout(Duration::from_secs(400), talk).await;
        assert!(ended.is_err(), "the client gave it up: {ended:?}");
        assert!(!host.is_finished(), "the host gave it up");
        assert_eq!(got.lock().unwrap()[..], [Event::ItemAdded { item }]);
        // And the host heard what was asked meanwhile, not once it was done sending.
        assert!(matches!(asked.lock().unwrap()[..], [(Command::Stop { .. }, after)] if after < Duration::from_secs(5)), "{:?}", asked.lock().unwrap());
        drop(events);
    }
}
