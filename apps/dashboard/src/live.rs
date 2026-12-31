//! The Live page: what the server counts, now and lately.

use oniontato_admin_api::{Flow, Live, Sample, Timing, Traffic};
use oniontato_ui_kit::text::{bytes, date};
use parallax::{
    gpui::{Bounds, accesskit::Role as A11yRole, canvas, fill, point},
    prelude::*,
};

use crate::{
    dashboard::Dashboard,
    pages::{line, muted, text},
    settings::MEGABIT,
};

/// The seconds and minutes the server keeps: a graph's width, however little of it there is yet.
pub const SECONDS: usize = 300;
pub const MINUTES: usize = 60;

const COUNTED: &str = "Counted where the bytes pass this server. Not counted: network headers, what a relay or tunnel \
    adds on its own way, and calls that go directly between devices, which never pass the server.";

const SPLITS: [(Traffic, &str); 7] = [
    (Traffic::Messages, "Messages and the app's connection"),
    (Traffic::Files, "Files"),
    (Traffic::Calls, "Calls relayed here"),
    (Traffic::Other, "Other"),
    (Traffic::Direct, "Way in: direct"),
    (Traffic::Relay, "Way in: relay"),
    (Traffic::Tunnel, "Way in: tunnel or proxy"),
];

pub fn speed(per_second: u64) -> String {
    format!("{}/s", bytes(per_second))
}

/// "Upload 1 KB, download 2 KB", with `write` saying each amount.
fn both(flow: Option<Flow>, write: fn(u64) -> String) -> String {
    let flow = flow.unwrap_or_default();
    format!("upload {}, download {}", write(flow.up), write(flow.down))
}

fn took(timing: Option<Timing>) -> String {
    let Timing {
        median_us,
        p95_us,
        of,
    } = timing.unwrap_or_default();
    let ms = |us: u32| format!("{:.1} ms", f64::from(us) / 1000.);
    match of {
        0 => "Nothing timed yet".to_owned(),
        _ => format!(
            "median {}, slowest twentieth over {} (of the last {of})",
            ms(median_us),
            ms(p95_us)
        ),
    }
}

/// "3 d 4 h", "4 h 5 min", "5 min".
fn lasted(ms: i64) -> String {
    let minutes = ms.max(0) / 60_000;
    let (days, hours, minutes) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
    match (days, hours) {
        (0, 0) => format!("{minutes} min"),
        (0, _) => format!("{hours} h {minutes} min"),
        _ => format!("{days} d {hours} h"),
    }
}

/// A graph's title, its samples, how many fit its width and which way of the traffic it draws.
type Graph<'a> = (&'static str, &'a [Sample], usize, fn(Flow) -> u64);

/// Bars for the latest of `samples`, newest at the right, under a sentence that says the same in words.
fn graph(
    title: &'static str,
    samples: &[Sample],
    slots: usize,
    of: fn(Flow) -> u64,
    cx: &mut Context<Dashboard>,
) -> Vec<AnyElement> {
    let values: Vec<u64> = samples
        .iter()
        .map(|sample| of(sample.flow.unwrap_or_default()))
        .collect();
    let highest = values.iter().copied().max().unwrap_or(0);
    let latest = values.last().copied().unwrap_or(0);
    let said = format!("{title}: now {}, highest {}", speed(latest), speed(highest));
    let (bar, ground) = (cx.theme().colors.primary, cx.theme().colors.border);
    let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
        let base = point(bounds.origin.x, bounds.bottom() - px(1.));
        window.paint_quad(fill(
            Bounds::new(base, size(bounds.size.width, px(1.))),
            ground,
        ));
        let wide = bounds.size.width / slots as f32;
        let empty = slots.saturating_sub(values.len());
        for (at, value) in values.iter().enumerate() {
            let high = bounds.size.height * (*value as f32 / highest.max(1) as f32);
            let origin = point(
                bounds.origin.x + wide * (empty + at) as f32,
                bounds.bottom() - high,
            );
            window.paint_quad(fill(Bounds::new(origin, size(wide, high)), bar));
        }
    };
    let drawn = div()
        .id(title)
        .role(A11yRole::Image)
        .aria_label(said.clone())
        .child(canvas(|_, _, _| (), paint).w_full().h(rems(4.)));
    vec![text(said), drawn.into_any_element()]
}

impl Dashboard {
    pub(crate) fn live(
        &self,
        live: &Live,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let limit = match live.bandwidth_bps {
            0 => "No bandwidth limit is set".to_owned(),
            bps => format!("Limit: {:.1} Mbit/s", bps as f64 / MEGABIT),
        };
        let mut body = vec![
            text(format!("Now: {}", both(live.now, speed))),
            muted(format!(
                "Highest since the start: {}. {limit}.",
                both(live.peak, speed)
            )),
            muted(format!(
                "Today (since midnight UTC): {}. Since the server started: {}.",
                both(live.today, bytes),
                both(live.total, bytes)
            )),
            muted(COUNTED),
        ];
        let graphs: [Graph<'_>; 4] = [
            ("Upload, last 5 minutes", &live.seconds, SECONDS, |f| f.up),
            ("Download, last 5 minutes", &live.seconds, SECONDS, |f| {
                f.down
            }),
            ("Upload, last hour", &live.minutes, MINUTES, |f| f.up),
            ("Download, last hour", &live.minutes, MINUTES, |f| f.down),
        ];
        for (title, samples, slots, of) in graphs {
            body.extend(graph(title, samples, slots, of, cx));
        }
        for (traffic, name) in SPLITS {
            let split = live.splits.iter().find(|s| s.traffic == traffic as i32);
            let Some(split) = split else { continue };
            let detail = format!(
                "Now: {}. Today: {}. In all: {}.",
                both(split.now, speed),
                both(split.today, bytes),
                both(split.total, bytes)
            );
            body.push(line(name.to_owned(), detail, Vec::new(), window, cx));
        }
        let facts = [
            (
                "Messages in the last minute",
                live.messages_last_minute.to_string(),
            ),
            ("Open app connections", live.connections.to_string()),
            ("Devices online", live.online_devices.to_string()),
            (
                "Calls now",
                format!(
                    "{}, with {} people",
                    live.active_calls, live.people_in_calls
                ),
            ),
            ("Files moving now", live.files_moving.to_string()),
            ("Events waiting for devices", live.undelivered.to_string()),
            ("Sign-ins refused", live.sign_ins_refused.to_string()),
            ("Requests limited", live.requests_limited.to_string()),
            ("Answer time", took(live.answers)),
            ("Database write time", took(live.writes)),
            ("Database size", bytes(live.database_bytes)),
            ("Memory", bytes(live.memory_bytes)),
            ("Processor", format!("{:.0}% of one core", live.cpu_percent)),
            ("Server's data", bytes(live.storage_used)),
            ("Disk free", bytes(live.disk_free)),
            (
                "Running",
                format!(
                    "{}, since {}",
                    lasted(live.uptime_ms),
                    date(live.started_at)
                ),
            ),
        ];
        body.extend(
            facts
                .into_iter()
                .map(|(name, value)| line(name.to_owned(), value, Vec::new(), window, cx)),
        );
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_as_words() {
        for (ms, said) in [
            (-5, "0 min"),
            (5 * 60_000, "5 min"),
            (3_900_000, "1 h 5 min"),
            (90_000_000, "1 d 1 h"),
        ] {
            assert_eq!(lasted(ms), said);
        }
        assert_eq!(
            both(Some(Flow { up: 2048, down: 1 }), speed),
            "upload 2 KB/s, download 1 B/s"
        );
        assert_eq!(took(None), "Nothing timed yet");
    }
}
