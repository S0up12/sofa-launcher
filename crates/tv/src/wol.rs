//! Wake-on-LAN sender.
//!
//! The TV only reacts if its network chip stays powered in standby. On Samsung
//! 2017 (M/MU/Q "M" generation) sets that is *Settings > General > Network >
//! Expert Settings > Power On with Mobile* (older menus: "Samsung Instant On" /
//! network standby). A wired connection is the reliable case; Wi-Fi wake works
//! only on some models and firmware.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::Duration;

use tokio::net::UdpSocket;

use crate::error::{Result, TvError};
use crate::mac::MacAddr;

pub use adapters::ipv4_unicast;

/// UDP ports the magic packet goes to (discard and echo, both common).
pub const WOL_PORTS: [u16; 2] = [9, 7];

/// How many times each packet is repeated (UDP is lossy, NICs wake slowly).
pub const REPEATS: usize = 3;

/// Gap between repeats.
const REPEAT_GAP: Duration = Duration::from_millis(100);

/// Where to send the magic packet for a TV at `tv_ip`: the directed broadcast of the
/// local subnet that contains it (see [`subnet_broadcast_for`], falling back to the /24
/// [`guess_broadcast`]) and the limited broadcast `255.255.255.255`.
///
/// The directed broadcast leaves through the right adapter on a multi-NIC PC; the
/// limited one covers a wrong prefix guess. Queries the adapters, so call it close to
/// the wake (addresses change after resume / DHCP).
pub fn targets_for(tv_ip: Ipv4Addr) -> Vec<Ipv4Addr> {
    let directed = subnet_broadcast_for(tv_ip).unwrap_or_else(|| guess_broadcast(tv_ip));
    let mut targets = vec![directed];
    if directed != Ipv4Addr::BROADCAST {
        targets.push(Ipv4Addr::BROADCAST);
    }
    targets
}

/// Sends the magic packet for `mac` to every address in `targets` on ports 9 and 7,
/// [`REPEATS`] times.
///
/// Best effort: a failing target does not stop the others. Errors only if not a single
/// packet went out (e.g. no network right after resume), so the caller can retry.
pub async fn send(mac: MacAddr, targets: &[Ipv4Addr]) -> Result<()> {
    let packet = mac.magic_packet();
    let socket = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)).await?;
    socket.set_broadcast(true)?;
    let mut sent = false;
    let mut last_err = None;
    for round in 0..REPEATS {
        if round > 0 {
            tokio::time::sleep(REPEAT_GAP).await;
        }
        for &target in targets {
            for port in WOL_PORTS {
                match socket
                    .send_to(&packet, SocketAddrV4::new(target, port))
                    .await
                {
                    Ok(_) => sent = true,
                    Err(e) => last_err = Some(e),
                }
            }
        }
    }
    match (sent, last_err) {
        (true, _) => Ok(()),
        (false, Some(e)) => Err(TvError::Io(e)),
        (false, None) => Err(TvError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "no Wake-on-LAN target",
        ))),
    }
}

/// Guesses the subnet broadcast for `ip` assuming a /24 home network
/// (`192.168.1.42` → `192.168.1.255`).
pub fn guess_broadcast(ip: Ipv4Addr) -> Ipv4Addr {
    directed_broadcast(ip, 24)
}

/// Directed broadcast of `ip`'s subnet with a `prefix_len`-bit mask
/// (`10.0.5.7/16` → `10.0.255.255`). Prefixes over 32 count as 32.
pub fn directed_broadcast(ip: Ipv4Addr, prefix_len: u8) -> Ipv4Addr {
    Ipv4Addr::from(u32::from(ip) | !mask(prefix_len))
}

/// Whether `a` and `b` share the first `prefix_len` bits.
pub fn same_subnet(a: Ipv4Addr, b: Ipv4Addr, prefix_len: u8) -> bool {
    let m = mask(prefix_len);
    u32::from(a) & m == u32::from(b) & m
}

/// Among local `(address, prefix length)` pairs, the directed broadcast of the most
/// specific subnet that contains `target`. Ignores /0 and /32 (no usable subnet).
pub fn pick_broadcast(target: Ipv4Addr, local: &[(Ipv4Addr, u8)]) -> Option<Ipv4Addr> {
    local
        .iter()
        .filter(|(_, len)| (1..32).contains(len))
        .filter(|(addr, len)| same_subnet(*addr, target, *len))
        .max_by_key(|(_, len)| *len)
        .map(|(addr, len)| directed_broadcast(*addr, *len))
}

/// The directed broadcast of the local adapter subnet containing `target`, if any
/// adapter that is up has one.
pub fn subnet_broadcast_for(target: Ipv4Addr) -> Option<Ipv4Addr> {
    pick_broadcast(target, &adapters::ipv4_unicast())
}

fn mask(prefix_len: u8) -> u32 {
    match prefix_len {
        0 => 0,
        n => u32::MAX << (32 - u32::from(n.min(32))),
    }
}

/// Local IPv4 addresses via `GetAdaptersAddresses`.
mod adapters {
    use std::net::Ipv4Addr;

