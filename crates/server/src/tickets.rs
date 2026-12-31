//! Transfer tickets: what a device shows over HTTP instead of its session token, which never leaves the socket. Each
//! is for one file and one direction, dies soon unless used, and is only as good as the session it was made in.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use oniontato_policy::MINUTE_MS;
use oniontato_protocol::TransferDirection;
use sha2::{Digest, Sha256};

use crate::Error;
use crate::app::random;

/// How long an unused ticket lives. Every use starts it over.
pub const LIFE_MS: i64 = 2 * MINUTE_MS;
/// The most tickets of one session at once. One more closes the one used longest ago.
pub const MOST_PER_SESSION: usize = 64;

struct Ticket {
    /// The hash of the session's token.
    session: [u8; 32],
    file: [u8; 16],
    direction: TransferDirection,
    expires_at: i64,
}

/// The open tickets, by the hash of each. They don't survive a restart: a client asks again.
#[derive(Default)]
pub(crate) struct Tickets(Mutex<HashMap<[u8; 32], Ticket>>);

impl Tickets {
    fn open_ones(&self) -> std::sync::MutexGuard<'_, HashMap<[u8; 32], Ticket>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn open(
        &self,
        session: [u8; 32],
        file: [u8; 16],
        direction: TransferDirection,
        now: i64,
    ) -> Result<Vec<u8>, Error> {
        let secret = random::<32>()?;
        let mut open = self.open_ones();
        open.retain(|_, ticket| ticket.expires_at > now);
        let of_session = || open.iter().filter(|(_, ticket)| ticket.session == session);
        if of_session().count() >= MOST_PER_SESSION
            && let Some(oldest) = of_session()
                .min_by_key(|(_, ticket)| ticket.expires_at)
                .map(|(hash, _)| *hash)
        {
            open.remove(&oldest);
        }
        let ticket = Ticket {
            session,
            file,
            direction,
            expires_at: now + LIFE_MS,
        };
        open.insert(Sha256::digest(secret).into(), ticket);
        Ok(secret.to_vec())
    }

    /// The session a ticket was made in, if it is for this file and direction and still lives.
    pub(crate) fn admit(
        &self,
        secret: &[u8; 32],
        file: [u8; 16],
        direction: TransferDirection,
        now: i64,
    ) -> Option<[u8; 32]> {
        let hash: [u8; 32] = Sha256::digest(secret).into();
        let mut open = self.open_ones();
        let ticket = open.get_mut(&hash).filter(|ticket| {
            ticket.file == file && ticket.direction == direction && ticket.expires_at > now
        })?;
        ticket.expires_at = now + LIFE_MS;
        Some(ticket.session)
    }
}
