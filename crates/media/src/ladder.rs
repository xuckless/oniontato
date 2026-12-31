//! What a call's pictures are: size, rate and bitrate by how many take part, as data, and when we step down because
//! the line or the computer can't keep up. No libwebrtc here.

use std::time::{Duration, Instant};

/// One way to send a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rung {
    pub height: u32,
    pub fps: u32,
    pub kbps: u32,
    /// The size stays and frames are given up. Else libwebrtc bends size and rate itself.
    pub sharp: bool,
}

impl Rung {
    /// Between two pictures.
    pub(crate) fn period(self) -> Duration {
        Duration::from_secs(1) / self.fps.max(1)
    }
}

const fn sharp(height: u32, fps: u32, kbps: u32) -> Rung {
    Rung {
        height,
        fps,
        kbps,
        sharp: true,
    }
}

/// Camera pictures, best first: a call starts at the one [`BY_OTHERS`] names, and stepping down moves along.
///
/// The bitrate is always said. Left to libwebrtc, a connection that starts small gets the small size's ceiling and
/// never grows.
const CAMERA: [Rung; 6] = [
    Rung {
        height: u32::MAX,
        fps: u32::MAX,
        // What libwebrtc's own ceiling came to on every line measured. More of it only waited longer in the line.
        kbps: 2000,
        sharp: false,
    },
    sharp(540, 24, 1100),
    sharp(360, 24, 700),
    sharp(360, 24, 450),
    sharp(180, 15, 150),
    sharp(180, 10, 80),
];

/// What a call of a size sends. In a mesh each picture goes up once for each of the others.
struct Row {
    /// Applies from this many others on.
    others: usize,
    /// Places in [`CAMERA`]: direct, relayed (the server's line carries every stream), and at best while our screen
    /// is shared.
    direct: usize,
    relayed: usize,
    beside_screen: usize,
    /// A shared screen is read, so it keeps its size and has few frames.
    screen: Rung,
}

const BY_OTHERS: [Row; 3] = [
    Row {
        others: 0,
        direct: 0,
        relayed: 0,
        beside_screen: 2,
        screen: sharp(u32::MAX, 10, 2500),
    },
    Row {
        others: 2,
        direct: 1,
        relayed: 2,
        beside_screen: 4,
        screen: sharp(u32::MAX, 8, 1500),
    },
    Row {
        others: 4,
        direct: 3,
        relayed: 4,
        beside_screen: 4,
        screen: sharp(u32::MAX, 5, 800),
    },
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Load {
    pub others: usize,
    pub relayed: bool,
    pub sharing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    pub camera: Rung,
    pub screen: Rung,
}

impl Load {
    fn row(self) -> (&'static Row, usize) {
        let row = BY_OTHERS.iter().rfind(|row| row.others <= self.others);
        let row = row.unwrap_or(&BY_OTHERS[0]);
        let start = if self.relayed {
            row.relayed
        } else {
            row.direct
        };
        let beside = if self.sharing { row.beside_screen } else { 0 };
        (row, start.max(beside))
    }

    /// How many steps there are below where this load starts.
    pub(crate) fn room(self) -> usize {
        CAMERA.len() - 1 - self.row().1
    }

    pub(crate) fn lighter_than(self, other: Load) -> bool {
        self.row().1 < other.row().1
    }

    /// `height` and `fps`: the org's, which nothing goes above.
    pub(crate) fn plan(self, down: usize, (height, fps): (u32, u32)) -> Plan {
        let (row, start) = self.row();
        let capped = |rung: Rung| Rung {
            height: rung.height.min(height),
            fps: rung.fps.min(fps),
            ..rung
        };
        Plan {
            camera: capped(CAMERA[(start + down).min(CAMERA.len() - 1)]),
            screen: capped(row.screen),
        }
    }
}

/// After a change of size, the line's estimate needs a while.
const SETTLE: Duration = Duration::from_secs(10);
/// This long behind before a step down.
const STRAIN: Duration = Duration::from_secs(6);
/// A step up that lasts this long has held.
const TRIAL: Duration = Duration::from_secs(30);
/// This long without trouble before a step up is tried; doubled by each that did not hold, up to [`PATIENCE_MOST`].
const PATIENCE: Duration = Duration::from_secs(30);
const PATIENCE_MOST: Duration = Duration::from_secs(480);

/// Settling -> Fine <-> Strained -> (down) Settling. Fine -> (up) SettlingUp -> Trying <-> Doubting; Trying -> Fine
/// when it holds, Doubting -> (down) Settling when it does not.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    /// Nothing is judged until then.
    Settling(Instant),
    SettlingUp(Instant),
    /// Since then, each.
    Fine(Instant),
    Strained(Instant),
    Trying(Instant),
    Doubting(Instant),
}

