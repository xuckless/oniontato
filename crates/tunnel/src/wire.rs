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

use oniontato_protocol::prost::Message;
pub use oniontato_protocol::{
    TunnelAnswer, TunnelRefusal as Refusal, TunnelRegister, tunnel_answer::Result as Answered,
};
use oniontato_protocol::{context, sign};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// ALPN protocol of a tunnel connection.
pub const ALPN: &[u8] = b"oniontato-tunnel/1";
/// Sent in [`TunnelRegister`].
pub const VERSION: u32 = 2;
/// TLS exporter label (RFC 5705) for the value the server key signs.
pub const EXPORTER_LABEL: &[u8] = b"EXPORTER-oniontato-tunnel";
/// The largest registration message.
const MAX_MESSAGE: usize = 8192;

/// Control stream: home to relay.
pub const PING: u8 = 1;
/// Control stream: relay to home.
pub const PONG: u8 = 2;
/// Control stream: relay to home, the name has been revoked.
pub const REVOKED: u8 = 3;

/// The home server's request for a name, signed for one TLS session. None: the key could not sign.
pub fn register(key: &sign::Keys, name: &str, exported: &[u8; 32]) -> Option<TunnelRegister> {
    let signature = key.sign(context::TUNNEL, &[exported, name.as_bytes()])?;
    Some(TunnelRegister {
        version: VERSION,
        name: name.to_owned(),
        key: key.public().to_vec().into(),
        signature: signature.into(),
    })
}

/// The id of the key that made this registration, if its holder signed it for the TLS session `exported` came from.
pub fn verify(register: &TunnelRegister, exported: &[u8; 32]) -> Option<[u8; 32]> {
    let parts: [&[u8]; 2] = [exported, register.name.as_bytes()];
    sign::verify(&register.key, context::TUNNEL, &parts, &register.signature)
        .then(|| sign::id(&register.key))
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
    fn a_registration_needs_both_signatures_for_its_session_key_and_name() {
        let [keys, other] = [7, 8].map(|seed| sign::Keys::from_seed(&[seed; sign::SEED]).unwrap());
        let exported = [1; 32];
        let good = register(&keys, "potato", &exported).unwrap();
        type Spoil = fn(&mut TunnelRegister);
        let rows: [(&str, Spoil); 6] = [
            ("another name", |r| r.name = "onion".into()),
            ("a short key", |r| r.key.truncate(31)),
            ("Ed25519 broken", |r| flip(&mut r.signature, 0)),
            ("ML-DSA broken", |r| {
                flip(&mut r.signature, sign::CLASSICAL_SIGNATURE)
            }),
            ("ML-DSA missing", |r| {
                r.signature.truncate(sign::CLASSICAL_SIGNATURE)
            }),
            ("no signature", |r| r.signature.clear()),
        ];
        for (case, spoil) in rows {
            let mut message = good.clone();
            spoil(&mut message);
            assert_eq!(verify(&message, &exported), None, "{case}");
        }
        assert_eq!(verify(&good, &exported), Some(keys.id()));
        assert_eq!(verify(&good, &[2; 32]), None, "another session");
        let mut posing = good;
        posing.key = other.public().to_vec().into();
        assert_eq!(verify(&posing, &exported), None, "another key");
    }

    fn flip(bytes: &mut oniontato_protocol::prost::bytes::Bytes, at: usize) {
        let mut changed = bytes.to_vec();
        changed[at] ^= 1;
        *bytes = changed.into();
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
