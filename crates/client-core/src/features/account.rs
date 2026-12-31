//! One's own account: taking a copy of what the server holds about it.

use std::path::Path;

use oniontato_protocol::{self as protocol, client_frame, prost::Message as _};

use crate::{
    ctx::{Ctx, Error, reply},
    event::Event,
};

/// Writes the server's `AccountData`, as protobuf, to the file the person chose.
pub(crate) async fn export(ctx: &Ctx, path: &Path) -> Result<(), Error> {
    // The pages, encoded one after another, are one `AccountData`.
    let (mut all, mut skip) = (Vec::new(), 0);
    loop {
        let body = client_frame::Body::ExportAccount(protocol::ExportAccount { skip });
        let mut page = reply!(ctx.conn.request(body).await?, AccountData)?;
        let records = page.devices.len()
            + page.conversations.len()
            + page.files.len()
            + page.readable_messages.len()
            + page.access_log.len()
            + page.access_log.len()
            + page.waiting_devices.len()
            + page.reactions.len()
            + page.reports.len();
        let more = std::mem::take(&mut page.more);
        all.extend(page.encode_to_vec());
        if !more {
            break;
        }
        if records == 0 {
            return Err(Error::Protocol);
        }
        skip += records as u64;
    }
    tokio::fs::write(path, all).await?;
    ctx.emit.send(Event::Notice {
        text: "A copy of your account data was saved.".to_owned(),
        problem: false,
    });
    Ok(())
}
