//! One's own account: taking a copy of what the server holds about it.

use std::path::Path;

use oniontato_protocol::{self as protocol, client_frame, prost::Message as _};

use crate::{
    ctx::{Ctx, Error, reply},
    event::Event,
};

/// Writes the server's `AccountData`, as protobuf, to the file the person chose.
pub(crate) async fn export(ctx: &Ctx, path: &Path) -> Result<(), Error> {
    let body = client_frame::Body::ExportAccount(protocol::ExportAccount {});
    let data = reply!(ctx.conn.request(body).await?, AccountData)?;
    tokio::fs::write(path, data.encode_to_vec()).await?;
    ctx.emit.send(Event::Notice {
        text: "A copy of your account data was saved.".to_owned(),
        problem: false,
    });
    Ok(())
}
