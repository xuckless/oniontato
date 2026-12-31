//! Events wait here for each device until it acknowledges them. They leave in `event_id` order.

use std::sync::Arc;

use oniontato_protocol::prost::Message as _;
use oniontato_protocol::{self as protocol, AckEvents, Event, event, server_frame};
use rusqlite::{Connection, params};
use tokio::sync::{Mutex, mpsc};

use crate::app::{App, Outbound};
use crate::session::Session;
use crate::{Error, Reply, keys};

/// Held from storing events until they are pushed, so that no later event overtakes an earlier one.
static ORDER: Mutex<()> = Mutex::const_new(());

/// The size above which a backlog is split into another frame.
const BATCH_BYTES: usize = 512 * 1024;

/// One event for some devices.
pub(crate) struct Post {
    pub devices: Vec<[u8; 32]>,
    pub event: Event,
}

fn push(app: &App, device: &[u8; 32], events: Vec<Event>) {
    app.registry.push_device(
        device,
        server_frame::Body::Events(protocol::Events { events }),
    );
}

/// One transaction that may also post events: they are stored with the change and pushed once it holds.
pub(crate) async fn commit<T: Send + 'static>(
    app: &App,
    change: impl FnOnce(&Connection) -> Result<(T, Vec<Post>), Error> + Send + 'static,
) -> Result<T, Error> {
    let _order = ORDER.lock().await;
    let now = app.now();
    let (value, stored) = app
        .db
        .write(move |c| {
            let (value, posts) = change(c)?;
            let mut insert = c.prepare_cached(
                "INSERT INTO mailbox (device_id, created_at, conversation_id, seq, event) VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            let mut stored = Vec::new();
            for post in posts {
                let bytes = post.event.encode_to_vec();
                for device in post.devices {
                    // `removed_seq` names a message; it isn't one.
                    let seq = match post.event.body {
                        Some(event::Body::MlsMessage(_) | event::Body::Readable(_)) => {
                            post.event.seq.cast_signed()
                        }
                        Some(event::Body::MlsCommit(_) | event::Body::MlsWelcome(_)) => -1,
                        _ => 0,
                    };
                    insert.execute(params![
                        device,
                        now,
                        post.event.conversation_id.as_ref(),
                        seq,
                        bytes
                    ])?;
                    let mut event = post.event.clone();
                    event.event_id = c.last_insert_rowid().cast_unsigned();
                    stored.push((device, event));
                }
            }
            Ok((value, stored))
        })
        .await?;
    for (device, event) in stored {
        push(app, &device, vec![event]);
    }
    Ok(value)
}

pub async fn deliver(app: &App, devices: &[[u8; 32]], event: Event) -> Result<(), Error> {
    let post = Post {
        devices: devices.to_vec(),
        event,
    };
    commit(app, move |_| Ok(((), vec![post]))).await
}

/// Registers a signed-in socket and sends it what waits for its device, before anything newer.
pub(crate) async fn connect(
    app: &Arc<App>,
    org: [u8; 16],
    user: [u8; 16],
    device: [u8; 32],
    tx: mpsc::Sender<Outbound>,
) -> u64 {
    let _order = ORDER.lock().await;
    let id = app.registry.add(org, user, device, tx);
    let waiting = app
        .db
        .read(move |c| {
            let mut statement =
                c.prepare("SELECT id, event FROM mailbox WHERE device_id = ?1 ORDER BY id")?;
            let rows = statement.query_map([device], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?))
            })?;
            rows.map(|row| {
                let (id, bytes) = row?;
                let mut event = Event::decode(bytes.as_slice()).map_err(Error::internal)?;
                event.event_id = id.cast_unsigned();
                Ok((bytes.len(), event))
            })
            .collect::<Result<Vec<_>, Error>>()
        })
        .await;
    match waiting {
        Ok(waiting) => {
            let (mut batch, mut size) = (Vec::new(), 0);
            for (bytes, event) in waiting {
                if size + bytes > BATCH_BYTES && !batch.is_empty() {
                    push(app, &device, std::mem::take(&mut batch));
                    size = 0;
                }
                size += bytes;
                batch.push(event);
            }
            if !batch.is_empty() {
                push(app, &device, batch);
            }
        }
        Err(error) => log::error!("{error}"),
    }
    if let Err(error) = keys::check(app, device).await {
        log::error!("{error}");
    }
    id
}

pub async fn ack_events(app: &Arc<App>, s: &Session, req: AckEvents) -> Reply {
    let (device, up_to) = (s.device, i64::try_from(req.up_to).unwrap_or(i64::MAX));
    app.db
        .write(move |c| {
            c.execute(
                "DELETE FROM mailbox WHERE device_id = ?1 AND id <= ?2",
                params![device, up_to],
            )?;
            Ok(())
        })
        .await?;
    Ok(server_frame::Body::Ack(protocol::Ack {}))
}
