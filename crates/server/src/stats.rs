//! Live numbers: what passes the server's sockets, counted as it passes, and a second-by-second memory of the last
//! hour. Whole-server numbers only, never a person's, and nothing is written to disk.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicI64, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, ready};
use std::time::{Duration, Instant};

use oniontato_admin_api::{Flow, Live, PATH, Sample, Split, Timing, Traffic as Named};
use oniontato_protocol::{FILES_PATH, WS_PATH};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::MissedTickBehavior;

use crate::Error;
use crate::app::{App, system_ms};
use crate::backup;

/// How somebody came in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Direct,
    Relay,
    /// A tunnel, or a proxy of the owner's.
    Tunnel,
}

/// What the bytes are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Messages,
    Files,
    Calls,
    Other,
}

/// From the server's side: up is what it sends.
#[derive(Clone, Copy, Debug)]
pub enum Dir {
    Up,
    Down,
}

const KINDS: usize = 4;
const LANES: usize = 3 * KINDS;
/// The dashboard's own questions: looking must not change what is seen.
const UNCOUNTED: usize = LANES;

fn lane(way: Way, kind: Kind) -> usize {
    way as usize * KINDS + kind as usize
}

/// Whether a lane is part of a sum.
type Lanes = fn(usize) -> bool;

/// What each split row sums: the lanes of one kind over every way, or of one way over every kind.
const SPLITS: [(Named, Lanes); 7] = [
    (Named::Messages, |l| l % KINDS == Kind::Messages as usize),
    (Named::Files, |l| l % KINDS == Kind::Files as usize),
    (Named::Calls, |l| l % KINDS == Kind::Calls as usize),
    (Named::Other, |l| l % KINDS == Kind::Other as usize),
    (Named::Direct, |l| l / KINDS == Way::Direct as usize),
    (Named::Relay, |l| l / KINDS == Way::Relay as usize),
    (Named::Tunnel, |l| l / KINDS == Way::Tunnel as usize),
];

/// Which kind a request's path carries.
const PATHS: [(&str, Kind); 2] = [(WS_PATH, Kind::Messages), (FILES_PATH, Kind::Files)];

/// Bytes up and down, by lane.
type Matrix = [[u64; 2]; LANES];

/// The counters: an atomic add for each read or write, and no lock.
#[derive(Default)]
pub struct Traffic([[AtomicU64; 2]; LANES]);

impl Traffic {
    fn count(&self, lane: usize, dir: Dir, bytes: usize) {
        if let Some(counters) = self.0.get(lane) {
            counters[dir as usize].fetch_add(bytes as u64, Relaxed);
        }
    }

    pub(crate) fn add(&self, way: Way, kind: Kind, dir: Dir, bytes: usize) {
        self.count(lane(way, kind), dir, bytes);
    }

    fn read(&self) -> Matrix {
        std::array::from_fn(|lane| std::array::from_fn(|dir| self.0[lane][dir].load(Relaxed)))
    }
}

/// What one connection's bytes count as, for now: the latest request on it decides.
#[derive(Clone, Debug)]
pub(crate) struct Tag(Arc<AtomicUsize>);

impl Tag {
    /// Before a request has said what it is.
    pub(crate) fn new(way: Way) -> Self {
        Self(Arc::new(AtomicUsize::new(lane(way, Kind::Other))))
    }

    /// Judges a request. `admin` says the admin API may answer it.
    pub(crate) fn request(&self, way: Way, admin: bool, path: &str) {
        let kind = PATHS
            .iter()
            .find(|(prefix, _)| path.starts_with(prefix))
            .map_or(Kind::Other, |(_, kind)| *kind);
        let counted = !(admin && path.starts_with(PATH));
        let lane = if counted { lane(way, kind) } else { UNCOUNTED };
        self.0.store(lane, Relaxed);
    }
}

/// A connection whose bytes are counted as they cross the socket: under TLS, so what is encrypted is what counts.
pub(crate) struct Metered<S> {
    inner: S,
    traffic: Arc<Traffic>,
    tag: Tag,
}

