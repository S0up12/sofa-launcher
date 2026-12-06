//! One remote-control websocket session: connect, wait for
//! `ms.channel.connect`, send keys, close.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream};

use super::protocol::{self, event};
use crate::error::{Result, TvError};

/// Pause after a key before closing; TVs may drop a key if the socket closes
/// at once (`samsungtvws` waits 1 s between keys).
const KEY_SETTLE: Duration = Duration::from_millis(500);

/// Why opening a channel failed.
#[derive(Debug)]
pub(crate) enum OpenError {
    /// TCP/TLS/websocket handshake failed or the socket closed before the TV
    /// answered: trying the other port makes sense.
    Transport(TvError),
    /// The TV answered and said no (or never answered the prompt): trying the
    /// other port would only show another prompt.
    Refused(TvError),
}

/// An accepted remote-control session.
pub(crate) struct Channel {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    /// Token from `ms.channel.connect`, if the TV issued one.
    pub(crate) token: Option<String>,
}

impl Channel {
    /// Connects to `url` and waits up to `accept_timeout` for `ms.channel.connect`.
    ///
    /// `secure` selects a TLS connector that accepts the TV's self-signed
    /// certificate and IP-address host name.
    pub(crate) async fn open(
        url: &str,
        secure: bool,
        connect_timeout: Duration,
        accept_timeout: Duration,
    ) -> std::result::Result<Self, OpenError> {
        let connector = if secure {
            let tls = native_tls::TlsConnector::builder()
                .danger_accept_invalid_certs(true)
                .danger_accept_invalid_hostnames(true)
                .build()
                .map_err(|e| OpenError::Transport(TvError::Tls(e.to_string())))?;
            Connector::NativeTls(tls)
        } else {
            Connector::Plain
        };
        let connect =
            tokio_tungstenite::connect_async_tls_with_config(url, None, true, Some(connector));
        let (ws, _response) = tokio::time::timeout(connect_timeout, connect)
            .await
            .map_err(|_| OpenError::Transport(TvError::Timeout("connecting the websocket")))?
            .map_err(|e| OpenError::Transport(e.into()))?;

        let mut channel = Channel { ws, token: None };
        channel.await_connect(accept_timeout).await?;
        Ok(channel)
    }

    /// Reads events until `ms.channel.connect`, a refusal, or the deadline.
    async fn await_connect(&mut self, timeout: Duration) -> std::result::Result<(), OpenError> {
        let deadline = Instant::now() + timeout;
        loop {
            let next = tokio::time::timeout_at(deadline, self.ws.next())
                .await
                .map_err(|_| {
                    OpenError::Refused(TvError::Timeout(
                        "waiting for ms.channel.connect (accept the prompt on the TV)",
                    ))
                })?;
            let text = match next {
                None => {
                    return Err(OpenError::Transport(TvError::WebSocket(
                        "closed before ms.channel.connect".into(),
                    )));
                }
                Some(Err(e)) => return Err(OpenError::Transport(e.into())),
                Some(Ok(Message::Text(t))) => t,
                Some(Ok(Message::Close(frame))) => {
                    return Err(OpenError::Transport(TvError::WebSocket(format!(
                        "closed before ms.channel.connect: {frame:?}"
                    ))));
                }
                // Pings are answered by tungstenite; binary frames are not part of the protocol.
                Some(Ok(_)) => continue,
            };
            let Some(ev) = protocol::parse_event(text.as_str()) else {
                continue;
            };
            match ev.name.as_str() {
                event::CONNECT => {
                    self.token = ev.token;
                    return Ok(());
                }
                event::UNAUTHORIZED => return Err(OpenError::Refused(TvError::Unauthorized)),
                event::TIMEOUT | event::ERROR => {
                    return Err(OpenError::Refused(TvError::Rejected {
                        event: ev.name,
                        detail: text.as_str().to_owned(),
                    }));
                }
                // ed.edenTV.update, ms.voiceApp.hide, ms.remote.touch*, ...
                _ => continue,
            }
        }
    }

    /// Whether the TV still answers on this session (a ping and its pong).
    pub(crate) async fn ping(&mut self, timeout: Duration) -> bool {
        let answered = async {
            self.ws.send(Message::Ping(Vec::new().into())).await.ok()?;
            loop {
                match self.ws.next().await?.ok()? {
                    Message::Pong(_) => return Some(()),
                    Message::Close(_) => return None,
                    _ => {}
                }
            }
        };
        matches!(tokio::time::timeout(timeout, answered).await, Ok(Some(())))
    }

    /// Sends one key click (e.g. `KEY_POWER`).
    pub(crate) async fn send_key(&mut self, key: &str) -> Result<()> {
        self.ws
            .send(Message::text(protocol::key_message(key)))
            .await?;
        Ok(())
    }

    /// Lets the last key land, then closes politely (errors ignored).
    pub(crate) async fn close(mut self, settle: bool) {
        if settle {
            tokio::time::sleep(KEY_SETTLE).await;
        }
        let _ = tokio::time::timeout(Duration::from_secs(1), self.ws.close(None)).await;
    }
}