    use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS};
    use windows::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
        GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};

    /// `(address, on-link prefix length)` of every IPv4 unicast address on an adapter
    /// that is up. Empty on any error.
    pub fn ipv4_unicast() -> Vec<(Ipv4Addr, u8)> {
        let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        let mut size: u32 = 16 * 1024;
        // u64 storage keeps the buffer aligned for IP_ADAPTER_ADDRESSES_LH.
        let mut buf: Vec<u64> = Vec::new();
        for _ in 0..3 {
            buf.resize((size as usize).div_ceil(8), 0);
            let head = buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
            // SAFETY: `buf` is writable for `size` bytes and suitably aligned.
            let code = unsafe {
                GetAdaptersAddresses(u32::from(AF_INET.0), flags, None, Some(head), &mut size)
            };
            if code == ERROR_SUCCESS.0 {
                // SAFETY: on success the buffer holds a valid adapter list.
                return unsafe { collect(head) };
            }
            if code != ERROR_BUFFER_OVERFLOW.0 {
                return Vec::new();
            }
        }
        Vec::new()
    }

    /// SAFETY: `head` must point at a list filled in by a successful
    /// `GetAdaptersAddresses` call whose buffer outlives this call.
    unsafe fn collect(head: *const IP_ADAPTER_ADDRESSES_LH) -> Vec<(Ipv4Addr, u8)> {
        let mut out = Vec::new();
        let mut adapter = head;
        // SAFETY: per function contract; every pointer comes from the API's list.
        unsafe {
            while let Some(a) = adapter.as_ref() {
                if a.OperStatus == IfOperStatusUp {
                    let mut unicast = a.FirstUnicastAddress.cast_const();
                    while let Some(u) = unicast.as_ref() {
                        let sa = u.Address.lpSockaddr;
                        if !sa.is_null()
                            && (*sa).sa_family == AF_INET
                            && u.Address.iSockaddrLength as usize >= size_of::<SOCKADDR_IN>()
                        {
                            let sin = sa.cast::<SOCKADDR_IN>().read_unaligned();
                            // S_addr is in network byte order: its memory bytes are the octets.
                            let ip = Ipv4Addr::from(sin.sin_addr.S_un.S_addr.to_ne_bytes());
                            out.push((ip, u.OnLinkPrefixLength));
                        }
                        unicast = u.Next.cast_const();
                    }
                }
                adapter = a.Next.cast_const();
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> Ipv4Addr {
        s.parse().unwrap()
    }

    #[test]
    fn broadcast_guess_is_slash_24() {
        assert_eq!(guess_broadcast(ip("192.168.1.42")), ip("192.168.1.255"));
    }

    #[test]
    fn prefix_to_broadcast() {
        assert_eq!(directed_broadcast(ip("10.0.5.7"), 16), ip("10.0.255.255"));
        assert_eq!(
            directed_broadcast(ip("192.168.0.20"), 23),
            ip("192.168.1.255")
        );
        assert_eq!(directed_broadcast(ip("172.16.4.9"), 22), ip("172.16.7.255"));
        assert_eq!(directed_broadcast(ip("10.1.2.3"), 8), ip("10.255.255.255"));
        assert_eq!(directed_broadcast(ip("10.1.2.3"), 32), ip("10.1.2.3"));
        assert_eq!(directed_broadcast(ip("10.1.2.3"), 40), ip("10.1.2.3"));
        assert_eq!(directed_broadcast(ip("10.1.2.3"), 0), Ipv4Addr::BROADCAST);
    }

    #[test]
    fn subnet_membership() {
        assert!(same_subnet(ip("192.168.0.20"), ip("192.168.1.50"), 23));
        assert!(!same_subnet(ip("192.168.0.20"), ip("192.168.1.50"), 24));
        assert!(same_subnet(ip("1.2.3.4"), ip("9.9.9.9"), 0));
    }

    #[test]
    fn picks_most_specific_adapter_containing_tv() {
        let local = [
            (ip("127.0.0.1"), 8),
            (ip("10.0.0.5"), 8),
            (ip("10.20.0.5"), 16),
            (ip("192.168.0.20"), 23),
            (ip("169.254.3.3"), 32),
        ];
        assert_eq!(
            pick_broadcast(ip("10.20.7.7"), &local),
            Some(ip("10.20.255.255"))
        );
        assert_eq!(
            pick_broadcast(ip("10.9.9.9"), &local),
            Some(ip("10.255.255.255"))
        );
        assert_eq!(
            pick_broadcast(ip("192.168.1.50"), &local),
            Some(ip("192.168.1.255"))
        );
        assert_eq!(pick_broadcast(ip("172.16.0.1"), &local), None);
        // /32 and /0 are not subnets to broadcast on.
        assert_eq!(pick_broadcast(ip("169.254.3.3"), &local[4..]), None);
        assert_eq!(pick_broadcast(ip("8.8.8.8"), &[(ip("1.1.1.1"), 0)]), None);
    }

    #[test]
    fn targets_end_with_limited_broadcast() {
        // Read-only adapter query; the directed part depends on this machine.
        let targets = targets_for(ip("192.0.2.10"));
        assert_eq!(targets.last(), Some(&Ipv4Addr::BROADCAST));
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0], ip("192.0.2.255"));
    }

    #[test]
    fn adapter_query_does_not_panic() {
        for (addr, len) in adapters::ipv4_unicast() {
            assert!(len <= 32, "{addr}/{len}");
        }
    }
}
