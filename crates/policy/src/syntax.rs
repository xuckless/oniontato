//! Text settings that must read as something: versions, address ranges, colours, pictures.

use std::net::IpAddr;

use crate::keys;

/// A setting, how to tell a good value, and what is wrong with any other.
type Rule = (&'static str, fn(&str) -> bool, &'static str);

/// What a text setting must read as, and what to say if it doesn't. Empty is always fine: the setting is off.
pub(crate) const RULES: [Rule; 6] = [
    (
        keys::SECURITY_MIN_CLIENT_VERSION,
        |text| version(text).is_some(),
        "must look like 1.2.0",
    ),
    (keys::SECURITY_ALLOWED_IPS, ranges_read, RANGES),
    (keys::SECURITY_BLOCKED_IPS, ranges_read, RANGES),
    (
        keys::ORG_ACCENT_COLOUR,
        |text| {
            text.strip_prefix('#').is_some_and(|digits| {
                digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit())
            })
        },
        "must look like #7A4E9C",
    ),
    (keys::ORG_ICON, picture, PICTURE),
    (keys::ORG_BANNER, picture, PICTURE),
];
const RANGES: &str =
    "must hold addresses like 203.0.113.7 or ranges like 203.0.113.0/24, separated by commas";
const PICTURE: &str = "is set by sending the picture itself";

fn picture(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn ranges_read(text: &str) -> bool {
    items(text).all(|item| IpRange::parse(item).is_some())
}

/// The entries of a comma separated text, trimmed, without empty ones.
pub(crate) fn items(text: &str) -> impl Iterator<Item = &str> {
    text.split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
}

/// "1.2.0" or "1.2", for comparing. None: not a version.
pub fn version(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.split('.');
    let mut read = [0; 3];
    for (at, part) in read.iter_mut().enumerate() {
        match parts.next() {
            Some(part_text) => *part = part_text.parse().ok()?,
            None if at >= 2 => {}
            None => return None,
        }
    }
    parts.next().is_none().then_some(read)
}

/// "203.0.113.0/24", "2001:db8::/32", or one address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IpRange {
    first: IpAddr,
    bits: u8,
}

impl IpRange {
    pub fn parse(text: &str) -> Option<Self> {
        let (address, bits) = match text.split_once('/') {
            Some((address, bits)) => (address, Some(bits.parse::<u8>().ok()?)),
            None => (text, None),
        };
        let first: IpAddr = address.parse().ok()?;
        let width = if first.is_ipv4() { 32 } else { 128 };
        let bits = bits.unwrap_or(width);
        (bits <= width).then_some(Self { first, bits })
    }

    pub fn contains(&self, address: IpAddr) -> bool {
        // An IPv4 visitor on an IPv6 socket is still an IPv4 visitor.
        let (first, address, width) = match (self.first, address.to_canonical()) {
            (IpAddr::V4(a), IpAddr::V4(b)) => (a.to_bits().into(), b.to_bits().into(), 32),
            (IpAddr::V6(a), IpAddr::V6(b)) => (a.to_bits(), b.to_bits(), 128),
            _ => return false,
        };
        let differs: u128 = first ^ address;
        differs
            .checked_shr(width - u32::from(self.bits))
            .unwrap_or(0)
            == 0
    }
}
