//! The server's log while real people use it: our own lines hold nothing that needs masking, and what is planted
//! never shows.

mod common;

use common::{Seat, Server};
use oniontato_admin_api::{Ack, LogLevel, LogLines};
use oniontato_server::{admin, logs};
use reqwest::Method;

#[tokio::test]
async fn our_lines_need_no_masking_and_planted_secrets_never_appear() {
    // Before the server: the first logger stays.
    logs::init("debug", env_logger::Target::Stderr);
    let server = Server::start().await;
    let invite = server.org("home").await;
    let [ann, ben] = Seat::org_from(&server, invite.clone(), ["ann", "ben"]).await;
    let direct = ann.direct("ben").await;
    ann.person.say(ann.account, direct, "secret-words");
    ben.enters(direct).await;

    let lines: LogLines = server.admin(Method::GET, "logs", Ack {}).await;
    let ours = lines.lines.iter().filter(|line| {
        ["oniontato_server", "oniontato_tunnel"]
            .iter()
            .any(|ours| line.target.starts_with(ours))
    });
    let mut heard = 0;
    for line in ours.filter(|line| line.level != "debug") {
        heard += 1;
        for masked in ["[address]", "[secret]", "secret-words"] {
            assert!(
                !line.text.contains(masked),
                "{}: {}",
                line.target,
                line.text
            );
        }
    }
    assert!(heard > 0, "{lines:?}");

    let token = admin::token(server.dir.path()).unwrap();
    let code = invite.strip_prefix("oniontato://join/").unwrap();
    log::info!(target: "oniontato_server::test", "planted {invite} and {token}");
    let after: LogLines = server
        .admin(
            Method::GET,
            &format!("logs?since={}", lines.lines.len()),
            Ack {},
        )
        .await;
    let planted = after.lines.iter().find(|l| l.text.starts_with("planted"));
    assert_eq!(
        planted.map(|l| l.text.as_str()),
        Some("planted oniontato://join/[secret] and [secret]")
    );
    for line in lines.lines.iter().chain(&after.lines) {
        assert!(!line.text.contains(code) && !line.text.contains(&token));
    }

    let level = LogLevel {
        level: "warn".into(),
    };
    let _: LogLevel = server.admin(Method::PUT, "log-level", level).await;
    let now: LogLines = server.admin(Method::GET, "logs", Ack {}).await;
    assert_eq!(now.level, "warn");
}
