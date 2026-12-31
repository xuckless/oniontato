//! Which origins a server may be reached at. Both ends hold every address to this: HTTPS anywhere, plain HTTP only
//! where nobody can be on the way, which is this computer and a tailnet (encrypted by itself).

use std::net::IpAddr;

/// How far an origin reaches, the nearest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Span {
    /// This computer only.
    Loopback,
    /// Whoever is on the same tailnet: plain HTTP to a tailnet address.
    Tailnet,
    Anywhere,
}

const UNREADABLE: &str =
    "Write an address like https://chat.example.com: scheme, host and port, with nothing after.";
const PLAIN: &str = "Plain http:// is only for this computer and a tailnet. Use https://.";

/// An address Tailscale gives: 100.64.0.0/10 or fd7a:115c:a1e0::/48.
pub fn on_tailnet(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(v4) => v4.octets()[0] == 100 && v4.octets()[1] & 0xc0 == 64,
        IpAddr::V6(v6) => v6.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}

/// `origin` is a scheme, a host and perhaps a port: no user, path or query.
pub fn span(origin: &str) -> Result<Span, &'static str> {
    let (scheme, rest) = origin.split_once("://").ok_or(UNREADABLE)?;
    let (host, port) = match rest.strip_prefix('[') {
        Some(rest) => {
            let (host, after) = rest.split_once(']').ok_or(UNREADABLE)?;
            host.parse::<std::net::Ipv6Addr>().map_err(|_| UNREADABLE)?;
            let port = match after {
                "" => None,
                after => Some(after.strip_prefix(':').ok_or(UNREADABLE)?),
            };
            (host, port)
        }
        None => {
            let (host, port) = match rest.split_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (rest, None),
            };
            let named = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_');
            if host.is_empty() || !host.chars().all(named) {
                return Err(UNREADABLE);
            }
            (host, port)
        }
    };
    if port.is_some_and(|port| !port.parse::<u16>().is_ok_and(|port| port > 0)) {
        return Err(UNREADABLE);
    }
    let host = host.to_ascii_lowercase();
    let address = host.parse::<IpAddr>().ok();
    let here = host == "localhost" || address.is_some_and(|a| a.to_canonical().is_loopback());
    let tailnet = host.ends_with(".ts.net") || address.is_some_and(on_tailnet);
    match scheme {
        "https" | "http" if here => Ok(Span::Loopback),
        "https" => Ok(Span::Anywhere),
        "http" if tailnet => Ok(Span::Tailnet),
        "http" => Err(PLAIN),
        _ => Err(UNREADABLE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_http_is_only_for_this_computer_and_a_tailnet() {
        use Span::{Anywhere, Loopback, Tailnet};
        for (origin, expected) in [
            ("https://chat.example.com", Ok(Anywhere)),
            ("https://chat.example.com:8443", Ok(Anywhere)),
            ("https://box.tail1234.ts.net", Ok(Anywhere)),
            ("https://[2001:db8::7]:8443", Ok(Anywhere)),
            ("https://192.168.1.2", Ok(Anywhere)),
            ("http://localhost:8443", Ok(Loopback)),
            ("http://127.0.0.1", Ok(Loopback)),
            ("http://127.9.9.9:1", Ok(Loopback)),
            ("http://[::1]:8443", Ok(Loopback)),
            ("https://localhost", Ok(Loopback)),
            ("http://100.64.0.1:8443", Ok(Tailnet)),
            ("http://100.127.255.254", Ok(Tailnet)),
            ("http://[fd7a:115c:a1e0::5]:8443", Ok(Tailnet)),
            ("http://box.tail1234.TS.net:8443", Ok(Tailnet)),
            ("http://100.63.255.255", Err(PLAIN)),
            ("http://100.128.0.0", Err(PLAIN)),
            ("http://192.168.1.2:8443", Err(PLAIN)),
            ("http://[fd7a:115c:a1e1::5]", Err(PLAIN)),
            ("http://chat.example.com", Err(PLAIN)),
            ("http://localhost.example.com", Err(PLAIN)),
            ("http://ts.net.example.com", Err(PLAIN)),
            ("http://evilts.net", Err(PLAIN)),
            ("chat.example.com", Err(UNREADABLE)),
            ("ws://localhost", Err(UNREADABLE)),
            ("https://", Err(UNREADABLE)),
            ("https://chat.example.com/", Err(UNREADABLE)),
            ("https://chat.example.com/path", Err(UNREADABLE)),
            ("https://chat.example.com?x", Err(UNREADABLE)),
            ("https://chat.example.com:0", Err(UNREADABLE)),
            ("https://chat.example.com:70000", Err(UNREADABLE)),
            ("https://two words", Err(UNREADABLE)),
            ("http://localhost@evil.example.com", Err(UNREADABLE)),
            ("http://localhost:80@evil.example.com", Err(UNREADABLE)),
            ("http://[::1].example.com", Err(UNREADABLE)),
            ("http://[localhost]", Err(UNREADABLE)),
        ] {
            assert_eq!(span(origin), expected, "{origin}");
        }
    }
}
