//! One Kapelle per data folder (`--data`): two on the same data would both write the same
//! database and run the same threads' agents. The first one listens on a
//! socket of its own (`$XDG_RUNTIME_DIR/kapelle-<uid>/<name>.sock`); a
//! later one finds it there, asks it to show its window and exits.
//!
//! The listener is a thread blocked on accepting, so it costs nothing until
//! another Kapelle starts. Taken from qtcord.

use std::io::{BufRead, BufReader, Write};

/// What a later Kapelle asks for: the window, raised. On Wayland a window may
/// only take the focus with an activation token, which the launcher gave the
/// later process (`XDG_ACTIVATION_TOKEN`); it comes along.
pub struct ShowRequest {
    pub activation_token: Option<String>,
}

pub enum Claim {
    /// We're the first: serve `Listener` to hear from later ones.
    First(Listener),
    /// Another Kapelle on this data runs, and was asked to show itself.
    Running,
}

/// Claims `name` (the data folder's), or hands over to the Kapelle that has it.
/// If neither works out (no runtime directory, say), we run anyway, alone.
pub fn claim(name: &str) -> Claim {
    match imp::claim(name) {
        Ok(claim) => claim,
        Err(err) => {
            log::warn!("couldn't check for another Kapelle: {err}");
            Claim::First(Listener(None))
        }
    }
}

/// A claim's listening side; nothing listens if the claim failed.
pub struct Listener(Option<imp::Server>);

impl Listener {
    /// Calls `show` (on the listener's thread) whenever a later Kapelle asks.
    pub fn serve(self, show: impl Fn(ShowRequest) + Send + 'static) {
        let Some(server) = self.0 else { return };
        let spawned = std::thread::Builder::new().name("kapelle-instance".into()).spawn(move || server.serve(&show));
        if let Err(err) = spawned {
            log::warn!("couldn't listen for another Kapelle: {err}");
        }
    }
}

/// A later Kapelle's request, one line: `show` and the activation token if
/// there is one.
fn request_line() -> String {
    match std::env::var("XDG_ACTIVATION_TOKEN") {
        Ok(token) if !token.is_empty() && !token.contains(char::is_whitespace) => format!("show {token}\n"),
        _ => "show\n".to_owned(),
    }
}

fn parse_request(line: &str) -> Option<ShowRequest> {
    let mut words = line.split_whitespace();
    // A token goes into the environment, which can't hold a NUL (setting it
    // would panic); real ones are printable ASCII.
    let token = |t: &&str| t.bytes().all(|b| b.is_ascii_graphic());
    (words.next() == Some("show")).then(|| ShowRequest { activation_token: words.next().filter(token).map(str::to_owned) })
}

/// Reads one request from a connection and acts on it.
fn handle(stream: impl std::io::Read, show: &dyn Fn(ShowRequest)) {
    let mut line = String::new();
    // A request is one short line; don't let anything else grow.
    if BufReader::new(stream.take(4096)).read_line(&mut line).is_ok()
        && let Some(request) = parse_request(&line)
    {
        show(request);
    }
}

fn send_request(mut stream: impl Write) -> std::io::Result<()> {
    stream.write_all(request_line().as_bytes())?;
    stream.flush()
}

mod imp {
    use std::io;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};

    use super::{Claim, Listener, ShowRequest};

    pub struct Server(UnixListener);

    impl Server {
        pub fn serve(self, show: &dyn Fn(ShowRequest)) {
            for stream in self.0.incoming() {
                match stream {
                    Ok(stream) => {
                        // One that connects and says nothing mustn't hold up the next.
                        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                        super::handle(stream, show)
                    }
                    Err(err) => log::debug!("another Kapelle's connection failed: {err}"),
                }
            }
        }
    }

    fn socket_path(base: &Path, name: &str) -> io::Result<PathBuf> {
        // A directory of our own that only we can enter, in the runtime
        // directory (the user's alone) or the temporary one.
        // SAFETY: getuid can't fail.
        let dir = base.join(format!("kapelle-{}", unsafe { libc::getuid() }));
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
        if std::fs::metadata(&dir)?.permissions().mode() & 0o077 != 0 {
            return Err(io::Error::other(format!("{} is open to others", dir.display())));
        }
        Ok(dir.join(format!("{name}.sock")))
    }

    pub fn claim(name: &str) -> io::Result<Claim> {
        let base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        claim_in(&base, name)
    }

    pub fn claim_in(base: &Path, name: &str) -> io::Result<Claim> {
        let path = socket_path(base, name)?;
        match UnixStream::connect(&path) {
            Ok(stream) => {
                super::send_request(stream)?;
                return Ok(Claim::Running);
            }
            // Left behind by a Kapelle that didn't exit cleanly.
            Err(err) if err.kind() == io::ErrorKind::ConnectionRefused => std::fs::remove_file(&path)?,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
        Ok(Claim::First(Listener(Some(Server(UnixListener::bind(&path)?)))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_carry_the_activation_token() {
        assert!(parse_request("show\n").is_some_and(|r| r.activation_token.is_none()));
        let request = parse_request("show abc-123\n").unwrap();
        assert_eq!(request.activation_token.as_deref(), Some("abc-123"));
        assert!(parse_request("quit\n").is_none());
        // Not a token anything real sends; it would panic going into the environment.
        assert!(parse_request("show a\0b\n").is_some_and(|r| r.activation_token.is_none()));
    }

    #[test]
    fn a_second_claim_asks_the_first_to_show() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let Claim::First(listener) = imp::claim_in(dir, "test").unwrap() else { panic!("nobody had it") };
        let (sent, shown) = std::sync::mpsc::channel();
        listener.serve(move |request| sent.send(request.activation_token).unwrap());
        assert!(matches!(imp::claim_in(dir, "test").unwrap(), Claim::Running));
        let token = shown.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert_eq!(token, std::env::var("XDG_ACTIVATION_TOKEN").ok().filter(|t| !t.is_empty()));
    }
}
