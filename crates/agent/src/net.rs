//! Opening HTTPS connections, never waiting long for a host that does not answer.

use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use anyhow::Result;
use native_tls::{TlsConnector, TlsStream};

const CONNECT: Duration = Duration::from_secs(5);

/// A TLS connection to `host`; each read and write on it takes at most `timeout`.
pub fn tls(host: &str, timeout: Duration) -> Result<TlsStream<TcpStream>> {
    let tcp = connect((host, 443).to_socket_addrs()?)?;
    tcp.set_read_timeout(Some(timeout))?;
    tcp.set_write_timeout(Some(timeout))?;
    Ok(TlsConnector::new()?.connect(host, tcp)?)
}

/// The first address that answers: a dead one costs [`CONNECT`], not Windows' own 21 s.
fn connect(addrs: impl Iterator<Item = SocketAddr>) -> std::io::Result<TcpStream> {
    let mut last = std::io::Error::other("no address for the host");
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, CONNECT) {
            Ok(tcp) => return Ok(tcp),
            Err(e) => last = e,
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_skips_a_dead_address() {
        let live = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let live = live.local_addr().map(|a| (a, live)).unwrap();
        // Port 1 on localhost: nothing listens.
        let dead: SocketAddr = "127.0.0.1:1".parse().unwrap();
        assert!(connect([dead, live.0].into_iter()).is_ok());
        assert!(connect([dead].into_iter()).is_err());
        assert!(connect(std::iter::empty()).is_err());
    }
}
