//! The registration exchange that opens a tunnel, shared by both ends.
//!
//! 1. The home server connects to the relay with TLS, server name = the relay's domain, ALPN [`ALPN`].
//! 2. It sends [`Register`]: a signature, by its server key, over a value exported from that very TLS session, so it
//!    can't be replayed on another connection or to another relay.
//! 3. The relay sends [`Answer`].
//! 4. Both sides speak yamux over the same TLS connection. The home server opens one control stream and pings on it.
//!    The relay opens one stream for each public connection: a length byte, the visitor's address as text, then the
//!    visitor's bytes, unread and unchanged.
//!
//! Both messages are a big-endian `u16` length followed by JSON.

use std::io;
use std::net::SocketAddr;

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// ALPN protocol of a tunnel connection.
pub const ALPN: &[u8] = b"oniontato-tunnel/1";
/// Sent in [`Register`].
pub const VERSION: u16 = 1;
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

/// The home server's request for a name.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Register {
    pub version: u16,
    pub name: String,
    /// The server's Ed25519 public key.
    pub key: [u8; 32],
    /// Over `SIGNATURE_CONTEXT || 0x00 || exported(32) || key(32) || name`.
    pub signature: Vec<u8>,
}

impl Register {
    pub fn new(key: &SigningKey, name: &str, exported: &[u8; 32]) -> Self {
        let public = key.verifying_key().to_bytes();
        let signature = key
            .sign(&signed_bytes(exported, &public, name))
            .to_bytes()
            .to_vec();
        Self {
            version: VERSION,
            name: name.to_owned(),
            key: public,
            signature,
        }
    }

    /// Whether the holder of `key` signed this for the TLS session `exported` came from.
    pub fn verify(&self, exported: &[u8; 32]) -> bool {
        let Ok(key) = VerifyingKey::from_bytes(&self.key) else {
            return false;
        };
        let Ok(signature) = Signature::from_slice(&self.signature) else {
            return false;
        };
        key.verify_strict(&signed_bytes(exported, &self.key, &self.name), &signature)
            .is_ok()
    }
}

fn signed_bytes(exported: &[u8; 32], key: &[u8; 32], name: &str) -> Vec<u8> {
    [SIGNATURE_CONTEXT, &[0], exported, key, name.as_bytes()].concat()
}

/// The relay's answer to [`Register`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Answer {
    /// The public host name, `<name>.<relay domain>`.
    Accepted {
        host: String,
    },
    Refused {
        reason: Refusal,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    Version,
    BadSignature,
    BadName,
    NameTaken,
    Revoked,
    Limit,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Version => "the relay speaks another version; update this server",
            Self::BadSignature => "the relay could not verify the server key",
            Self::BadName => {
                "that name is not allowed there; a relay name is 2 to 32 lowercase letters, digits or hyphens, and not \
                 one the relay keeps for itself. Make an org with another short name, or use your own domain"
            }
            Self::NameTaken => {
                "that name belongs to another server. Make an org with another short name and delete this one, or use \
                 another relay or your own domain"
            }
            Self::Revoked => {
                "the relay's operator has revoked this name or server. Ask them why, or use another relay or your own \
                 domain"
            }
            Self::Limit => "the relay's limit is reached; this server asks again later",
        })
    }
}

pub async fn write_message<W, T>(writer: &mut W, message: &T) -> io::Result<()>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let body = serde_json::to_vec(message)?;
    let length = u16::try_from(body.len()).map_err(|_| invalid("message too long"))?;
    writer
        .write_all(&[&length.to_be_bytes()[..], &body].concat())
        .await?;
    writer.flush().await
}

pub async fn read_message<R, T>(reader: &mut R) -> io::Result<T>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let length = usize::from(reader.read_u16().await?);
    if length > MAX_MESSAGE {
        return Err(invalid("message too long"));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await?;
    Ok(serde_json::from_slice(&body)?)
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
    fn signature_is_bound_to_session_and_name() {
        let key = SigningKey::from_bytes(&[7; 32]);
        let register = Register::new(&key, "potato", &[1; 32]);
        assert!(register.verify(&[1; 32]));
        assert!(!register.verify(&[2; 32]));
        let renamed = Register {
            name: "onion".into(),
            ..register
        };
        assert!(!renamed.verify(&[1; 32]));
    }

    #[tokio::test]
    async fn messages_and_headers_round_trip() -> io::Result<()> {
        let (mut a, mut b) = tokio::io::duplex(1024);
        let answer = Answer::Refused {
            reason: Refusal::NameTaken,
        };
        write_message(&mut a, &answer).await?;
        assert_eq!(read_message::<_, Answer>(&mut b).await?, answer);
        let peer: SocketAddr = "[2001:db8::1]:4433".parse().map_err(|_| invalid("test"))?;
        write_peer(&mut a, peer).await?;
        assert_eq!(read_peer(&mut b).await?, peer);
        Ok(())
    }

    #[tokio::test]
    async fn oversized_messages_are_refused() -> io::Result<()> {
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(&u16::MAX.to_be_bytes()).await?;
        assert!(read_message::<_, Answer>(&mut b).await.is_err());
        Ok(())
    }
}
