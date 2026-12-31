//! Backups: where they are kept, the emergency kit, and a server brought back from one.

use std::{io::Write as _, path::Path, sync::Arc};

use oniontato_admin_api::{
    Ack, BackupHealth, BackupInfo, BackupKey, BackupKit, BackupPlace, BackupRow, ServerConfig,
};
use oniontato_ui_kit::{
    section_label,
    text::{bytes, date},
};
use parallax::{gpui::PathPromptOptions, prelude::*};
use reqwest::Method;

use crate::{
    api::plain,
    dashboard::{Dashboard, Page, Shown},
    pages::{button, copy, line, mono, muted, optional, text},
    server::{Here, Link},
};

/// Bringing a server back, on the set-up screen.
#[derive(Default)]
pub enum Restore {
    #[default]
    Closed,
    /// The files are being named.
    Choosing,
    /// The server's program is at work, saying this.
    Working(&'static str),
    /// The backup is good and holds this. Nothing is written yet.
    Looked(BackupInfo),
}

/// What is wrong with where backups go, or with having no way to open them.
fn warnings(health: &BackupHealth) -> Vec<String> {
    let place = match health.place() {
        BackupPlace::SameDisk => Some(
            "Backups are on the same disk as the server. If that disk fails, they are lost with it. Choose a folder \
             on another disk, such as a USB drive or a network drive."
                .to_owned(),
        ),
        BackupPlace::Missing => Some(format!(
            "The backup folder {} isn't there, so no backups are being made. Plug the drive back in, or choose \
             another folder.",
            health.folder
        )),
        BackupPlace::OtherDisk => None,
    };
    let kit = (!health.kit_saved).then(|| {
        "Backups can't be opened without the backup key, and it may be only on this computer. Save the emergency kit \
         and keep it somewhere else."
            .to_owned()
    });
    place.into_iter().chain(kit).collect()
}

/// A file only this person can read.
fn secret_file(path: &Path, content: &str) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    // One that was there keeps its mode, so it is set before the secret goes in.
    #[cfg(unix)]
    file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    file.write_all(content.as_bytes())?;
    file.sync_all()
}

/// Runs the server's program and gives what it printed, or why it would not.
fn asked(mut command: std::process::Command) -> Result<String, String> {
    let done = command.output().map_err(|error| error.to_string())?;
    match done.status.success() {
        true => Ok(String::from_utf8_lossy(&done.stdout).trim().to_owned()),
        false => Err(String::from_utf8_lossy(&done.stderr).trim().to_owned()),
    }
}

impl Dashboard {
    /// A field for a path, and the system's own way of choosing one.
    fn path_field(
        &self,
        id: &'static str,
        label: &'static str,
        browse: &'static str,
        directory: bool,
        cx: &mut Context<Self>,
    ) -> [AnyElement; 2] {
        let choose = button(browse, browse, cx, move |_, cx| {
            let asked = cx.prompt_for_paths(PathPromptOptions {
                files: !directory,
                directories: directory,
                multiple: false,
                prompt: None,
                starting_directory: None,
            });
            cx.spawn(async move |this, cx| {
                let Ok(Ok(Some(mut paths))) = asked.await else {
                    return;
                };
                let Some(path) = paths.pop() else {
                    return;
                };
                // Fails only when the dashboard is gone.
                let _ = this.update(cx, |this, cx| {
                    let path = path.to_string_lossy().into_owned();
                    this.drafts.insert(id, path.into());
                    cx.notify();
                });
            })
            .detach();
        });
        [self.field(id, label, cx), choose]
    }

