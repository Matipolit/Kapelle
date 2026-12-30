//! Pairing: the host makes a one-time secret and shows it in a link with its key and addresses;
//! the client connects, checks the host's key against the link's, and sends the secret.

use std::time::Duration;

use tokio::time::Instant;

pub use kapelle_wire::link::PairingLink;

use super::{Key, hex, random_bytes};

/// How long a pairing secret is good for.
pub const SECRET_LIFE: Duration = Duration::from_secs(10 * 60);

/// The pairing link of the host with `key`, named `name`, taking clients as `settings` say, for
/// the secret `secret`: its addresses are this computer's, on the port it listens on.
pub fn host_link(key: Key, name: &str, settings: &crate::config::RemoteAccessConfig, secret: &str) -> PairingLink {
    let direct = match settings.listen.as_deref().map(str::trim).and_then(|listen| listen.rsplit_once(':')) {
        None => Vec::new(),
        // Every address: this computer's own.
        Some((host, port)) if matches!(host, "" | "0.0.0.0" | "[::]" | "::") => port.parse().map(local_addresses).unwrap_or_default(),
        Some((host, port)) => vec![format!("{host}:{port}")],
    };
    PairingLink { host: key, secret: secret.to_string(), name: name.to_string(), direct, relay: settings.relay.clone() }
}

/// A pairing secret kept in a file (`kapelle --pair-device`), for a host with no window to show
/// one, running or not: `{"secret": hex, "until": unix seconds}`.
pub fn write_secret_file(path: &std::path::Path, secret: &str, until: i64) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(dir) = path.parent() {
        crate::config::ensure_private_dir(dir)?;
    }
    let _ = std::fs::remove_file(path);
    let mut file = std::fs::File::options().write(true).create_new(true).mode(0o600).open(path)?;
    file.write_all(serde_json::json!({ "secret": secret, "until": until }).to_string().as_bytes())
}

/// Whether `given` is the secret kept at `path` and still good at `now` (unix seconds); a secret
/// that matches is used up, and the file goes.
pub fn take_secret_file(path: &std::path::Path, given: &str, now: i64) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else { return false };
    let Ok(kept) = serde_json::from_str::<serde_json::Value>(&text) else { return false };
    let (Some(secret), Some(until)) = (kept["secret"].as_str(), kept["until"].as_i64()) else { return false };
    let matches = now < until && given.len() == secret.len() && given.bytes().zip(secret.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0;
    if matches || now >= until {
        let _ = std::fs::remove_file(path);
    }
    matches
}

/// A pairing secret in force.
#[derive(Clone, Debug)]
pub struct PairingSecret {
    pub hex: String,
    pub until: Instant,
}

impl PairingSecret {
    pub fn new(now: Instant) -> PairingSecret {
        PairingSecret { hex: hex(&random_bytes(16)), until: now + SECRET_LIFE }
    }

    /// Whether `given` is this secret, still in force at `now`. Compared in constant time.
    pub fn matches(&self, given: &str, now: Instant) -> bool {
        if now >= self.until || given.len() != self.hex.len() {
            return false;
        }
        given.bytes().zip(self.hex.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
    }
}

/// This computer's addresses other machines may reach it at: every address of an interface that
/// is up, but loopback ones, with `port`; IPv4 first.
pub fn local_addresses(port: u16) -> Vec<String> {
    let mut v4 = Vec::new();
    let mut v6 = Vec::new();
    // SAFETY: getifaddrs fills a list freed below; nothing in it is kept past that.
    unsafe {
        let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut list) != 0 {
            return Vec::new();
        }
        let mut at = list;
        while !at.is_null() {
            let entry = &*at;
            at = entry.ifa_next;
            if entry.ifa_addr.is_null() || entry.ifa_flags & libc::IFF_UP as u32 == 0 || entry.ifa_flags & libc::IFF_LOOPBACK as u32 != 0 {
                continue;
            }
            // Containers' and virtual machines' bridges: nothing outside this computer reaches them.
            let name = std::ffi::CStr::from_ptr(entry.ifa_name).to_string_lossy();
            if ["docker", "br-", "veth", "virbr", "lxc", "podman", "cni", "vmnet", "vboxnet"].iter().any(|bridge| name.starts_with(bridge)) {
                continue;
            }
            match i32::from((*entry.ifa_addr).sa_family) {
                libc::AF_INET => {
                    let addr = &*(entry.ifa_addr as *const libc::sockaddr_in);
                    let ip = std::net::Ipv4Addr::from(u32::from_be(addr.sin_addr.s_addr));
                    v4.push(format!("{ip}:{port}"));
                }
                libc::AF_INET6 => {
                    let addr = &*(entry.ifa_addr as *const libc::sockaddr_in6);
                    let ip = std::net::Ipv6Addr::from(addr.sin6_addr.s6_addr);
                    // PairingLink-local ones need an interface to be reached by.
                    if ip.segments()[0] & 0xffc0 != 0xfe80 {
                        v6.push(format!("[{ip}]:{port}"));
                    }
                }
                _ => {}
            }
        }
        libc::freeifaddrs(list);
    }
    v4.dedup();
    v6.dedup();
    v4.extend(v6);
    v4
}

/// This computer's name.
pub fn host_name() -> String {
    let mut buffer = [0u8; 256];
    // SAFETY: the buffer is as long as said; gethostname writes a NUL-ended name into it.
    let ok = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) } == 0;
    let end = buffer.iter().position(|b| *b == 0).unwrap_or(0);
    let name = if ok { String::from_utf8_lossy(&buffer[..end]).into_owned() } else { String::new() };
    if name.is_empty() { "Kapelle".into() } else { name }
}

/// `text` as a QR code in a PNG: `data:image/png;base64,…`.
pub fn qr_png(text: &str) -> String {
    let Ok(code) = qrcode::QrCode::new(text.as_bytes()) else { return String::new() };
    let width = code.width();
    let colors = code.to_colors();
    let (scale, quiet) = (6u32, 4u32);
    let side = (width as u32 + 2 * quiet) * scale;
    let image = image::GrayImage::from_fn(side, side, |x, y| {
        let (mx, my) = ((x / scale) as i64 - quiet as i64, (y / scale) as i64 - quiet as i64);
        let dark = mx >= 0 && my >= 0 && (mx as usize) < width && (my as usize) < width && colors[my as usize * width + mx as usize] == qrcode::Color::Dark;
        image::Luma([if dark { 0 } else { 255 }])
    });
    let mut png = Vec::new();
    if image.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).is_err() {
        return String::new();
    }
    format!("data:image/png;base64,{}", crate::files::base64(&png))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_secret_is_taken_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("remote-access/pairing");
        write_secret_file(&path, "00ff", 100).unwrap();
        assert!(!take_secret_file(&path, "00fe", 50));
        assert!(take_secret_file(&path, "00ff", 50));
        assert!(!take_secret_file(&path, "00ff", 50));
        write_secret_file(&path, "00ff", 100).unwrap();
        assert!(!take_secret_file(&path, "00ff", 100));
        assert!(!path.exists());
    }

    #[test]
    fn a_secret_matches_while_in_force() {
        let now = Instant::now();
        let secret = PairingSecret::new(now);
        assert_eq!(secret.hex.len(), 32);
        assert!(secret.matches(&secret.hex.clone(), now));
        assert!(!secret.matches("00", now));
        assert!(!secret.matches(&secret.hex.clone(), now + SECRET_LIFE));
    }
}
