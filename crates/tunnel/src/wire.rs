//! The registration exchange that opens a tunnel, shared by both ends.
//!
//! 1. The home server connects to the relay with TLS, server name = the relay's domain, ALPN [`ALPN`].
//! 2. It sends a [`TunnelRegister`]: a signature, by its server key, over a value exported from that very TLS
//!    session, so it can't be replayed on another connection or to another relay.
//! 3. The relay sends a [`TunnelAnswer`].
//! 4. Both sides speak yamux over the same TLS connection. The home server opens one control stream and pings on it.
//!    The relay opens one stream for each public connection: a length byte, the visitor's address as text, then the
//!    visitor's bytes, unread and unchanged.
//!
//! Both messages are a big-endian `u16` length followed by protobuf (`proto/oniontato/v2/tunnel.proto`).

use std::io;
use std::net::SocketAddr;

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use oniontato_protocol::prost::Message;
pub use oniontato_protocol::{
    TunnelAnswer, TunnelRefusal as Refusal, TunnelRegister, tunnel_answer::Result as Answered,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// ALPN protocol of a tunnel connection.
pub const ALPN: &[u8] = b"oniontato-tunnel/1";
/// Sent in [`TunnelRegister`].
pub const VERSION: u32 = 1;
/// TLS exporter label (RFC 5705) for the value the server key signs.
pub const EXPORTER_LABEL: &[u8] = b"EXPORTER-oniontato-tunnel";
/// Signature context.
pub const SIGNATURE_CONTEXT: &[u8] = b"oniontato-tunnel-v1";
/// The largest registration message.
const MAX_MESSAGE: usize = 4096;

/// Control stream: home to relay.
pub const PING: u8 = 1;
/// Control stream: relay to home.
pub const PONG: u8 = 2;
/// Control stream: relay to home, the name has been revoked.
pub const REVOKED: u8 = 3;

/// The home server's request for a name, signed for one TLS session.
pub fn register(key: &SigningKey, name: &str, exported: &[u8; 32]) -> TunnelRegister {
    let public = key.verifying_key().to_bytes();
    let signature = key.sign(&signed_bytes(exported, &public, name)).to_bytes();
    TunnelRegister {
        version: VERSION,
        name: name.to_owned(),
        key: public.to_vec().into(),
        signature: signature.to_vec().into(),
    }
}

/// The key that made this registration, if its holder signed it for the TLS session `exported` came from.
pub fn verify(register: &TunnelRegister, exported: &[u8; 32]) -> Option<[u8; 32]> {
    let public: [u8; 32] = register.key.as_ref().try_into().ok()?;
    let key = VerifyingKey::from_bytes(&public).ok()?;
    let signature = Signature::from_slice(&register.signature).ok()?;
    let signed = signed_bytes(exported, &public, &register.name);
    key.verify_strict(&signed, &signature).ok()?;
    Some(public)
}

fn signed_bytes(exported: &[u8; 32], key: &[u8; 32], name: &str) -> Vec<u8> {
    [SIGNATURE_CONTEXT, &[0], exported, key, name.as_bytes()].concat()
}

/// Why a relay refused, in plain words with a next step.
pub fn explain(refusal: Refusal) -> &'static str {
    match refusal {
        Refusal::Unspecified => {
            "the relay refused for a reason this server does not know; update it"
        }
        Refusal::Version => "the relay speaks another version; update this server",
        Refusal::BadSignature => "the relay could not verify the server key",
        Refusal::BadName => {
            "that name is not allowed there; a relay name is 2 to 32 lowercase letters, digits or hyphens, and not \
             one the relay keeps for itself. Make an org with another short name, or use your own domain"
        }
        Refusal::NameTaken => {
            "that name belongs to another server. Make an org with another short name and delete this one, or use \
             another relay or your own domain"
        }
        Refusal::Revoked => {
            "the relay's operator has revoked this name or server. Ask them why, or use another relay or your own \
             domain"
        }
        Refusal::Limit => "the relay's limit is reached; this server asks again later",
    }
}

pub async fn write_message<W>(writer: &mut W, message: &impl Message) -> io::Result<()>
where
    W: AsyncWrite + Unpin,
{
    let body = message.encode_to_vec();
    let length = u16::try_from(body.len()).map_err(|_| invalid("message too long"))?;
    writer
        .write_all(&[&length.to_be_bytes()[..], &body].concat())
        .await?;
    writer.flush().await
}

pub async fn read_message<T: Message + Default>(
    reader: &mut (impl AsyncRead + Unpin),
) -> io::Result<T> {
    let length = usize::from(reader.read_u16().await?);
    if length > MAX_MESSAGE {
        return Err(invalid("message too long"));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await?;
    T::decode(body.as_slice()).map_err(|_| invalid("not a message"))
}

/// The header of a relayed stream.
pub async fn write_peer<W: AsyncWrite + Unpin>(writer: &mut W, peer: SocketAddr) -> io::Result<()> {
    let text = peer.to_string();
    let length = u8::try_from(text.len()).map_err(|_| invalid("address too long"))?;
    writer
        .write_all(&[&[length][..], text.as_bytes()].concat())
        .await
}

pub async fn read_peer<R: AsyncRead + Unpin>(reader: &mut R) -> io::Result<SocketAddr> {
    let mut text = vec![0; usize::from(reader.read_u8().await?)];
    reader.read_exact(&mut text).await?;
    std::str::from_utf8(&text)
        .ok()
        .and_then(|t| t.parse().ok())
        .ok_or_else(|| invalid("bad address"))
}

fn invalid(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_is_bound_to_session_key_and_name() {
        let key = SigningKey::from_bytes(&[7; 32]);
        let good = register(&key, "potato", &[1; 32]);
        let public = key.verifying_key().to_bytes();
        let other = SigningKey::from_bytes(&[8; 32]).verifying_key().to_bytes();
        for (case, message, exported, expected) in [
            ("as sent", good.clone(), [1; 32], Some(public)),
            ("another session", good.clone(), [2; 32], None),
            (
                "another name",
                TunnelRegister {
                    name: "onion".into(),
                    ..good.clone()
                },
                [1; 32],
                None,
            ),
            (
                "another key",
                TunnelRegister {
                    key: other.to_vec().into(),
                    ..good.clone()
                },
                [1; 32],
                None,
            ),
            (
                "a short key",
                TunnelRegister {
                    key: vec![1; 31].into(),
                    ..good
                },
                [1; 32],
                None,
            ),
        ] {
            assert_eq!(verify(&message, &exported), expected, "{case}");
        }
    }

    #[tokio::test]
    async fn messages_and_headers_round_trip() -> io::Result<()> {
        let (mut a, mut b) = tokio::io::duplex(1024);
        let answer = TunnelAnswer {
            result: Some(Answered::Refusal(Refusal::NameTaken.into())),
        };
        write_message(&mut a, &answer).await?;
        assert_eq!(read_message::<TunnelAnswer>(&mut b).await?, answer);
        let peer: SocketAddr = "[2001:db8::1]:4433".parse().map_err(|_| invalid("test"))?;
        write_peer(&mut a, peer).await?;
        assert_eq!(read_peer(&mut b).await?, peer);
        Ok(())
    }

    #[tokio::test]
    async fn oversized_messages_are_refused() -> io::Result<()> {
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(&u16::MAX.to_be_bytes()).await?;
        assert!(read_message::<TunnelAnswer>(&mut b).await.is_err());
        Ok(())
    }
}
