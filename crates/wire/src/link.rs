//! Pairing links: what a host shows, and a client is given, to pair by.

use crate::Key;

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
        // What opens a link may put the slash in.
        let query = text.strip_prefix("kapelle://pair").and_then(|rest| rest.trim_start_matches('/').strip_prefix('?')).ok_or("a pairing link starts with kapelle://pair?")?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Identity;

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
        assert_eq!(PairingLink::parse(&url.replace("pair?", "pair/?")).unwrap(), link);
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
}
