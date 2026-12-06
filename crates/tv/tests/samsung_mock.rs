//! End-to-end tests of `SamsungTv` against local mock servers (127.0.0.1 only).
//! No real TV, no Wake-on-LAN.

use std::net::Ipv4Addr;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use sofa_tv::samsung::{SamsungPorts, SamsungTv};
use sofa_tv::{PowerState, TvError};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

const CONNECT_WITH_TOKEN: &str =
    r#"{"data":{"clients":[],"id":"abc","token":"98765432"},"event":"ms.channel.connect"}"#;
const CONNECT_NO_TOKEN: &str = r#"{"data":{"clients":[],"id":"abc"},"event":"ms.channel.connect"}"#;
const UNAUTHORIZED: &str = r#"{"event":"ms.channel.unauthorized"}"#;

async fn listener() -> (TcpListener, u16) {
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = l.local_addr().unwrap().port();
    (l, port)
}

/// Accepts TCP and closes at once: stands in for "port 8002 has no TLS".
async fn dropping_server() -> u16 {
    let (l, port) = listener().await;
    tokio::spawn(async move {
        while let Ok((sock, _)) = l.accept().await {
            drop(sock);
        }
    });
    port
}

/// Answers every request with `200` and `body`.
async fn rest_server(body: String) -> u16 {
    let (l, port) = listener().await;
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = l.accept().await {
            let mut buf = vec![0; 2048];
            let _ = sock.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });
    port
}

/// One-shot mock TV websocket: reports the request URI, sends a noise event
/// and `greeting`, then forwards every text frame it receives.
async fn ws_server(greeting: &'static str) -> (u16, mpsc::UnboundedReceiver<String>) {
    let (l, port) = listener().await;
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let (sock, _) = l.accept().await.unwrap();
        let uri_tx = tx.clone();
        // The Err type is fixed by tungstenite's `Callback` trait.
        #[allow(clippy::result_large_err)]
        let callback = move |req: &Request, resp: Response| {
            let _ = uri_tx.send(req.uri().to_string());
            Ok(resp)
        };
        let mut ws = tokio_tungstenite::accept_hdr_async(sock, callback)
            .await
            .unwrap();
        ws.send(Message::text(r#"{"event":"ed.edenTV.update","data":{}}"#))
            .await
            .unwrap();
        ws.send(Message::text(greeting)).await.unwrap();
        while let Some(Ok(msg)) = ws.next().await {
            if let Message::Text(t) = msg {
                let _ = tx.send(t.as_str().to_owned());
            }
        }
    });
    (port, rx)
}

fn tv(ports: SamsungPorts) -> SamsungTv {
    let mut tv = SamsungTv::new(Ipv4Addr::LOCALHOST, "AA:BB:CC:DD:EE:FF".parse().unwrap());
    tv.ports = ports;
    tv.timeouts.accept = Duration::from_secs(5);
    tv.timeouts.pair = Duration::from_secs(5);
    tv
}

async fn recv(rx: &mut mpsc::UnboundedReceiver<String>) -> String {
    tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("mock server timed out")
        .expect("mock server channel closed")
}

fn assert_key_power(msg: &str) {
    let v: Value = serde_json::from_str(msg).unwrap();
    assert_eq!(v["method"], "ms.remote.control");
    assert_eq!(v["params"]["Cmd"], "Click");
    assert_eq!(v["params"]["DataOfCmd"], "KEY_POWER");
    assert_eq!(v["params"]["TypeOfRemote"], "SendRemoteKey");
}

#[tokio::test]
async fn send_key_falls_back_to_plain_ws_and_delivers_key_power() {
    let wss = dropping_server().await;
    let (ws, mut rx) = ws_server(CONNECT_NO_TOKEN).await;
    let mut tv = tv(SamsungPorts { rest: wss, ws, wss });

    tv.send_key("KEY_POWER").await.unwrap();

    let uri = recv(&mut rx).await;
    assert_eq!(
        uri,
        "/api/v2/channels/samsung.remote.control?name=c29mYQ%3D%3D"
    );
    assert_key_power(&recv(&mut rx).await);
    assert_eq!(tv.token(), None);
}

#[tokio::test]
async fn pair_returns_and_stores_token() {
    let wss = dropping_server().await;
    let (ws, _rx) = ws_server(CONNECT_WITH_TOKEN).await;
    let mut tv = tv(SamsungPorts { rest: wss, ws, wss });

    let token = tv.pair().await.unwrap();
    assert_eq!(token.as_deref(), Some("98765432"));
    assert_eq!(tv.token(), Some("98765432"));
}

#[tokio::test]
async fn unauthorized_is_an_error() {
    let wss = dropping_server().await;
    let (ws, _rx) = ws_server(UNAUTHORIZED).await;
    let mut tv = tv(SamsungPorts { rest: wss, ws, wss });

    let err = tv.send_key("KEY_POWER").await.unwrap_err();
    assert!(matches!(err, TvError::Unauthorized), "{err:?}");
}