impl<S> Metered<S> {
    pub(crate) fn new(inner: S, traffic: Arc<Traffic>, tag: Tag) -> Self {
        Self {
            inner,
            traffic,
            tag,
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Metered<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        ready!(Pin::new(&mut this.inner).poll_read(cx, buf))?;
        let read = buf.filled().len() - before;
        this.traffic
            .count(this.tag.0.load(Relaxed), Dir::Down, read);
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Metered<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let written = ready!(Pin::new(&mut this.inner).poll_write(cx, buf))?;
        this.traffic
            .count(this.tag.0.load(Relaxed), Dir::Up, written);
        Poll::Ready(Ok(written))
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        parts: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let written = ready!(Pin::new(&mut this.inner).poll_write_vectored(cx, parts))?;
        this.traffic
            .count(this.tag.0.load(Relaxed), Dir::Up, written);
        Poll::Ready(Ok(written))
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How many of the latest durations are kept.
const TIMED: usize = 512;

/// How long the latest of something took.
#[derive(Default)]
pub struct Recent(Mutex<VecDeque<u32>>);

impl Recent {
    pub(crate) fn add(&self, took: Duration) {
        let mut recent = locked(&self.0);
        if recent.len() == TIMED {
            recent.pop_front();
        }
        recent.push_back(u32::try_from(took.as_micros()).unwrap_or(u32::MAX));
    }

    /// The median and the slowest twentieth.
    fn timing(&self) -> Timing {
        let mut sorted: Vec<u32> = locked(&self.0).iter().copied().collect();
        sorted.sort_unstable();
        let at = |percent: usize| {
            let rank = (sorted.len() * percent).div_ceil(100).saturating_sub(1);
            sorted.get(rank).copied().unwrap_or(0)
        };
        Timing {
            median_us: at(50),
            p95_us: at(95),
            of: sorted.len() as u32,
        }
    }
}

/// How long after its last chunk a file still counts as moving: the next one is on its way, or this one still is.
const LINGER: Duration = Duration::from_secs(3);

/// The files with a chunk on the way. Kept by id only to count each once; the ids go nowhere.
#[derive(Default)]
pub struct Moving(Mutex<HashMap<[u8; 16], (u32, Instant)>>);

/// One chunk under way, until dropped.
pub(crate) struct Chunk<'a>(&'a Moving, [u8; 16]);

impl Moving {
    pub(crate) fn chunk(&self, file: [u8; 16]) -> Chunk<'_> {
        locked(&self.0).entry(file).or_insert((0, Instant::now())).0 += 1;
        Chunk(self, file)
    }

    pub(crate) fn count(&self) -> u32 {
        let mut files = locked(&self.0);
        files.retain(|_, (under_way, last)| *under_way > 0 || last.elapsed() < LINGER);
        files.len() as u32
    }
}

impl Drop for Chunk<'_> {
    fn drop(&mut self) {
        if let Some((under_way, last)) = locked(&self.0.0).get_mut(&self.1) {
            *under_way -= 1;
            *last = Instant::now();
        }
    }
}

/// Seconds kept one by one.
const SECONDS: usize = 300;
/// Minutes kept after that: an hour.
const MINUTES: usize = 60;
/// A wall clock that moved this much between two samples says the computer slept, or somebody moved it.
const SLEPT_MS: i64 = 30_000;
const DAY_MS: i64 = 86_400_000;

#[derive(Clone, Copy, Default)]
struct Second {
    n: u64,
    up: u64,
    down: u64,
    messages: u64,
}

/// What the samples add up to. Pure: the sampler hands it the counters and the time.
#[derive(Default)]
struct History {
    seconds: VecDeque<Second>,
    /// Bytes per second, on average over each minute.
    minutes: VecDeque<Second>,
    n: u64,
    last: Matrix,
    /// What the last second added.
    now: Matrix,
    messages: u64,
    day: i64,
    /// The counters as this day began (UTC), or zero from the start.
    day_base: Matrix,
    peak_up: u64,
    peak_down: u64,
    at: i64,
    slept_at: Option<i64>,
}

