//! One Kapelle per data folder (`--data`): two on the same data would both write the same
//! database and run the same threads' agents. The first one listens on a
//! socket of its own (`$XDG_RUNTIME_DIR/kapelle-<uid>/<name>.sock`); a
//! later one finds it there, hands it its request (show the window, or add a
//! project) and exits.
//!
//! The listener is a thread blocked on accepting, so it costs nothing until
//! another Kapelle starts. Taken from qtcord.

use std::io::{BufRead, BufReader, Write};

use kapelle_core::model::Id;

/// A request is one line of at most this many bytes, newline included.
pub const LINE_MAX: usize = 4096;

/// What a later Kapelle asks for. On Wayland a window may only take the focus
/// with an activation token, which the launcher gave the later process
/// (`XDG_ACTIVATION_TOKEN`); it comes along.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// The window, raised.
    Show { activation_token: Option<String> },
    /// `--add-project`: the folder `path` on the machine named `machine` added
    /// as a project, in the profile `profile` if given (else the one shown), and the window
    /// raised to show it, or what went wrong.
    AddProject { machine: String, path: String, profile: Option<Id>, activation_token: Option<String> },
}

impl Request {
    pub fn show() -> Request {
        Request::Show { activation_token: activation_token() }
    }

    pub fn add_project(machine: &str, path: &str, profile: Option<Id>) -> Request {
        Request::AddProject { machine: machine.to_owned(), path: path.to_owned(), profile, activation_token: activation_token() }
    }

    /// As it is sent: `show` and the token if there is one, or `add-project`
    /// and a JSON object, which carries any path on one line.
    fn line(&self) -> String {
        match self {
            Request::Show { activation_token: Some(token) } => format!("show {token}\n"),
            Request::Show { activation_token: None } => "show\n".to_owned(),
            Request::AddProject { machine, path, profile, activation_token } => {
                let mut fields = serde_json::json!({ "machine": machine, "path": path });
                if let Some(profile) = profile {
                    fields["profile"] = profile.to_string().into();
                }
                if let Some(token) = activation_token {
                    fields["token"] = token.as_str().into();
                }
                format!("add-project {fields}\n")
            }
        }
    }

    /// Whether the line fits in what the first Kapelle reads.
    pub fn fits(&self) -> bool {
        self.line().len() <= LINE_MAX
    }
}

pub enum Claim {
    /// We're the first: serve `Listener` to hear from later ones.
    First(Listener),
    /// Another Kapelle on this data runs, and was handed the request.
    Running,
}

