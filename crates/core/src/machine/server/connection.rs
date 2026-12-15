//! A laptop's connection: the hello, then a task reading its messages and one writing what goes
//! back, results first and then the output of the jobs it watches.

use super::*;

impl Client {
    /// Sends a result once per connection, and after it `ended`, the end of the job it names.
    pub(super) fn send_result(&mut self, call: CallId, outcome: Outcome, ended: Option<JobInfo>) {
        if self.sent.insert(call) {
            let _ = self.out.send(Out::Send(ToLaptop::Result { call, outcome }));
            if let Some(info) = ended {
                let _ = self.out.send(Out::Ended(info));
            }
        }
    }
}

/// A connection: hello both ways, within `hello_wait`, then a task reading while this one writes.
/// One that says nothing is closed, or it would keep the service from ever quitting.
pub(super) async fn connection(key: u64, stream: UnixStream, ours: Hello, hello_wait: Duration, events: UnboundedSender<Event>) {
    let (mut reader, mut writer) = stream.into_split();
    let laptop = timeout(hello_wait, handshake(&mut reader, &mut writer, &ours)).await.unwrap_or_else(|_| {
        log::info!("remote: a connection said no hello in time, so it is closed");
        None
    });
    if let Some(laptop) = laptop {
        let (out, outgoing) = unbounded_channel();
        let _ = events.send(Event::Hello { key, laptop, out });
        let _reading = AbortOnDrop(spawn_local(read_messages(key, laptop, reader, events.clone())));
        write_messages(writer, outgoing).await;
    }
    let _ = events.send(Event::Gone { key });
}

/// Reads the laptop's hello and answers with ours; the laptop's machine id if the protocols match.
pub(super) async fn handshake(reader: &mut OwnedReadHalf, writer: &mut OwnedWriteHalf, ours: &Hello) -> Option<Id> {
    let body = match read_frame(reader).await {
        Ok(Some(body)) => body,
        Ok(None) => return None,
        Err(err) => {
            log::debug!("remote: a connection broke before its hello: {err}");
            return None;
        }
    };
    let theirs = match wire::decode::<Hello>(&body) {
        Ok(Decoded::Message(hello)) => hello,
        Ok(Decoded::Skipped) | Err(_) => {
            log::warn!("remote: a connection didn't start with a hello, so it is closed");
            return None;
        }
    };
    log::debug!("remote: from laptop: {}", describe(&theirs));
    log::debug!("remote: to laptop: {}", describe(ours));
    if let Err(err) = write_frame(writer, &wire::encode(ours)).await {
        log::debug!("remote: a connection broke during its hello: {err}");
        return None;
    }
    if theirs.protocol != PROTOCOL_VERSION {
        log::info!("remote: Kapelle {} speaks protocol {}, this one {PROTOCOL_VERSION}; its connection is closed", theirs.kapelle, theirs.protocol);
        return None;
    }
    Some(theirs.machine)
}

/// Hands each message from the laptop to the service until the connection ends.
pub(super) async fn read_messages(key: u64, laptop: Id, mut reader: OwnedReadHalf, events: UnboundedSender<Event>) {
    loop {
        let body = match read_frame(&mut reader).await {
            Ok(Some(body)) => body,
            Ok(None) => break,
            Err(err) => {
                log::debug!("remote: a connection broke: {err}");
                break;
            }
        };
        match wire::decode::<ToPc>(&body) {
            Ok(Decoded::Message(msg)) => {
                log::debug!("remote: from laptop: {}", describe(&msg));
                let _ = events.send(Event::Message { key, laptop, msg });
            }
            Ok(Decoded::Skipped) => {
                if let Some(call) = wire::skipped_call(&body) {
                    let _ = events.send(Event::Unknown { laptop, call });
                }
            }
            Err(err) => {
                log::warn!("remote: a message from the laptop doesn't decode, so its connection is closed: {err}");
                break;
            }
        }
    }
    let _ = events.send(Event::Gone { key });
}

/// A job's output on its way to one connection.
pub(super) struct Watching {
    output: JobOutput,
    /// The job's end, sent once all its output has been.
    ended: Option<JobInfo>,
}

/// Writes what the service sends and the output of watched jobs, until the service lets go of the
/// connection or it breaks. A job's end goes out after the last of its output.
pub(super) async fn write_messages(mut writer: OwnedWriteHalf, mut outgoing: UnboundedReceiver<Out>) {
    let mut watches: HashMap<JobId, Watching> = HashMap::new();
    loop {
        let msg = tokio::select! {
            // Results first, so a long output doesn't hold them back.
            biased;
            out = outgoing.recv() => match out {
                None => return,
                Some(Out::Send(msg)) => msg,
                Some(Out::Watch { job, output, ended }) => {
                    // A job's end held for the watch this one replaces still goes out after its output.
                    let ended = ended.or_else(|| watches.remove(&job).and_then(|watching| watching.ended));
                    watches.insert(job, Watching { output, ended });
                    continue;
                }
                // Its output stops, but not the end the laptop was owed.
                Some(Out::Unwatch(job)) => match watches.remove(&job).and_then(|watching| watching.ended) {
                    Some(info) => ToLaptop::JobEnded { job: info },
                    None => continue,
                },
                Some(Out::Ended(info)) => match watches.get_mut(&info.id) {
                    Some(watching) => {
                        watching.ended = Some(info);
                        continue;
                    }
                    None => ToLaptop::JobEnded { job: info },
                },
            },
            (job, piece) = next_piece(&mut watches) => match piece {
                Some((from, bytes)) => ToLaptop::Output { job, from, bytes: bytes.into() },
                None => match watches.remove(&job).and_then(|watching| watching.ended) {
                    Some(info) => ToLaptop::JobEnded { job: info },
                    None => continue,
                },
            },
        };
        log::debug!("remote: to laptop: {}", describe(&msg));
        match write_frame(&mut writer, &wire::encode(&msg)).await {
            Ok(()) => {}
            // Too large for a frame, refused before anything was written: the connection is fine.
            Err(err) if err.kind() == io::ErrorKind::InvalidInput => log::error!("remote: a message wasn't sent: {err}"),
            Err(err) => {
                log::debug!("remote: a connection broke: {err}");
                return;
            }
        }
    }
}

/// The next piece of any watched job's output, or `None` with the job whose output has all been sent.
pub(super) fn next_piece(watches: &mut HashMap<JobId, Watching>) -> impl Future<Output = (JobId, Option<(u64, Vec<u8>)>)> + '_ {
    poll_fn(move |cx| {
        for (job, watching) in watches.iter_mut() {
            if let Poll::Ready(piece) = Pin::new(&mut watching.output).poll_next(cx) {
                return Poll::Ready((*job, piece));
            }
        }
        Poll::Pending
    })
}

/// Ends a task when dropped.
pub(super) struct AbortOnDrop(pub(super) JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}