    fn save_kit(&mut self, cx: &mut Context<Self>) {
        let home = std::env::home_dir().unwrap_or_default();
        let asked = cx.prompt_for_new_path(&home, Some("oniontato-emergency-kit.txt"));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = asked.await else {
                return;
            };
            // Fails only when the dashboard is gone.
            let _ = this.update(cx, |this, cx| {
                let run = Arc::new(move |api: &crate::api::Api| {
                    let kit: BackupKit = api.call(Method::GET, "backup-kit", None::<&Ack>)?;
                    secret_file(&path, &kit.text)
                        .map_err(|error| plain(format!("The kit can't be saved: {error}")))?;
                    api.call::<Ack>(Method::POST, "backup-kit", Some(&Ack {}))?;
                    Ok(Shown::Nothing)
                });
                this.act(run, cx);
            });
        })
        .detach();
    }

    fn kit_button(&self, cx: &mut Context<Self>) -> AnyElement {
        button("save-kit", "Save the emergency kit", cx, Self::save_kit)
    }

    /// For the overview: shown until it is put right.
    pub(crate) fn backup_warnings(
        &self,
        health: &BackupHealth,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut body: Vec<AnyElement> = warnings(health).into_iter().map(text).collect();
        if health.place() != BackupPlace::OtherDisk {
            body.push(button(
                "backup-place",
                "Choose where backups go",
                cx,
                |this, cx| this.go(Page::Backups, cx),
            ));
        }
        if !health.kit_saved {
            body.push(self.kit_button(cx));
        }
        body
    }

    pub(crate) fn backups_page(
        &self,
        backups: &[BackupRow],
        config: &ServerConfig,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let health = match &self.link {
            Link::Up { seen, .. } => seen.status.backups.clone().unwrap_or_default(),
            _ => return Vec::new(),
        };
        let mut body: Vec<AnyElement> = warnings(&health).into_iter().map(text).collect();
        if !config.backup_encrypted {
            body.push(text(
                "Encryption is turned off in Server settings: new backups are not encrypted.",
            ));
        }
        body.push(button("back-up", "Back up now", cx, |this, cx| {
            let job = Arc::new(|api: &crate::api::Api| {
                api.call::<Ack>(Method::POST, "backups", Some(&Ack {}))?;
                Ok(Shown::Nothing)
            });
            this.act(job, cx);
        }));
        body.push(self.kit_button(cx));
        match &self.shown {
            Shown::BackupKey(key) => body.extend([
                mono(key.clone()),
                copy("copy-key", "Copy key", key.clone()),
                button("hide-key", "Hide the key", cx, |this, cx| {
                    this.shown = Shown::Nothing;
                    cx.notify();
                }),
            ]),
            _ => body.push(button("show-key", "Show the backup key", cx, |this, cx| {
                let run = Arc::new(|api: &crate::api::Api| {
                    let key: BackupKey = api.call(Method::GET, "backup-key", None::<&Ack>)?;
                    Ok(Shown::BackupKey(key.key))
                });
                this.act(run, cx);
            })),
        }

        body.push(section_label("Where backups are kept", window, cx).into_any_element());
        body.push(text(health.folder.clone()));
        if health.place() == BackupPlace::OtherDisk {
            body.push(muted("On another disk than the server's data."));
        }
        body.extend(self.path_field(
            "backup-folder",
            "Another folder (its whole path)",
            "Choose a folder",
            true,
            cx,
        ));
        let config = config.clone();
        body.push(button(
            "use-folder",
            "Keep backups there",
            cx,
            move |this, cx| {
                let Some(folder) = optional(&this.draft("backup-folder")) else {
                    return this.problem("Name a folder first.", cx);
                };
                let mut config = config.clone();
                config.backup_folder = Some(folder);
                this.save_config(config, cx);
            },
        ));

        body.push(section_label("Backups", window, cx).into_any_element());
        body.push(muted(
            "To restore one, stop the server and choose \"Restore from a backup\" on the first screen.",
        ));
        body.extend(backups.iter().map(|backup| {
            let detail = format!("{} · {}", date(backup.at), bytes(backup.size));
            line(backup.file.clone(), detail, Vec::new(), window, cx)
        }));
        body
    }

    /// Checks the backup, or puts it in place: both are the server program's work, off the main thread.
    fn run_restore(&mut self, info: Option<BackupInfo>, cx: &mut Context<Self>) {
        let Ok(here) = self.here.clone() else {
            return;
        };
        let Some(backup) = optional(&self.draft("restore-backup")) else {
            return self.problem("Name the backup file first.", cx);
        };
        let subcommand = match info {
            Some(_) => "restore",
            None => "inspect",
        };
        let mut command = here.command(subcommand);
        command.arg(backup);
        if let Some(key) = optional(&self.draft("restore-key")) {
            command.args(["--key", &key]);
        }
        // What is there is kept, never written over: the person was told so.
        if info.is_some() && occupied(&here) {
            command.arg("--put-aside");
        }
        self.restore = Restore::Working(match info {
            Some(_) => "Restoring…",
            None => "Checking the backup…",
        });
        self.notice = None;
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { asked(command) });
        cx.spawn(async move |this, cx| {
            let done = work.await;
            // Fails only when the dashboard is gone.
            let _ = this.update(cx, |this, cx| {
                let next = done.and_then(|printed| match info {
                    Some(_) => Ok((Restore::Closed, printed)),
                    None => serde_json::from_str(&printed)
                        .map(|info| (Restore::Looked(info), String::new()))
                        .map_err(|error| error.to_string()),
                });
                match next {
                    Ok((Restore::Closed, printed)) => {
                        this.restore = Restore::Closed;
                        this.drafts.clear();
                        this.problem(printed, cx);
                        this.run_here(cx);
                    }
                    Ok((looked, _)) => this.restore = looked,
                    Err(problem) => {
                        this.restore = Restore::Choosing;
                        this.problem(problem, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The set-up screen's way back from a backup.
    pub(crate) fn restoring(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let cancel = |cx: &mut Context<Self>| {
            button("cancel-restore", "Cancel", cx, |this, cx| {
                this.restore = Restore::Closed;
                this.notice = None;
                cx.notify();
            })
        };
        match &self.restore {
            Restore::Closed => Vec::new(),
            Restore::Working(words) => vec![muted(*words)],
            Restore::Choosing => {
                let mut body = vec![text(
                    "Choose a backup file, and the emergency kit or a file holding the backup key.",
                )];
                body.extend(self.path_field(
                    "restore-backup",
                    "Backup file",
                    "Choose the backup",
                    false,
                    cx,
                ));
                body.extend(self.path_field(
                    "restore-key",
                    "Emergency kit or key file (none for a backup that isn't encrypted)",
                    "Choose the kit",
                    false,
                    cx,
                ));
                body.push(button(
                    "check-backup",
                    "Check the backup",
                    cx,
                    |this, cx| this.run_restore(None, cx),
                ));
                body.push(cancel(cx));
                body
            }
            Restore::Looked(info) => {
                let orgs = match info.orgs.is_empty() {
                    true => "no orgs".to_owned(),
                    false => info.orgs.join(", "),
                };
                let made = date(info.at);
                let mut body = vec![
                    text(format!("This backup was made {made} and holds: {orgs}.")),
                    text(format!(
                        "Restoring brings the server back as it was then. What changed since {made} is lost on the \
                         server: messages nobody had received yet, new members and channels, and settings. People who \
                         joined since have to be invited again, and invite links have to be made anew. Apps keep the \
                         messages they already have."
                    )),
                    text(format!(
                        "Anyone removed or banned since {made}, and any device signed out since, is let in again. Do \
                         that again once the server is back."
                    )),
                ];
                if self.here.as_ref().is_ok_and(occupied) {
                    body.push(text(
                        "There is data on this computer already. It isn't deleted: it is moved to a folder beside its \
                         own, with today's date in the name.",
                    ));
                }
                let info = info.clone();
                body.push(button("restore-now", "Restore", cx, move |this, cx| {
                    this.run_restore(Some(info.clone()), cx);
                }));
                body.push(cancel(cx));
                body
            }
        }
    }
}

/// Whether the server's folder holds anything.
fn occupied(here: &Here) -> bool {
    std::fs::read_dir(&here.data).is_ok_and(|mut entries| entries.next().is_some())
}