/// Claims `name` (the data folder's), or hands `request` to the Kapelle that has it.
/// If neither works out (no runtime directory, say), we run anyway, alone.
pub fn claim(name: &str, request: &Request) -> Claim {
    match imp::claim(name, request) {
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
    /// Calls `act` (on the listener's thread) whenever a later Kapelle asks something.
    pub fn serve(self, act: impl Fn(Request) + Send + 'static) {
        let Some(server) = self.0 else { return };
        let spawned = std::thread::Builder::new().name("kapelle-instance".into()).spawn(move || server.serve(&act));
        if let Err(err) = spawned {
            log::warn!("couldn't listen for another Kapelle: {err}");
        }
    }
}

/// The activation token this process was started with, if it is one that can be sent.
pub fn activation_token() -> Option<String> {
    std::env::var("XDG_ACTIVATION_TOKEN").ok().filter(|token| !token.is_empty() && !token.contains(char::is_whitespace))
}

fn parse_request(line: &str) -> Option<Request> {
    // A token goes into the environment, which can't hold a NUL (setting it
    // would panic); real ones are printable ASCII.
    let token = |t: &&str| t.bytes().all(|b| b.is_ascii_graphic());
    let mut words = line.split_whitespace();
    match words.next()? {
        "show" => Some(Request::Show { activation_token: words.next().filter(token).map(str::to_owned) }),
        "add-project" => {
            let fields: serde_json::Value = serde_json::from_str(line.trim_start().strip_prefix("add-project")?).ok()?;
            // No path or name has a NUL in it.
            let text = |key: &str| fields.get(key)?.as_str().filter(|text| !text.is_empty() && !text.contains('\0')).map(str::to_owned);
            Some(Request::AddProject {
                machine: text("machine")?,
                path: text("path")?,
                // From 0.5.1 there is none; one that isn't an id is left out, as a token is.
                profile: fields.get("profile").and_then(|p| p.as_str()).and_then(|p| p.parse().ok()),
                activation_token: fields.get("token").and_then(|t| t.as_str()).filter(token).map(str::to_owned),
            })
        }
        _ => None,
    }
}

/// Reads one request from a connection and acts on it.
fn handle(stream: impl std::io::Read, act: &dyn Fn(Request)) {
    let mut line = String::new();
    // A request is one short line; don't let anything else grow. One cut
    // short is no request.
    if BufReader::new(stream.take(LINE_MAX as u64)).read_line(&mut line).is_ok()
        && line.ends_with('\n')
        && let Some(request) = parse_request(&line)
    {
        act(request);
    }
}

fn send_request(mut stream: impl Write, request: &Request) -> std::io::Result<()> {
    stream.write_all(request.line().as_bytes())?;
    stream.flush()
}

mod imp {
    use std::io;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};

    use super::{Claim, Listener, Request};

    pub struct Server(UnixListener);

    impl Server {
        pub fn serve(self, act: &dyn Fn(Request)) {
            for stream in self.0.incoming() {
                match stream {
                    Ok(stream) => {
                        // One that connects and says nothing mustn't hold up the next.
                        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                        super::handle(stream, act)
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

    pub fn claim(name: &str, request: &Request) -> io::Result<Claim> {
        let base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        claim_in(&base, name, request)
    }

    pub fn claim_in(base: &Path, name: &str, request: &Request) -> io::Result<Claim> {
        let path = socket_path(base, name)?;
        match UnixStream::connect(&path) {
            Ok(stream) => {
                super::send_request(stream, request)?;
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
        assert_eq!(parse_request("show\n"), Some(Request::Show { activation_token: None }));
        assert_eq!(parse_request("show abc-123\n"), Some(Request::Show { activation_token: Some("abc-123".into()) }));
        assert!(parse_request("quit\n").is_none());
        // Not a token anything real sends; it would panic going into the environment.
        assert_eq!(parse_request("show a\0b\n"), Some(Request::Show { activation_token: None }));
    }

    #[test]
    fn add_project_requests_carry_any_path() {
        for path in ["/home/me/my project", "/a\tb/ c ", "~/naïve/\"quoted\"\\back", "/two\nlines", "/{\"machine\": \"x\"}"] {
            for activation_token in [None, Some("abc-123".to_owned())] {
                let request = Request::AddProject { machine: "My PC".into(), path: path.into(), profile: None, activation_token };
                let line = request.line();
                assert_eq!(line.find('\n'), Some(line.len() - 1), "{line:?}");
                assert_eq!(parse_request(&line), Some(request));
            }
        }
    }

    #[test]
    fn add_project_requests_carry_a_profile() {
        let profile = Id::new();
        for profile in [None, Some(profile)] {
            let request = Request::AddProject { machine: "PC".into(), path: "/x".into(), profile, activation_token: Some("abc".into()) };
            let line = request.line();
            assert_eq!(line.contains("\"profile\""), profile.is_some(), "{line}");
            assert_eq!(parse_request(&line), Some(request));
        }
        // A line from 0.5.1 has no such field.
        let old = "add-project {\"machine\": \"PC\", \"path\": \"/x\", \"token\": \"abc\"}\n";
        assert_eq!(parse_request(old), Some(Request::AddProject { machine: "PC".into(), path: "/x".into(), profile: None, activation_token: Some("abc".into()) }));
    }

    #[test]
    fn malformed_or_long_lines_are_ignored() {
        let malformed = [
            "add-project\n",
            "add-project \n",
            "add-project not json\n",
            "add-project {}\n",
            "add-project [\"PC\", \"/x\"]\n",
            "add-project {\"machine\": \"PC\"}\n",
            "add-project {\"path\": \"/x\"}\n",
            "add-project {\"machine\": \"\", \"path\": \"/x\"}\n",
            "add-project {\"machine\": \"PC\", \"path\": \"\"}\n",
            "add-project {\"machine\": \"PC\", \"path\": 7}\n",
            "add-project {\"machine\": \"PC\", \"path\": \"/x\\u0000y\"}\n",
            "add-project {\"machine\": \"PC\", \"path\": \"/x\"\n",
            "add-projects {\"machine\": \"PC\", \"path\": \"/x\"}\n",
        ];
        for line in malformed {
            assert_eq!(parse_request(line), None, "{line:?}");
        }
        // A token that isn't one is left out; the request stands.
        let request = parse_request("add-project {\"machine\": \"PC\", \"path\": \"/x\", \"token\": \"a b\"}\n");
        assert_eq!(request, Some(Request::AddProject { machine: "PC".into(), path: "/x".into(), profile: None, activation_token: None }));
        // Over the limit: not read whole, so not acted on.
        let long = Request::AddProject { machine: "PC".into(), path: format!("/{}", "x".repeat(LINE_MAX)), profile: None, activation_token: None };
        assert!(!long.fits());
        handle(long.line().as_bytes(), &|request| panic!("acted on a line over the limit: {request:?}"));
        let short = Request::AddProject { machine: "PC".into(), path: "/home/me/proj".into(), profile: None, activation_token: None };
        assert!(short.fits());
        let (sent, got) = std::sync::mpsc::channel();
        handle(short.line().as_bytes(), &|request| sent.send(request).unwrap());
        assert_eq!(got.try_recv().ok(), Some(short));
    }

    #[test]
    fn a_second_claim_asks_the_first_to_show() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let Claim::First(listener) = imp::claim_in(dir, "test", &Request::show()).unwrap() else { panic!("nobody had it") };
        let (sent, shown) = std::sync::mpsc::channel();
        listener.serve(move |request| sent.send(request).unwrap());
        assert!(matches!(imp::claim_in(dir, "test", &Request::show()).unwrap(), Claim::Running));
        let request = shown.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        let token = std::env::var("XDG_ACTIVATION_TOKEN").ok().filter(|t| !t.is_empty());
        assert_eq!(request, Request::Show { activation_token: token });
    }

    #[test]
    fn a_second_claim_hands_over_a_project_to_add() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let Claim::First(listener) = imp::claim_in(dir, "test", &Request::show()).unwrap() else { panic!("nobody had it") };
        let (sent, got) = std::sync::mpsc::channel();
        listener.serve(move |request| sent.send(request).unwrap());
        let request = Request::AddProject { machine: "PC".into(), path: "/home/me/my proj".into(), profile: None, activation_token: None };
        assert!(matches!(imp::claim_in(dir, "test", &request).unwrap(), Claim::Running));
        assert_eq!(got.recv_timeout(std::time::Duration::from_secs(5)).unwrap(), request);
    }
}