fn minus(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|l| std::array::from_fn(|d| a[l][d].saturating_sub(b[l][d])))
}

fn flow(matrix: &Matrix, counts: Lanes) -> Flow {
    let mut flow = Flow::default();
    for (_, [up, down]) in matrix.iter().enumerate().filter(|(l, _)| counts(*l)) {
        flow.up += up;
        flow.down += down;
    }
    flow
}

fn push_bounded(ring: &mut VecDeque<Second>, sample: Second, most: usize) {
    if ring.len() == most {
        ring.pop_front();
    }
    ring.push_back(sample);
}

impl History {
    fn push(&mut self, at: i64, total: Matrix, messages: u64) {
        let day = at / DAY_MS;
        if self.at == 0 {
            self.day = day;
        } else if at - self.at > SLEPT_MS {
            self.slept_at = Some(at);
        }
        if day != self.day {
            (self.day, self.day_base) = (day, self.last);
        }
        self.now = minus(&total, &self.last);
        let moved = flow(&self.now, |_| true);
        self.n += 1;
        let second = Second {
            n: self.n,
            up: moved.up,
            down: moved.down,
            messages: messages.saturating_sub(self.messages),
        };
        (self.at, self.last, self.messages) = (at, total, messages);
        self.peak_up = self.peak_up.max(moved.up);
        self.peak_down = self.peak_down.max(moved.down);
        push_bounded(&mut self.seconds, second, SECONDS);
        if self.n.is_multiple_of(60) {
            let mut minute = Second {
                n: self.n,
                ..Second::default()
            };
            for second in self.seconds.iter().rev().take(60) {
                minute.up += second.up / 60;
                minute.down += second.down / 60;
                minute.messages += second.messages;
            }
            push_bounded(&mut self.minutes, minute, MINUTES);
        }
    }
}

/// Where to go on from: a number this run hasn't reached yet comes from the run before, so everything is new.
pub(crate) fn go_on_from(n: u64, newest: u64) -> u64 {
    if n > newest { 0 } else { n }
}

fn since(ring: &VecDeque<Second>, n: u64) -> Vec<Sample> {
    let newer = ring.iter().filter(|second| second.n > n);
    newer
        .map(|second| Sample {
            n: second.n,
            flow: Some(Flow {
                up: second.up,
                down: second.down,
            }),
        })
        .collect()
}

#[derive(Default)]
pub struct Stats {
    pub(crate) traffic: Arc<Traffic>,
    /// Messages accepted since the start.
    pub(crate) messages: AtomicU64,
    pub(crate) sign_ins_refused: AtomicU64,
    /// How long requests over a socket took to answer.
    pub(crate) answers: Recent,
    pub(crate) files: Moving,
    /// When the certificate last served ends, in Unix milliseconds; 0: none was served yet.
    pub(crate) certificate_ends: Arc<AtomicI64>,
    history: Mutex<History>,
    /// Memory and processor use are read through this; it holds what the last reading was compared with.
    system: Mutex<sysinfo::System>,
    /// What the data folder takes up, and when that was added up.
    storage: Mutex<Option<(Instant, u64)>>,
}

/// Adding up the data folder looks at every file in it, so it is not done for each question.
const STORAGE_HOLDS: Duration = Duration::from_secs(10);

impl Stats {
    /// When the computer was last seen to have slept.
    pub(crate) fn slept_at(&self) -> Option<i64> {
        locked(&self.history).slept_at
    }

    /// The bytes in the data folder, as they were at most [`STORAGE_HOLDS`] ago. Blocks.
    pub(crate) fn storage(&self, dir: &Path) -> u64 {
        let mut storage = locked(&self.storage);
        match *storage {
            Some((at, bytes)) if at.elapsed() < STORAGE_HOLDS => bytes,
            _ => storage.insert((Instant::now(), backup::size(dir))).1,
        }
    }

