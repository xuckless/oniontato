//! Which version two ends use: the highest both speak. Each says its oldest and newest, and the server signs both
//! ranges, so that nobody in between can leave one of them speaking an older one.

/// A range of protocol versions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Versions {
    pub min: u32,
    pub max: u32,
}

/// The side that has to be updated when two ranges share no version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Older {
    App,
    Server,
}

impl Older {
    /// What to tell the person at the app.
    pub fn advice(self) -> &'static str {
        match self {
            Self::App => "This app is older than the org's server. Update the app.",
            Self::Server => {
                "The org's server is older than this app. Whoever hosts it has to update it."
            }
        }
    }
}

impl Versions {
    /// What an end says it speaks. One that names only its newest (`min` 0) speaks just that.
    pub fn said(min: u32, max: u32) -> Self {
        Self {
            min: if min == 0 { max } else { min },
            max,
        }
    }

    pub fn agree(app: Self, server: Self) -> Result<u32, Older> {
        if app.max < server.min {
            Err(Older::App)
        } else if server.max < app.min {
            Err(Older::Server)
        } else {
            Ok(app.max.min(server.max))
        }
    }

    /// Both ranges as the server's signature covers them.
    pub fn signed(app: Self, server: Self) -> [u8; 16] {
        let mut bytes = [0; 16];
        let numbers = [app.min, app.max, server.min, server.max];
        for (four, number) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(numbers) {
            four.copy_from_slice(&number.to_be_bytes());
        }
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_highest_both_speak() {
        let v = |min, max| Versions { min, max };
        for (app, server, used) in [
            (v(3, 3), v(3, 3), Ok(3)),
            (v(3, 4), v(3, 3), Ok(3)),
            (v(3, 3), v(3, 4), Ok(3)),
            (v(3, 4), v(3, 4), Ok(4)),
            (v(4, 5), v(3, 4), Ok(4)),
            (v(3, 3), v(4, 4), Err(Older::App)),
            (v(4, 4), v(3, 3), Err(Older::Server)),
            (Versions::said(0, 3), v(3, 3), Ok(3)),
            (Versions::said(0, 4), v(3, 3), Err(Older::Server)),
        ] {
            assert_eq!(Versions::agree(app, server), used, "{app:?} {server:?}");
        }
    }
}
