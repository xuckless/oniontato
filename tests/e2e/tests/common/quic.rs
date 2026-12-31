//! What a QUIC handshake shows on the wire and in what it offers: tests of the connection, not of what runs over it.

use std::net::SocketAddr;
use std::sync::Arc;

use rustls::ClientConfig;
use rustls::crypto::aws_lc_rs;
use rustls::quic::{Keys, Version};
use rustls::{RootCertStore, Side};

/// X25519MLKEM768, in the registry of TLS's key exchange groups.
pub const HYBRID: u16 = 0x11ec;

/// A variable-length integer of QUIC, read from the front of `bytes`.
fn number(bytes: &mut &[u8]) -> Option<usize> {
    let first = *bytes.first()?;
    let length = 1 << (first >> 6);
    let (number, rest) = bytes.split_at_checked(length)?;
    *bytes = rest;
    Some(
        number[1..]
            .iter()
            .fold(usize::from(first & 0x3f), |all, byte| {
                all << 8 | usize::from(*byte)
            }),
    )
}

/// The key exchange group the server chose, out of its first datagrams. `first_id` is the connection id the client
/// sent its first packet to: the keys of these packets are made from it, and from nothing secret.
pub fn chosen_group(first_id: &[u8], from_server: &[Vec<u8>]) -> Option<u16> {
    let suite = aws_lc_rs::cipher_suite::TLS13_AES_128_GCM_SHA256.tls13()?;
    let keys = Keys::initial(Version::V1, suite, suite.quic?, first_id, Side::Client).remote;
    // The CRYPTO stream of the initial packets: the ServerHello.
    let mut hello = vec![0; 4096];
    let mut end = 0;
    for datagram in from_server {
        // A long header of an initial packet.
        if datagram.first()? & 0xb0 != 0x80 {
            continue;
        }
        let mut packet = datagram.clone();
        let mut at = 5;
        for _ in 0..2 {
            at += 1 + usize::from(*packet.get(at)?);
        }
        let mut rest = &packet[at..];
        let token = number(&mut rest)?;
        rest = rest.get(token..)?;
        let length = number(&mut rest)?;
        let pn_at = packet.len() - rest.len();
        packet.truncate(pn_at.checked_add(length)?);
        let (header, tail) = packet.split_at_mut(pn_at);
        let (pn, payload) = tail.split_at_mut_checked(4)?;
        let sample = payload.get(..16)?;
        keys.header
            .decrypt_in_place(sample, &mut header[0], pn)
            .ok()?;
        let used = usize::from(header[0] & 3) + 1;
        let number_of = pn[..used]
            .iter()
            .fold(0, |all, byte| all << 8 | u64::from(*byte));
        let header = [&*header, &pn[..used]].concat();
        let mut sealed = [&pn[used..], payload].concat();
        let mut frames = keys
            .packet
            .decrypt_in_place(number_of, &header, &mut sealed)
            .ok()?;
        while let Some(kind) = frames.first().copied() {
            frames = &frames[1..];
            match kind {
                // PADDING and PING.
                0 | 1 => {}
                // ACK: largest, delay, ranges, first range, then pairs.
                2 => {
                    number(&mut frames)?;
                    number(&mut frames)?;
                    let ranges = number(&mut frames)?;
                    for _ in 0..1 + 2 * ranges {
                        number(&mut frames)?;
                    }
                }
                // CRYPTO
                6 => {
                    let offset = number(&mut frames)?;
                    let length = number(&mut frames)?;
                    let (data, after) = frames.split_at_checked(length)?;
                    hello
                        .get_mut(offset..offset + length)?
                        .copy_from_slice(data);
                    end = end.max(offset + length);
                    frames = after;
                }
                _ => return None,
            }
        }
    }
    group_of(&hello[..end])
}

/// The group of a ServerHello handshake message, once there is enough of it.
fn group_of(hello: &[u8]) -> Option<u16> {
    let two = |at: usize| Some(u16::from_be_bytes(hello.get(at..at + 2)?.try_into().ok()?));
    if *hello.first()? != 2 {
        return None;
    }
    // Type, length, version, random, session id, suite and compression.
    let mut at = 39 + usize::from(*hello.get(38)?) + 3;
    let end = at + 2 + usize::from(two(at)?);
    at += 2;
    while at < end {
        // key_share
        if two(at)? == 0x33 {
            return two(at + 4);
        }
        at += 4 + usize::from(two(at + 2)?);
    }
    None
}

/// Whether the server at `address` would take data before a handshake is done, asked as a client that would send it:
/// one connection to be given what it takes, then a second.
pub async fn offers_early_data(
    address: SocketAddr,
    name: &str,
    roots: RootCertStore,
    alpn: &[u8],
) -> bool {
    let mut tls = ClientConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.alpn_protocols = vec![alpn.to_vec()];
    tls.enable_early_data = true;
    let tls = quinn::crypto::rustls::QuicClientConfig::try_from(tls).unwrap();
    let endpoint = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
    let config = quinn::ClientConfig::new(Arc::new(tls));
    let dial = || {
        endpoint
            .connect_with(config.clone(), address, name)
            .unwrap()
    };
    let first = dial().await.expect("the server is there");
    // A ticket comes after the handshake: the answer to a stream of our own comes after it in turn.
    let (mut send, mut recv) = first.open_bi().await.unwrap();
    send.write_all(&[0]).await.unwrap();
    send.finish().unwrap();
    let _ = tokio::time::timeout(std::time::Duration::from_millis(200), recv.read(&mut [0])).await;
    first.close(0_u8.into(), b"");
    match dial().into_0rtt() {
        Ok(_) => true,
        Err(connecting) => {
            connecting.await.expect("the server is there");
            false
        }
    }
}
