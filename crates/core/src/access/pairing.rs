//! Pairing: the host makes a one-time secret and shows it in a link with its key and addresses;
//! the client connects, checks the host's key against the link's, and sends the secret.

use std::time::Duration;

use tokio::time::Instant;

use super::{Key, hex, random_bytes};

/// How long a pairing secret is good for.
pub const SECRET_LIFE: Duration = Duration::from_secs(10 * 60);

/// What a pairing link says.
#[derive(Clone, Debug, PartialEq)]
pub struct PairingLink {
    pub host: Key,
    /// The one-time secret, in hex.
    pub secret: String,
    /// What the host calls itself.
    pub name: String,
    /// Addresses to connect to directly, `host:port`.
    pub direct: Vec<String>,
    /// The relay the host is reachable through, `host:port`.
    pub relay: Option<String>,
}

impl PairingLink {
    pub fn to_url(&self) -> String {
        let mut url = format!("kapelle://pair?v=1&k={}&s={}&n={}", self.host, self.secret, encode(&self.name));
        if !self.direct.is_empty() {
            url.push_str(&format!("&d={}", encode(&self.direct.join(","))));
        }
        if let Some(relay) = &self.relay {
            url.push_str(&format!("&r={}", encode(relay)));
        }
        url
    }

    pub fn parse(text: &str) -> Result<PairingLink, String> {
        let text = text.trim();
        let query = text.strip_prefix("kapelle://pair?").ok_or("a pairing link starts with kapelle://pair?")?;
        let mut link = PairingLink { host: Key([0; 32]), secret: String::new(), name: String::new(), direct: Vec::new(), relay: None };
        let mut has_key = false;
        for pair in query.split('&') {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            let value = decode(value).ok_or_else(|| format!("the link's `{name}` isn't written right"))?;
            match name {
                "v" if value != "1" => return Err("the link is from a newer Kapelle; update this one".into()),
                "k" => {
                    link.host = value.parse()?;
                    has_key = true;
                }
                "s" => link.secret = value,
                "n" => link.name = value,
                "d" => link.direct = value.split(',').filter(|a| !a.is_empty()).map(str::to_string).collect(),
                "r" if !value.is_empty() => link.relay = Some(value),
                _ => {}
            }
        }
        if !has_key || link.secret.is_empty() {
            return Err("the link has no key or no secret; copy all of it".into());
        }
        if link.direct.is_empty() && link.relay.is_none() {
            return Err("the link names no address and no relay to reach the host by".into());
        }
        if link.name.is_empty() {
            link.name = format!("Kapelle {}", link.host.short());
        }
        Ok(link)
    }
}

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

fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b':' | b',' => (byte as char).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

fn decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'%' => {
                let digits = std::str::from_utf8(bytes.get(at + 1..at + 3)?).ok()?;
                out.push(u8::from_str_radix(digits, 16).ok()?);
                at += 3;
            }
            b'+' => {
                out.push(b' ');
                at += 1;
            }
            byte => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8(out).ok()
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
    use crate::access::Identity;

    #[test]
    fn a_link_goes_to_text_and_back() {
        let link = PairingLink {
            host: Identity::generate().key(),
            secret: "00ff".into(),
            name: "Mat's laptop & co".into(),
            direct: vec!["192.168.1.20:47100".into(), "[fd7a::1]:47100".into()],
            relay: Some("relay.example.org:47101".into()),
        };
        let url = link.to_url();
        assert!(url.starts_with("kapelle://pair?v=1&k="));
        assert_eq!(PairingLink::parse(&url).unwrap(), link);
        assert_eq!(PairingLink::parse(&format!("  {url}\n")).unwrap(), link);
    }

    #[test]
    fn a_link_without_a_way_in_is_refused() {
        let key = Identity::generate().key();
        assert!(PairingLink::parse(&format!("kapelle://pair?v=1&k={key}&s=00")).is_err());
        assert!(PairingLink::parse(&format!("kapelle://pair?v=1&k={key}&d=1.2.3.4:5")).is_err());
        assert!(PairingLink::parse(&format!("kapelle://pair?v=2&k={key}&s=00&d=1.2.3.4:5")).is_err());
        assert!(PairingLink::parse("https://example.org").is_err());
        let named = PairingLink::parse(&format!("kapelle://pair?v=1&k={key}&s=00&d=1.2.3.4:5")).unwrap();
        assert!(named.name.starts_with("Kapelle "));
    }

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
