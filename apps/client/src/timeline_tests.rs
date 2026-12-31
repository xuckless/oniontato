//! The message list keeps what someone reads in place, counts what arrives below and follows only from its end.

use std::sync::Arc;

use oniontato_client_core::{
    Id,
    state::{AppState, Body, Delivery, Message, Older, OrgPage, Timeline},
};
use parallax::{
    gpui::{self, Pixels, Point, TestAppContext},
    prelude::px,
};

use crate::{
    app_tests::at,
    testing::{Core as _, Screen, WIDE, open},
};

/// What is checked, how many turns of the wheel up the person is, what then arrives (older numbers, then senders),
/// and what the way back says: nothing when the list follows.
type Row = (
    &'static str,
    usize,
    std::ops::Range<u8>,
    &'static [u8],
    Option<&'static str>,
);

/// The demo's people, by the number their ids repeat.
const ME: u8 = 1;
const ANA: u8 = 2;
const BEN: u8 = 3;
/// Turns of the wheel that reach the oldest loaded message.
const TOP: usize = 12;
/// The message the loaded timeline starts and ends at.
const LOADED: std::ops::Range<u8> = 100..160;

/// `general` holding one message per number, each with a reaction of its own to find it by.
fn holding(older: std::ops::Range<u8>, newer: &[u8]) -> AppState {
    let message = |n: u8, sender: u8| Message {
        key: Id([n; 16]),
        seq: u64::from(n),
        sender: Id([sender; 16]),
        sent_at: 1_798_700_000_000 + i64::from(n) * 600_000,
        body: Body::Text {
            text: format!("row {n}"),
            files: Vec::new(),
        },
        reactions: vec![(format!("m{n}"), vec![Id([ANA; 16])])],
        delivery: Delivery::Sent,
        ..Message::default()
    };
    let messages = older
        .chain(LOADED)
        .map(|n| message(n, ANA))
        .chain(
            (LOADED.end..)
                .zip(newer)
                .map(|(n, sender)| message(n, *sender)),
        )
        .collect();
    at(OrgPage::Conversation(Id([10; 16])), |a| {
        let timeline = Timeline {
            messages,
            older: Older::Available,
        };
        a.timelines.insert(Id([10; 16]), Arc::new(timeline));
    })
}

/// The messages on screen and where each one's reaction is.
fn on_screen(screen: &mut Screen) -> Vec<(String, Point<Pixels>)> {
    let words = screen.words();
    (0..=u8::MAX)
        .map(|n| format!("m{n} 1"))
        .filter(|chip| words.contains(chip))
        .map(|chip| {
            let place = screen.at(&chip);
            (chip, place)
        })
        .collect()
}

#[gpui::test]
fn what_is_read_stays_put_and_what_arrives_is_counted(cx: &mut TestAppContext) {
    let rows: [Row; 8] = [
        ("at the end", 0, 0..0, &[ANA], None),
        ("one below", 1, 0..0, &[ANA], Some("1 new message ↓")),
        ("two below", 1, 0..0, &[ANA, BEN], Some("2 new messages ↓")),
        ("one's own", 1, 0..0, &[ME], None),
        ("older above", 1, 90..100, &[], Some("Latest messages ↓")),
        ("both ends", 1, 90..100, &[ANA], Some("1 new message ↓")),
        (
            "older above the top",
            TOP,
            90..100,
            &[],
            Some("Latest messages ↓"),
        ),
        (
            "both ends at the top",
            TOP,
            90..100,
            &[ANA],
            Some("1 new message ↓"),
        ),
    ];
    for (what, up, older, newer, way_back) in rows {
        let mut screen = open(cx, holding(0..0, &[]), WIDE);
        for _ in 0..up {
            // Over whatever message is in the middle by now.
            let shown = on_screen(&mut screen);
            screen.wheel_at(shown[shown.len() / 2].1, 900.);
        }
        assert_eq!(screen.says("Load older"), up == TOP, "{what}");
        let read = on_screen(&mut screen);
        assert!(!read.is_empty(), "{what}");
        screen.show(holding(older, newer));
        screen.draw();
        let now = on_screen(&mut screen);
        match way_back {
            Some(words) => {
                assert!(screen.says(words), "{what}: {:#?}", screen.words());
                // At the very top the "load older" row leaves the view with the older ones that came in: nothing
                // else moves. The lowest message may give way to the button that appears under the list.
                let slack = if up == TOP { px(48.) } else { px(0.) };
                for (chip, was) in &read[..read.len() - 1] {
                    let moved = now.iter().find(|row| row.0 == *chip);
                    let held = moved.is_some_and(|row| (row.1.y - was.y).abs() <= slack);
                    assert!(held, "{what}, {chip}: {read:?} then {now:?}");
                }
                screen.click(words);
                assert!(!screen.says(words), "{what}: back at the end");
            }
            None => {
                let newest = format!("m{} 1", usize::from(LOADED.end) + newer.len() - 1);
                assert!(now.iter().any(|row| row.0 == newest), "{what}: {now:?}");
                assert!(!screen.says("↓"), "{what}");
            }
        }
        screen.close();
    }
}
