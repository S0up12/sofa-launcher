//! Error type shared by every TV backend.

/// Result alias for this crate.
pub type Result<T> = std::result::Result<T, TvError>;

/// Everything that can go wrong while talking to a TV.
#[derive(Debug, thiserror::Error)]
pub enum TvError {
    /// The MAC address string could not be parsed.
    #[error("invalid MAC address {0:?}: expected 6 hex bytes like AA:BB:CC:DD:EE:FF")]
    InvalidMac(String),

    /// Socket-level failure (connect, read, write, UDP send).
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// The TV answered HTTP with something we could not use.
    #[error("HTTP error: {0}")]
    Http(String),

    /// The TV sent JSON we could not parse.
    #[error("invalid JSON from TV: {0}")]
    Json(#[from] serde_json::Error),

    /// TLS setup failed (building the connector).
    #[error("TLS error: {0}")]
    Tls(String),

    /// The websocket could not be opened or broke while in use.
    #[error("websocket error: {0}")]
    WebSocket(String),

    /// The TV refused the connection (`ms.channel.unauthorized`): the user
    /// pressed Deny, or the TV's device list blocks this app name.
    #[error("TV refused access (denied on the TV or blocked in its device list)")]
    Unauthorized,

    /// The TV sent an event we did not expect while connecting (for example `ms.error`).
    #[error("TV rejected the connection with event {event:?}: {detail}")]
    Rejected {
        /// The event name, for example `ms.error` or `ms.channel.timeOut`.
        event: String,
        /// The raw message, for logs.
        detail: String,
    },

    /// A step did not finish in time.
    #[error("timed out while {0}")]
    Timeout(&'static str),

    /// Wake-on-LAN was sent but the TV never reported itself as on.
    #[error(
        "TV did not turn on after Wake-on-LAN (check 'Power On with Mobile' / network standby and the MAC)"
    )]
    WakeTimeout,

    /// The backend exists only as a placeholder.
    #[error("not supported: {0}")]
    Unsupported(&'static str),
}

impl From<tokio_tungstenite::tungstenite::Error> for TvError {
    fn from(e: tokio_tungstenite::tungstenite::Error) -> Self {
        TvError::WebSocket(e.to_string())
    }
}
