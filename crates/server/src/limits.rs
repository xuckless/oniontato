//! Rate limits: fixed windows counted in memory, keyed by a limit's name and an address or account id.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};

use crate::Error;

#[derive(Clone, Copy, Debug)]
pub struct Rate {
    pub limit: u32,
    pub window_ms: i64,
}

pub const fn per_minute(limit: u32) -> Rate {
    Rate {
        limit,
        window_ms: 60_000,
    }
}

pub const fn per_hour(limit: u32) -> Rate {
    Rate {
        limit,
        window_ms: 3_600_000,
    }
}

/// The server's own limits. Org settings (messages per minute, failed sign-ins) are checked against the org's policy.
#[derive(Clone, Copy, Debug)]
pub struct Rates {
    /// Per address.
    pub hello: Rate,
    pub register: Rate,
    pub link_open: Rate,
    /// Per account: every signed-in request.
    pub requests: Rate,
    /// Per account.
    pub invites: Rate,
    pub search: Rate,
    pub key_claims: Rate,
    pub uploads: Rate,
    pub profile: Rate,
    /// Open sockets from one address.
    pub connections_per_address: u32,
}

impl Default for Rates {
    fn default() -> Self {
        Self {
            hello: per_minute(120),
            register: per_hour(10),
            link_open: per_hour(30),
            requests: per_minute(1200),
            invites: per_hour(60),
            search: per_minute(60),
            key_claims: per_minute(120),
            uploads: per_hour(120),
            profile: per_hour(60),
            connections_per_address: 64,
        }
    }
}

/// Above this many counters the finished windows are dropped.
const SWEEP_AT: usize = 4096;

struct Window {
    ends: i64,
    used: u32,
}

#[derive(Default)]
struct State {
    windows: HashMap<(&'static str, Vec<u8>), Window>,
    connections: HashMap<IpAddr, u32>,
}

#[derive(Default)]
pub struct Limits {
    pub rates: Rates,
    state: Arc<Mutex<State>>,
}

impl Limits {
    pub fn new(rates: Rates) -> Self {
        Self {
            rates,
            state: Arc::default(),
        }
    }

    /// Counts one use, or refuses when the window is full.
    pub fn check(&self, name: &'static str, key: &[u8], rate: Rate, now: i64) -> Result<(), Error> {
        self.take(name, key, rate, now, 1)
    }

    /// Refuses when the window is full, counting nothing: for limits on failures, with [`Limits::record`].
    pub fn peek(&self, name: &'static str, key: &[u8], rate: Rate, now: i64) -> Result<(), Error> {
        self.take(name, key, rate, now, 0)
    }

    pub fn record(&self, name: &'static str, key: &[u8], rate: Rate, now: i64) {
        // A full window refuses the next `peek`; nothing to report here.
        let _ = self.take(name, key, rate, now, 1);
    }

    fn take(
        &self,
        name: &'static str,
        key: &[u8],
        rate: Rate,
        now: i64,
        cost: u32,
    ) -> Result<(), Error> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.windows.len() >= SWEEP_AT {
            state.windows.retain(|_, window| window.ends > now);
        }
        let window = state.windows.entry((name, key.to_vec())).or_insert(Window {
            ends: now + rate.window_ms,
            used: 0,
        });
        if window.ends <= now {
            *window = Window {
                ends: now + rate.window_ms,
                used: 0,
            };
        }
        if window.used >= rate.limit {
            return Err(Error::rate_limited(window.ends - now));
        }
        window.used += cost;
        Ok(())
    }

    /// A slot for one socket from `address`, freed when dropped.
    pub fn connect(&self, address: IpAddr) -> Result<ConnectionSlot, Error> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let open = state.connections.entry(address).or_insert(0);
        if *open >= self.rates.connections_per_address {
            return Err(Error::rate_limited(60_000));
        }
        *open += 1;
        Ok(ConnectionSlot {
            state: Arc::clone(&self.state),
            address,
        })
    }
}

pub struct ConnectionSlot {
    state: Arc<Mutex<State>>,
    address: IpAddr,
}

impl Drop for ConnectionSlot {
    fn drop(&mut self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(open) = state.connections.get_mut(&self.address) {
            *open -= 1;
            if *open == 0 {
                state.connections.remove(&self.address);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_fills_and_opens_again() {
        let limits = Limits::default();
        let rate = per_minute(2);
        assert!(limits.check("x", b"a", rate, 0).is_ok());
        assert!(limits.check("x", b"a", rate, 1).is_ok());
        assert!(limits.check("x", b"a", rate, 2).is_err());
        assert!(limits.check("x", b"b", rate, 2).is_ok());
        assert!(limits.check("x", b"a", rate, 60_000).is_ok());
    }

    #[test]
    fn peek_counts_nothing() {
        let limits = Limits::default();
        let rate = per_hour(1);
        assert!(limits.peek("x", b"a", rate, 0).is_ok());
        assert!(limits.peek("x", b"a", rate, 0).is_ok());
        limits.record("x", b"a", rate, 0);
        assert!(limits.peek("x", b"a", rate, 0).is_err());
    }

    #[test]
    fn connections_are_freed() {
        let limits = Limits::new(Rates {
            connections_per_address: 1,
            ..Rates::default()
        });
        let address = IpAddr::from([127, 0, 0, 1]);
        let first = limits.connect(address);
        assert!(first.is_ok());
        assert!(limits.connect(address).is_err());
        drop(first);
        assert!(limits.connect(address).is_ok());
    }
}