#[tokio::test]
async fn power_off_when_on_sends_key_power() {
    let wss = dropping_server().await;
    let rest = rest_server(r#"{"device":{"PowerState":"on","modelName":"X"}}"#.into()).await;
    let (ws, mut rx) = ws_server(CONNECT_NO_TOKEN).await;
    let mut tv = tv(SamsungPorts { rest, ws, wss });

    assert_eq!(tv.power_state().await, PowerState::On);
    assert!(tv.power_off().await.unwrap());
    let _uri = recv(&mut rx).await;
    assert_key_power(&recv(&mut rx).await);
}

#[tokio::test]
async fn power_off_uses_the_session_kept_warm() {
    let wss = dropping_server().await;
    let rest = rest_server(r#"{"device":{"PowerState":"on"}}"#.into()).await;
    // Accepts one session only: a second connect would fail.
    let (ws, mut rx) = ws_server(CONNECT_NO_TOKEN).await;
    let mut tv = tv(SamsungPorts { rest, ws, wss });

    assert!(tv.keep_warm().await.unwrap());
    // The ping on the open session is answered.
    assert!(tv.keep_warm().await.unwrap());
    assert!(tv.power_off().await.unwrap());
    let _uri = recv(&mut rx).await;
    assert_key_power(&recv(&mut rx).await);
}

#[tokio::test]
async fn nothing_is_kept_warm_for_a_tv_that_is_not_on() {
    let dead = dropping_server().await;
    let rest = rest_server(r#"{"device":{"PowerState":"standby"}}"#.into()).await;
    let mut tv = tv(SamsungPorts {
        rest,
        ws: dead,
        wss: dead,
    });

    assert!(!tv.keep_warm().await.unwrap());
}

#[tokio::test]
async fn power_off_in_standby_does_nothing() {
    let dead = dropping_server().await;
    let rest = rest_server(r#"{"device":{"PowerState":"standby"}}"#.into()).await;
    let mut tv = tv(SamsungPorts {
        rest,
        ws: dead,
        wss: dead,
    });

    assert_eq!(tv.power_state().await, PowerState::Standby);
    assert!(!tv.power_off().await.unwrap());
}

#[tokio::test]
async fn power_on_when_already_on_does_nothing() {
    // 2017-style answer: no PowerState, answering means on. No WOL is sent.
    let dead = dropping_server().await;
    let rest =
        rest_server(r#"{"device":{"modelName":"UE55MU6179","model":"17_KANTM_UHD"}}"#.into()).await;
    let mut tv = tv(SamsungPorts {
        rest,
        ws: dead,
        wss: dead,
    });

    let info = tv.info().await.unwrap().unwrap();
    assert_eq!(info.model_year(), Some(2017));
    assert!(!tv.power_on(&[Ipv4Addr::LOCALHOST]).await.unwrap());
}

#[tokio::test]
async fn garbage_rest_answer_counts_as_unreachable() {
    let dead = dropping_server().await;
    let mut tv = tv(SamsungPorts {
        rest: dead,
        ws: dead,
        wss: dead,
    });

    assert_eq!(tv.power_state().await, PowerState::Unreachable);
    // Never toggles on a guess.
    assert!(!tv.power_off().await.unwrap());
}

#[tokio::test]
async fn wol_send_errors_do_not_abort_power_on() {
    // 0.0.0.0 is not a valid UDP destination on Windows, so every WOL send fails (like a
    // NIC without an address right after resume). power_on must keep polling until the
    // wake deadline instead of returning the I/O error. Nothing leaves this machine.
    let unspecified = [Ipv4Addr::UNSPECIFIED];
    let mac = "AA:BB:CC:DD:EE:FF".parse().unwrap();
    assert!(sofa_tv::wol::send(mac, &unspecified).await.is_err());

    let dead = dropping_server().await;
    let mut tv = tv(SamsungPorts {
        rest: dead,
        ws: dead,
        wss: dead,
    });
    tv.timeouts.wake = Duration::from_millis(600);
    tv.timeouts.poll = Duration::from_millis(100);

    let start = std::time::Instant::now();
    let err = tv.power_on(&unspecified).await.unwrap_err();
    assert!(matches!(err, TvError::WakeTimeout), "{err:?}");
    assert!(start.elapsed() >= Duration::from_millis(600));
}

#[tokio::test]
async fn power_off_sends_on_the_open_session_when_the_state_check_fails() {
    let wss = dropping_server().await;
    let (l, rest) = listener().await;
    // Answers one state check, then is gone: the network going down at sleep.
    tokio::spawn(async move {
        let (mut sock, _) = l.accept().await.unwrap();
        drop(l);
        let _ = sock.read(&mut [0; 2048]).await;
        let body = r#"{"device":{"PowerState":"on"}}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let _ = sock.write_all(resp.as_bytes()).await;
    });
    let (ws, mut rx) = ws_server(CONNECT_NO_TOKEN).await;
    let mut tv = tv(SamsungPorts { rest, ws, wss });

    assert!(tv.keep_warm().await.unwrap());
    assert!(tv.power_off().await.unwrap());
    let _uri = recv(&mut rx).await;
    assert_key_power(&recv(&mut rx).await);
}
