//! The Logs page: the server's latest lines, filtered, paused, copied or saved. The server leaves secrets and
//! addresses out before it keeps a line; nothing is taken out here.

use oniontato_admin_api::{LogLevel, LogLine, LogLines};
use oniontato_policy::choices::LOG_LEVELS;
use oniontato_ui_kit::{choice, text::date};
use parallax::{
    gpui::ClipboardItem,
    prelude::*,
    widgets::generic::{Button, Select},
};
use reqwest::Method;

use crate::{
    dashboard::{Dashboard, Page, Shown},
    pages::{button, muted, text},
};

/// What the page says of what a line can hold.
pub const LEFT_OUT: &str = "The server leaves out people's addresses, invite codes, tokens and keys, and writes down \
    nothing anybody said and no file names. Read it before you share it all the same: it can name this server's own \
    orgs and domain.";

/// The most lines drawn at once: all that match are copied and saved.
const DRAWN: usize = 300;

/// What can be shown: everything, or what is at least this bad.
const SHOW: [(&str, &[&str]); 4] = [
    ("Everything", &["error", "warn", "info", "debug"]),
    ("Errors", &["error"]),
    ("Warnings and errors", &["error", "warn"]),
    ("All but debug", &["error", "warn", "info"]),
];

/// The lines of the chosen levels that have `find` in them.
fn matching<'a>(lines: &'a [LogLine], show: usize, find: &str) -> Vec<&'a LogLine> {
    let levels = SHOW.get(show).map_or(SHOW[0].1, |row| row.1);
    let find = find.to_lowercase();
    lines
        .iter()
        .filter(|line| levels.contains(&line.level.as_str()))
        .filter(|line| {
            [&line.text, &line.target]
                .iter()
                .any(|part| part.to_lowercase().contains(&find))
        })
        .collect()
}

fn written(line: &LogLine) -> String {
    format!(
        "{} {} {}: {}",
        date(line.at),
        line.level.to_uppercase(),
        line.target,
        line.text
    )
}

impl Dashboard {
    /// The lines on show, as they are copied and saved.
    fn log_text(&self, lines: &[LogLine]) -> String {
        matching(lines, self.picked("show"), &self.draft("find"))
            .into_iter()
            .map(|line| written(line) + "\n")
            .collect()
    }

    /// Asks where, and writes `text` there.
    fn save_log(&mut self, text: String, cx: &mut Context<Self>) {
        let folder = std::env::home_dir().unwrap_or_default();
        let asked = cx.prompt_for_new_path(&folder, Some("oniontato-server.log"));
        cx.spawn(async move |this, cx| {
            let failed = match asked.await {
                Ok(Ok(Some(path))) => cx
                    .background_executor()
                    .spawn(async move { std::fs::write(path, text) })
                    .await
                    .err()
                    .map(|error| error.to_string()),
                // Cancelled.
                Ok(Ok(None)) | Err(_) => None,
                Ok(Err(error)) => Some(error.to_string()),
            };
            if let Some(error) = failed {
                // Fails only when the dashboard is gone.
                let _ = this.update(cx, |this, cx| {
                    this.problem(format!("The log couldn't be saved: {error}"), cx);
                });
            }
        })
        .detach();
    }

    pub(crate) fn logs(&self, logs: &LogLines, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let show = self.picked("show");
        let recorded = LOG_LEVELS.iter().position(|level| level.0 == logs.level);
        let paused = self.picked("pause") == 1;
        let mut body = vec![
            muted(LEFT_OUT),
            choice(
                Select::new("show", Some(show), SHOW.iter().map(|row| row.0))
                    .label("Show")
                    .on_change(cx.listener(|this, chosen: &Option<usize>, _, cx| {
                        this.picks.insert("show", chosen.unwrap_or(0));
                        cx.notify();
                    })),
            )
            .into_any_element(),
            choice(
                Select::new("record", recorded, LOG_LEVELS.iter().map(|level| level.1))
                    .label("Write down, until the server restarts")
                    .on_change(cx.listener(|this, chosen: &Option<usize>, _, cx| {
                        if let Some((level, _)) = chosen.and_then(|at| LOG_LEVELS.get(at)) {
                            let level = LogLevel {
                                level: (*level).to_owned(),
                            };
                            this.act(
                                std::sync::Arc::new(move |api| {
                                    api.call::<LogLevel>(Method::PUT, "log-level", Some(&level))?;
                                    Ok(Shown::Nothing)
                                }),
                                cx,
                            );
                        }
                    })),
            )
            .into_any_element(),
            self.field("find", "Find in the lines", cx),
        ];
        let copied = self.log_text(&logs.lines);
        let saved = copied.clone();
        body.extend([
            button(
                "pause",
                if paused { "Go on" } else { "Pause" },
                cx,
                |this, cx| {
                    let paused = this.picked("pause");
                    this.picks.insert("pause", 1 - paused);
                    cx.notify();
                },
            ),
            Button::new("copy-log", "Copy")
                .on_click(move |_, _, cx| {
                    cx.write_clipboard(
                        parallax::gpui::ClipboardKind::Standard,
                        ClipboardItem::new_string(copied.clone()),
                    )
                })
                .into_any_element(),
            Button::new("save-log", "Save as a file")
                .on_click(cx.listener(move |this, _, _, cx| this.save_log(saved.clone(), cx)))
                .into_any_element(),
            button(
                "to-audit",
                "Who did what is in the audit log",
                cx,
                |this, cx| this.go(Page::Audit, cx),
            ),
        ]);
        let lines = matching(&logs.lines, show, &self.draft("find"));
        if lines.len() > DRAWN {
            body.push(muted(format!(
                "The latest {DRAWN} of {} lines. Copy and save take all of them.",
                lines.len()
            )));
        }
        let newest = lines.len().saturating_sub(DRAWN);
        body.extend(lines[newest..].iter().map(|line| text(written(line))));
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_filtered_by_level_and_words() {
        let lines: Vec<LogLine> = [
            ("error", "turn::server", "lost"),
            ("warn", "oniontato_server", "slow Disk"),
            ("info", "oniontato_server", "listening"),
            ("debug", "oniontato_tunnel", "frame"),
        ]
        .into_iter()
        .zip(1..)
        .map(|((level, target, text), n)| LogLine {
            n,
            at: 0,
            level: level.into(),
            target: target.into(),
            text: text.into(),
        })
        .collect();
        for (show, find, found) in [
            (0, "", vec![1, 2, 3, 4]),
            (1, "", vec![1]),
            (2, "", vec![1, 2]),
            (3, "", vec![1, 2, 3]),
            (9, "", vec![1, 2, 3, 4]),
            (0, "disk", vec![2]),
            (0, "tunnel", vec![4]),
            (1, "disk", vec![]),
        ] {
            let shown: Vec<u64> = matching(&lines, show, find).iter().map(|l| l.n).collect();
            assert_eq!(shown, found, "{show} {find}");
        }
        assert!(written(&lines[1]).ends_with("WARN oniontato_server: slow Disk"));
    }
}