    fn sample(&self, at: i64) {
        let messages = self.messages.load(Relaxed);
        locked(&self.history).push(at, self.traffic.read(), messages);
    }

    /// Memory in bytes and processor use in percent of one core, of this process.
    fn process(&self) -> (u64, f32) {
        let Ok(pid) = sysinfo::get_current_pid() else {
            return (0, 0.0);
        };
        let mut system = locked(&self.system);
        system.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::Some(&[pid]),
            true,
            sysinfo::ProcessRefreshKind::nothing()
                .with_memory()
                .with_cpu(),
        );
        system
            .process(pid)
            .map_or((0, 0.0), |p| (p.memory(), p.cpu_usage()))
    }
}

/// Takes a sample every second, for as long as it is polled.
pub(crate) async fn run(app: Arc<App>) {
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        app.stats.sample(system_ms());
    }
}

/// Everything the Live page shows: the samples after number `n`, and what is true now.
pub async fn live(app: &Arc<App>, n: u64) -> Result<Live, Error> {
    let undelivered = app
        .db
        .read(|c| {
            Ok(c.query_row("SELECT count(*) FROM mailbox", [], |row| {
                row.get::<_, i64>(0)
            })?)
        })
        .await?;
    let asked = Arc::clone(app);
    // Reading the folder and the process blocks.
    let (database_bytes, storage_used, disk_free, (memory_bytes, cpu_percent)) =
        tokio::task::spawn_blocking(move || {
            let dir = Path::new(&asked.cfg.data_dir);
            let database = ["oniontato.db", "oniontato.db-wal"]
                .iter()
                .map(|file| std::fs::metadata(dir.join(file)).map_or(0, |meta| meta.len()))
                .sum();
            Ok::<_, Error>((
                database,
                asked.stats.storage(dir),
                fs2::available_space(dir)?,
                asked.stats.process(),
            ))
        })
        .await
        .map_err(Error::internal)??;
    let total = app.stats.traffic.read();
    let history = locked(&app.stats.history);
    let n = go_on_from(n, history.n);
    let today = minus(&total, &history.day_base);
    let all: Lanes = |_| true;
    let splits = SPLITS
        .iter()
        .map(|&(traffic, counts)| Split {
            traffic: traffic as i32,
            now: Some(flow(&history.now, counts)),
            today: Some(flow(&today, counts)),
            total: Some(flow(&total, counts)),
        })
        .collect();
    let last_minute = history.seconds.iter().rev().take(60);
    Ok(Live {
        seconds: since(&history.seconds, n),
        minutes: since(&history.minutes, n),
        now: Some(flow(&history.now, all)),
        peak: Some(Flow {
            up: history.peak_up,
            down: history.peak_down,
        }),
        today: Some(flow(&today, all)),
        total: Some(flow(&total, all)),
        splits,
        bandwidth_bps: app.cfg.bandwidth_bps,
        messages_last_minute: last_minute.map(|second| second.messages).sum::<u64>() as u32,
        connections: app.limits.open_connections(),
        online_devices: app.registry.online_devices(),
        sign_ins_refused: app.stats.sign_ins_refused.load(Relaxed),
        requests_limited: app.limits.refused.load(Relaxed),
        active_calls: app.calls.active(),
        people_in_calls: app.calls.people(),
        files_moving: app.stats.files.count(),
        undelivered: undelivered.unsigned_abs(),
        database_bytes,
        writes: Some(app.db.writes.timing()),
        answers: Some(app.stats.answers.timing()),
        memory_bytes,
        cpu_percent,
        storage_used,
        disk_free,
        started_at: app.started_at,
        uptime_ms: system_ms() - app.started_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moved(lane: usize, up: u64, down: u64) -> Matrix {
        let mut matrix = Matrix::default();
        matrix[lane] = [up, down];
        matrix
    }

    #[test]
    fn a_request_says_what_its_connection_carries() {
        let ws = format!("{WS_PATH}?x");
        let file = format!("{FILES_PATH}/00/1");
        let status = format!("{PATH}/status");
        for (admin, path, kind) in [
            (false, ws.as_str(), Some(Kind::Messages)),
            (false, file.as_str(), Some(Kind::Files)),
            (false, "/key", Some(Kind::Other)),
            // Only what the admin API answers goes uncounted.
            (false, status.as_str(), Some(Kind::Other)),
            (true, status.as_str(), None),
        ] {
            let tag = Tag::new(Way::Direct);
            tag.request(Way::Tunnel, admin, path);
            let expected = kind.map_or(UNCOUNTED, |kind| lane(Way::Tunnel, kind));
            assert_eq!(tag.0.load(Relaxed), expected, "{path} {admin}");
        }
    }

    #[test]
    fn samples_hold_five_minutes_of_seconds_and_an_hour_of_minutes() {
        let mut history = History::default();
        let files = lane(Way::Relay, Kind::Files);
        for i in 1..=4000_u64 {
            history.push(i as i64 * 1000, moved(files, 120 * i, 60 * i), 2 * i);
        }
        assert_eq!(history.seconds.len(), SECONDS);
        assert_eq!(history.minutes.len(), MINUTES);
        let minute = history.minutes.back().copied().unwrap_or_default();
        assert_eq!((minute.up, minute.down, minute.messages), (120, 60, 120));
        assert_eq!(since(&history.seconds, 3998).len(), 2);
        assert_eq!((history.peak_up, history.peak_down), (120, 60));
        assert_eq!(history.slept_at, None);
    }

    #[test]
    fn a_new_day_starts_from_zero_and_a_gap_is_sleep() {
        let other = lane(Way::Direct, Kind::Other);
        let mut history = History::default();
        history.push(DAY_MS - 1000, moved(other, 10, 1), 0);
        history.push(DAY_MS, moved(other, 30, 3), 0);
        let today = minus(&moved(other, 30, 3), &history.day_base);
        assert_eq!(today, moved(other, 20, 2));
        assert_eq!(history.slept_at, None);
        history.push(DAY_MS + SLEPT_MS + 1, moved(other, 30, 3), 0);
        assert_eq!(history.slept_at, Some(DAY_MS + SLEPT_MS + 1));
    }

    #[test]
    fn a_split_sums_its_kind_over_every_way() {
        let mut matrix = moved(lane(Way::Direct, Kind::Files), 1, 2);
        matrix[lane(Way::Tunnel, Kind::Files)] = [4, 8];
        matrix[lane(Way::Tunnel, Kind::Calls)] = [16, 32];
        let sums: Vec<(Named, u64, u64)> = SPLITS
            .iter()
            .map(|&(name, counts)| {
                let sum = flow(&matrix, counts);
                (name, sum.up, sum.down)
            })
            .filter(|(_, up, down)| up + down > 0)
            .collect();
        assert_eq!(
            sums,
            [
                (Named::Files, 5, 10),
                (Named::Calls, 16, 32),
                (Named::Direct, 1, 2),
                (Named::Tunnel, 20, 40),
            ]
        );
    }

    #[test]
    fn timings_and_files_under_way() {
        let recent = Recent::default();
        for ms in 1..=1000 {
            recent.add(Duration::from_millis(ms));
        }
        let timing = recent.timing();
        assert_eq!(
            (timing.of, timing.median_us, timing.p95_us),
            (512, 744_000, 975_000)
        );

        let files = Moving::default();
        let first = files.chunk([1; 16]);
        let again = files.chunk([1; 16]);
        let other = files.chunk([2; 16]);
        assert_eq!(files.count(), 2);
        drop((first, again, other));
        // The next chunk may be on its way.
        assert_eq!(files.count(), 2);
        let past = Instant::now() - LINGER;
        for (_, last) in locked(&files.0).values_mut() {
            *last = past;
        }
        assert_eq!(files.count(), 0);
    }
}