/// How far below its load's rung this device sends now.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pace {
    pub down: usize,
    patience: Duration,
    phase: Phase,
}

impl Pace {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            down: 0,
            patience: PATIENCE,
            phase: Phase::Settling(now + SETTLE),
        }
    }

    /// The load is another. A lighter one starts afresh; else we stay as far down as we had to go, where there is
    /// that much room.
    pub(crate) fn changed(self, lighter: bool, room: usize, now: Instant) -> Self {
        match lighter {
            true => Self::new(now),
            false => Self {
                down: self.down.min(room),
                phase: Phase::Settling(now + SETTLE),
                ..self
            },
        }
    }

    /// One reading: whether what we send gets out as planned. `room`: [`Load::room`].
    #[must_use]
    pub(crate) fn on(mut self, keeping_up: bool, room: usize, now: Instant) -> Self {
        use Phase::*;
        let lasted = |since: Instant, long| now.duration_since(since) >= long;
        let down = |pace: &mut Self| {
            pace.down = (pace.down + 1).min(room);
            Settling(now + SETTLE)
        };
        self.phase = match (self.phase, keeping_up) {
            (Settling(until), _) if now >= until => Fine(now),
            (SettlingUp(until), _) if now >= until => Trying(now),
            (Fine(since), true) if self.down > 0 && lasted(since, self.patience) => {
                self.down -= 1;
                SettlingUp(now + SETTLE)
            }
            (Fine(_), false) => Strained(now),
            (Strained(_), true) => Fine(now),
            (Strained(since), false) if lasted(since, STRAIN) && self.down < room => {
                down(&mut self)
            }
            (Trying(since), true) if lasted(since, TRIAL) => {
                self.patience = PATIENCE;
                Fine(now)
            }
            (Trying(_), false) => Doubting(now),
            (Doubting(_), true) => Trying(now),
            (Doubting(since), false) if lasted(since, STRAIN) => {
                self.patience = (self.patience * 2).min(PATIENCE_MOST);
                down(&mut self)
            }
            (phase, _) => phase,
        };
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_sent_follows_how_many_there_are() {
        let load = |others, relayed, sharing| Load {
            others,
            relayed,
            sharing,
        };
        let caps = (1080, 30);
        let full = (1080, 30, 2000);
        // Each row: the load, the steps down, the camera and the screen's (height, fps, kbps).
        for (name, load, down, camera, screen) in [
            ("alone", load(0, false, false), 0, full, (1080, 10, 2500)),
            ("two", load(1, false, false), 0, full, (1080, 10, 2500)),
            (
                "two, relayed",
                load(1, true, false),
                0,
                full,
                (1080, 10, 2500),
            ),
            (
                "three",
                load(2, false, false),
                0,
                (540, 24, 1100),
                (1080, 8, 1500),
            ),
            (
                "four, a step down",
                load(3, false, false),
                1,
                (360, 24, 700),
                (1080, 8, 1500),
            ),
            (
                "four, relayed",
                load(3, true, false),
                0,
                (360, 24, 700),
                (1080, 8, 1500),
            ),
            (
                "five",
                load(4, false, false),
                0,
                (360, 24, 450),
                (1080, 5, 800),
            ),
            (
                "five, relayed",
                load(4, true, false),
                0,
                (180, 15, 150),
                (1080, 5, 800),
            ),
            (
                "eight",
                load(7, false, false),
                0,
                (360, 24, 450),
                (1080, 5, 800),
            ),
            (
                "two, sharing",
                load(1, false, true),
                0,
                (360, 24, 700),
                (1080, 10, 2500),
            ),
            (
                "four, sharing",
                load(3, false, true),
                0,
                (180, 15, 150),
                (1080, 8, 1500),
            ),
            (
                "eight, sharing",
                load(7, false, true),
                0,
                (180, 15, 150),
                (1080, 5, 800),
            ),
            (
                "eight, a step down",
                load(7, false, false),
                1,
                (180, 15, 150),
                (1080, 5, 800),
            ),
            (
                "eight, past the last step",
                load(7, false, false),
                9,
                (180, 10, 80),
                (1080, 5, 800),
            ),
        ] {
            let plan = load.plan(down, caps);
            let told = |rung: Rung| (rung.height, rung.fps, rung.kbps);
            assert_eq!(
                (told(plan.camera), told(plan.screen)),
                (camera, screen),
                "{name}"
            );
        }
        let low = load(7, false, false).plan(0, (144, 5));
        assert_eq!(
            (low.camera.height, low.camera.fps),
            (144, 5),
            "the org's caps"
        );
        assert_eq!(
            (low.screen.height, low.screen.fps),
            (144, 5),
            "the org's caps"
        );
    }

    #[test]
    fn steps_down_when_behind_and_up_again_with_more_patience() {
        let start = Instant::now();
        // Each row: the second, whether we keep up then, and how far down we are after it.
        type Row = (u64, bool, usize);
        let run = |name: &str, rows: &[Row]| {
            rows.iter()
                .fold(Pace::new(start), |pace, &(at, keeping_up, down)| {
                    let pace = pace.on(keeping_up, 2, start + Duration::from_secs(at));
                    assert_eq!(pace.down, down, "{name}, at {at} s");
                    pace
                });
        };
        run(
            "nothing is judged while settling",
            &[(1, false, 0), (9, false, 0), (10, false, 0), (11, false, 0)],
        );
        run(
            "a short stumble costs nothing",
            &[
                (10, true, 0),
                (11, false, 0),
                (16, false, 0),
                (16, true, 0),
                (17, false, 0),
                (22, false, 0),
                (23, false, 1),
            ],
        );
        run(
            "down to the last step and no further",
            &[
                (10, true, 0),
                (11, false, 0),
                (17, false, 1),
                (26, false, 1),
                (27, false, 1),
                (28, false, 1),
                (34, false, 2),
                (44, false, 2),
                (45, false, 2),
                (99, false, 2),
            ],
        );
        run(
            "up after a quiet while, and it holds",
            &[
                (10, true, 0),
                (11, false, 0),
                (17, false, 1),
                (27, true, 1),
                (56, true, 1),
                (57, true, 0),
                (67, false, 0),
                (97, true, 0),
                (98, false, 0),
                (104, false, 1),
            ],
        );
        run(
            "a step up that does not hold makes the next wait twice as long",
            &[
                (10, true, 0),
                (11, false, 0),
                (17, false, 1),
                (27, true, 1),
                (57, true, 0),
                (67, true, 0),
                (68, false, 0),
                (73, false, 0),
                (74, false, 1),
                (84, true, 1),
                (143, true, 1),
                (144, true, 0),
            ],
        );
        run(
            "a stumble during a trial costs nothing",
            &[
                (10, true, 0),
                (11, false, 0),
                (17, false, 1),
                (27, true, 1),
                (57, true, 0),
                (67, true, 0),
                (68, false, 0),
                (70, true, 0),
                (90, true, 0),
            ],
        );
        let down = Pace {
            down: 2,
            ..Pace::new(start)
        };
        for (name, lighter, room, after) in [
            ("people left", true, 4, 0),
            ("people came", false, 4, 2),
            ("people came, and there is less room", false, 1, 1),
        ] {
            assert_eq!(down.changed(lighter, room, start).down, after, "{name}");
        }
    }
}
