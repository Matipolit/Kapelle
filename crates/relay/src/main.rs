//! `kapelle-relay`: the relay for Kapelle's remote access, on a server both a host and its clients
//! can reach. It joins a client's connection to its host's and copies bytes between them, sealed
//! end to end; `kapelle_core::access::relay` has the protocol. No Qt, no data but its key.

use std::path::PathBuf;

use kapelle_core::access::{DEFAULT_RELAY_PORT, Identity, relay};

const USAGE: &str = "\
kapelle-relay - the relay for Kapelle's remote access

Usage: kapelle-relay [options]

Options:
  --listen <address>  Where to take connections (default: 0.0.0.0:47101)
  --key <file>        The relay's key pair, made there on the first start
                      (default: $XDG_DATA_HOME/kapelle/relay-key, or
                      ~/.local/share/kapelle/relay-key)
  --password-file <file>
                      Register only the hosts that know the password in
                      <file> (its first line): give the same one in each
                      host's Settings → Remote access. Without it, any host
                      may register
  -h, --help          Show this help

Runs until stopped (Ctrl+C, SIGTERM). Set RUST_LOG=debug for verbose logs.";

struct Args {
    listen: String,
    key: PathBuf,
    password_file: Option<PathBuf>,
}

fn parse(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut parsed = Args { listen: format!("0.0.0.0:{DEFAULT_RELAY_PORT}"), key: default_key(), password_file: None };
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        let mut value = |flag: &str| it.next().ok_or_else(|| format!("{flag} needs a value"));
        match arg.as_str() {
            "--listen" => parsed.listen = value(&arg)?,
            "--key" => parsed.key = value(&arg)?.into(),
            "--password-file" => parsed.password_file = Some(value(&arg)?.into()),
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(parsed)
}

/// The password in `file`: its first line, which must hold one.
fn read_password(file: &std::path::Path) -> Result<String, String> {
    let text = std::fs::read_to_string(file).map_err(|err| format!("couldn't read the password file {}: {err}", file.display()))?;
    let password = text.lines().next().unwrap_or("").trim().to_string();
    if password.is_empty() {
        return Err(format!("the password file {} is empty", file.display()));
    }
    Ok(password)
}

/// Where Kapelle's own data is: the same folder as the default data's.
fn default_key() -> PathBuf {
    let data = std::env::var_os("XDG_DATA_HOME").filter(|dir| !dir.is_empty()).map(PathBuf::from);
    let data = data.or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")));
    data.unwrap_or_else(|| PathBuf::from(".")).join("kapelle/relay-key")
}

fn main() {
    let args = match parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(err) => {
            eprintln!("error: {err}\n\n{USAGE}");
            std::process::exit(2);
        }
    };
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let identity = match Identity::load_or_make(&args.key) {
        Ok(identity) => identity,
        Err(err) => {
            eprintln!("error: couldn't read or make the relay's key at {}: {err}", args.key.display());
            std::process::exit(1);
        }
    };
    // A password file that can't be read stops the relay: it must not run open by mistake.
    let password = match args.password_file.as_deref().map(read_password) {
        None => None,
        Some(Ok(password)) => Some(password),
        Some(Err(err)) => {
            eprintln!("error: {err}");
            std::process::exit(1);
        }
    };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
    let ended = runtime.block_on(async {
        let listener = tokio::net::TcpListener::bind(&args.listen).await.map_err(|err| format!("couldn't listen on {}: {err}", args.listen))?;
        log::info!("relay: listening on {}, key {}; {}", args.listen, identity.key(), if password.is_some() { "only hosts with the password are registered" } else { "any host may register (no --password-file)" });
        let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).map_err(|err| err.to_string())?;
        tokio::select! {
            served = relay::serve(listener, identity, password) => served.map_err(|err| format!("the relay stopped: {err}")),
            _ = tokio::signal::ctrl_c() => Ok(()),
            _ = terminate.recv() => Ok(()),
        }
    });
    if let Err(err) = ended {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
    log::info!("relay: stopped");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Result<Args, String> {
        parse(words.iter().map(|word| word.to_string()))
    }

    #[test]
    fn options() {
        let given = args(&["--listen", "127.0.0.1:9", "--key", "/srv/key"]).unwrap();
        assert_eq!((given.listen.as_str(), given.key), ("127.0.0.1:9", PathBuf::from("/srv/key")));
        assert_eq!(args(&[]).unwrap().listen, "0.0.0.0:47101");
        assert!(args(&["--listen"]).is_err());
        assert!(args(&["--relay"]).is_err());
        assert_eq!(args(&["--password-file", "/etc/p"]).unwrap().password_file, Some(PathBuf::from("/etc/p")));
    }

    #[test]
    fn a_password_is_a_files_first_line() {
        let dir = std::env::temp_dir().join(format!("kapelle-relay-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("password");
        std::fs::write(&file, "  s3cret words \nnot this\n").unwrap();
        assert_eq!(read_password(&file).unwrap(), "s3cret words");
        std::fs::write(&file, "\n").unwrap();
        assert!(read_password(&file).is_err());
        assert!(read_password(&dir.join("missing")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
