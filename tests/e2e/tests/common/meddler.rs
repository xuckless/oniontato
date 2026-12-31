//! Stands between one client and the server, as a server would that lies, loses answers or keeps old secrets around.

use std::sync::{Arc, Mutex};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use futures::{SinkExt as _, StreamExt as _};
use oniontato_protocol::{
    ClientFrame, Event, Events, InviteLink, ServerFrame, WS_PATH, prost::Message as _,
    server_frame::Body,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::broadcast,
    task::JoinHandle,
};
use tokio_tungstenite::{accept_async, connect_async, tungstenite::Message};

const LINK: &str = "oniontato://join/";

pub enum Verdict {
    Pass,
    Drop,
    /// The frame is lost and the connection with it.
    Cut,
}

type Filter = Box<dyn FnMut(&mut ServerFrame) -> Verdict + Send>;
type Change = Box<dyn FnMut(&mut ClientFrame) + Send>;

pub struct Proxy {
    address: String,
    filter: Arc<Mutex<Filter>>,
    change: Arc<Mutex<Change>>,
    extra: broadcast::Sender<ServerFrame>,
    task: JoinHandle<()>,
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Proxy {
    /// Everything passes until [`Proxy::filter`].
    pub async fn start(server: &super::Server) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let server = server.app.cfg.listen.clone();
        let filter: Arc<Mutex<Filter>> = Arc::new(Mutex::new(Box::new(|_| Verdict::Pass)));
        let change: Arc<Mutex<Change>> = Arc::new(Mutex::new(Box::new(|_| {})));
        let changing = change.clone();
        let (extra, _) = broadcast::channel(16);
        let (judge, injected) = (filter.clone(), extra.clone());
        let task = tokio::spawn(async move {
            loop {
                let (socket, _) = listener.accept().await.unwrap();
                let (server, judge, injected) =
                    (server.clone(), judge.clone(), injected.subscribe());
                let change = changing.clone();
                // Either side going away ends both.
                tokio::spawn(async move {
                    let _ = between(socket, &server, judge, change, injected).await;
                });
            }
        });
        Self {
            address,
            filter,
            change,
            extra,
            task,
        }
    }

    /// The same invite, leading here.
    pub fn through(&self, link: &str) -> String {
        let bytes = URL_SAFE_NO_PAD
            .decode(link.strip_prefix(LINK).unwrap())
            .unwrap();
        let mut invite = InviteLink::decode(bytes.as_slice()).unwrap();
        invite.addresses = vec![self.address.clone()];
        format!("{LINK}{}", URL_SAFE_NO_PAD.encode(invite.encode_to_vec()))
    }

    /// Judges, and may change, every frame from the server from now on.
    pub fn filter(&self, filter: impl FnMut(&mut ServerFrame) -> Verdict + Send + 'static) {
        *self.filter.lock().unwrap() = Box::new(filter);
    }

    /// Changes every frame from the client from now on.
    pub fn change(&self, change: impl FnMut(&mut ClientFrame) + Send + 'static) {
        *self.change.lock().unwrap() = Box::new(change);
    }

    /// Pushes an event to the client as if the server had.
    pub fn inject(&self, event: Event) {
        let events = Events {
            events: vec![event],
        };
        let frame = ServerFrame {
            request_id: 0,
            body: Some(Body::Events(events)),
        };
        self.extra.send(frame).unwrap();
    }
}

/// The socket's frames are judged; everything else, such as a file's chunks, goes through untouched.
async fn between(
    mut socket: TcpStream,
    server: &str,
    judge: Arc<Mutex<Filter>>,
    change: Arc<Mutex<Change>>,
    mut injected: broadcast::Receiver<ServerFrame>,
) -> Result<(), tokio_tungstenite::tungstenite::Error> {
    let wanted = format!("GET {WS_PATH} ");
    let mut start = vec![0; wanted.len()];
    while socket.peek(&mut start).await? < start.len() {
        tokio::task::yield_now().await;
    }
    if start != wanted.as_bytes() {
        let mut server = TcpStream::connect(server).await?;
        tokio::io::copy_bidirectional(&mut socket, &mut server).await?;
        return Ok(());
    }
    let mut client = accept_async(socket).await?;
    let (mut server, _) = connect_async(format!("ws://{server}{WS_PATH}")).await?;
    loop {
        tokio::select! {
            Some(up) = client.next() => {
                let mut up = up?;
                if let Message::Binary(bytes) = &up {
                    let mut frame = ClientFrame::decode(bytes.clone()).unwrap();
                    (change.lock().unwrap())(&mut frame);
                    up = Message::Binary(frame.encode_to_vec().into());
                }
                server.send(up).await?;
            }
            Ok(frame) = injected.recv() => client.send(Message::Binary(frame.encode_to_vec().into())).await?,
            Some(down) = server.next() => {
                let Message::Binary(bytes) = down? else { continue };
                let mut frame = ServerFrame::decode(bytes).unwrap();
                let verdict = (judge.lock().unwrap())(&mut frame);
                match verdict {
                    Verdict::Pass => client.send(Message::Binary(frame.encode_to_vec().into())).await?,
                    Verdict::Drop => {}
                    Verdict::Cut => return Ok(()),
                }
            }
            else => return Ok(()),
        }
    }
}

/// The events a frame pushes, if it does.
pub fn events(frame: &mut ServerFrame) -> &mut [Event] {
    match &mut frame.body {
        Some(Body::Events(pushed)) => &mut pushed.events,
        _ => &mut [],
    }
}
