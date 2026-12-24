//! First-run setup (the launcher's Setup screens): find and pair a TV, store the
//! SteamGridDB key, tell whether the lock-screen PIN pad is installed, open Windows
//! Settings pages. Slow work runs off the dispatcher and answers with
//! [`AgentEvent::Setup`].

use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use sofa_core::i18n::tr;
use sofa_core::ipc::{FoundTv, Secret, WindowsPage};
use sofa_core::settings::{TvBrand, TvSettings};
use sofa_tv::{DeviceInfo, MacAddr, SamsungTv};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, KEY_READ, RegCloseKey, RegOpenKeyExW};
use windows::core::w;

use crate::events::{AgentEvent, EventSender};

/// What the setup work found, back to the dispatcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetupDone {
    Tvs(Vec<FoundTv>),
    /// The TV to save, or why pairing failed.
    TvPaired(Result<TvSettings, String>),
    /// The key is stored, or why not.
    ArtKey(Result<(), String>),
}

/// How long TVs get to answer the SSDP search.
const SEARCH_WAIT: Duration = Duration::from_millis(2500);
/// The user walks to the TV and accepts sofa's request.
const PAIR_LIMIT: Duration = Duration::from_secs(45);

/// Search the local network for Samsung TVs (SSDP, then each one's `/api/v2/` for its
/// name and MAC). Must be called inside a tokio runtime.
pub fn find_tvs(events: EventSender) {
    tokio::spawn(async move {
        let ips = tokio::task::spawn_blocking(|| ssdp_search(SEARCH_WAIT))
            .await
            .unwrap_or_default();
        let mut tvs = Vec::new();
        for ip in ips {
            let tv = SamsungTv::new(ip, MacAddr([0; 6]));
            if let Ok(Ok(Some(info))) =
                tokio::time::timeout(Duration::from_secs(3), tv.info()).await
                && let Some(found) = found_tv(ip, &info)
            {
                tvs.push(found);
            }
        }
        tracing::info!(count = tvs.len(), "TV search done");
        let _ = events.send(AgentEvent::Setup(SetupDone::Tvs(tvs)));
    });
}

/// A Samsung TV from its device info; none without a MAC (needed for Wake-on-LAN).
fn found_tv(ip: Ipv4Addr, info: &DeviceInfo) -> Option<FoundTv> {
    let mac: MacAddr = info.wifi_mac.as_deref()?.parse().ok()?;
    let name = info
        .name
        .as_deref()
        .map(|n| n.trim_start_matches("[TV]").trim())
        .filter(|n| !n.is_empty())
        .or(info.model_name.as_deref())
        .unwrap_or("Samsung TV");
    Some(FoundTv {
        ip: ip.to_string(),
        mac: mac.0.map(|b| format!("{b:02X}")).join(":"),
        name: name.to_owned(),
    })
}

/// Addresses that answered an SSDP search for Samsung remote control (or DIAL) devices.
/// Windows sends multicast out of one interface it picks (often a VM or VPN adapter), so
/// the search goes out of every local network, twice (UDP gets lost).
fn ssdp_search(wait: Duration) -> Vec<Ipv4Addr> {
    let sockets: Vec<UdpSocket> = sofa_tv::wol::ipv4_unicast()
        .into_iter()
        .filter_map(|(ip, _)| {
            search_from(ip)
                .inspect_err(|e| tracing::debug!(%ip, "SSDP search: {e}"))
                .ok()
        })
        .collect();
    let end = Instant::now() + wait;
    let mut found = Vec::new();
    let mut buf = [0u8; 2048];
    while Instant::now() < end {
        for socket in &sockets {
            if let Ok((_, SocketAddr::V4(from))) = socket.recv_from(&mut buf)
                && !found.contains(from.ip())
            {
                found.push(*from.ip());
            }
        }
    }
    found
}

/// A socket on the local address `ip` that sent the searches out of its interface.
fn search_from(ip: Ipv4Addr) -> std::io::Result<UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.bind(&SocketAddr::from((ip, 0)).into())?;
    socket.set_multicast_if_v4(&ip)?;
    socket.set_read_timeout(Some(Duration::from_millis(30)))?;
    let group = SocketAddr::from((Ipv4Addr::new(239, 255, 255, 250), 1900)).into();
    for _ in 0..2 {
        for target in [
            "urn:samsung.com:device:RemoteControlReceiver:1",
            "urn:dial-multiscreen-org:service:dial:1",
        ] {
            let search = format!(
                "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\n\
                 MX: 2\r\nST: {target}\r\n\r\n"
            );
            socket.send_to(search.as_bytes(), &group)?;
        }
    }
    Ok(socket.into())
}

/// Connect to the TV so it asks to allow sofa, and wait for the answer. Must be called
/// inside a tokio runtime.
pub fn pair_tv(ip: String, mac: String, events: EventSender) {
    tokio::spawn(async move {
        let result = async {
            let addr: Ipv4Addr = ip.parse().map_err(|_| format!("not an address: {ip}"))?;
            let hw: MacAddr = mac
                .parse()
                .map_err(|_| format!("not a MAC address: {mac}"))?;
            let mut tv = SamsungTv::new(addr, hw);
            let token = match tokio::time::timeout(PAIR_LIMIT, tv.pair()).await {
                Ok(Ok(token)) => token,
                Ok(Err(e)) => {
                    tracing::warn!("TV pairing failed: {e}");
                    return Err(tr(
                        "The TV did not allow sofa. Try again and choose Allow on the TV.",
                    )
                    .to_owned());
                }
                Err(_) => return Err(tr("No answer from the TV in time. Is it on?").to_owned()),
            };
            Ok(TvSettings {
                brand: TvBrand::SamsungTizen,
                ip,
                mac,
                token,
                off_on_sleep: true,
                on_on_wake: true,
            })
        }
        .await;
        let _ = events.send(AgentEvent::Setup(SetupDone::TvPaired(result)));
    });
}

/// Check the SteamGridDB key with one request and store it with DPAPI. The key is never
/// logged. Must be called inside a tokio runtime.
pub fn save_art_key(data_dir: Option<PathBuf>, key: Secret, events: EventSender) {
    tokio::task::spawn_blocking(move || {
        let key = key.0.trim().to_owned();
        let result = (|| {
            let dir = data_dir.ok_or_else(|| tr("sofa has no data folder"))?;
            if let Err(e) = crate::steamgriddb::check_key(&key) {
                tracing::warn!("SteamGridDB key refused: {e:#}");
                return Err(tr(
                    "SteamGridDB did not accept this key (or could not be reached)",
                ));
            }
            sofa_core::secret::store(&dir, crate::steamgriddb::SECRET, &key).map_err(|e| {
                tracing::error!("SteamGridDB key not saved: {e:#}");
                tr("The key could not be saved")
            })?;
            tracing::info!("SteamGridDB key saved");
            Ok(())
        })();
        let _ = events.send(AgentEvent::Setup(SetupDone::ArtKey(
            result.map_err(str::to_owned),
        )));
    });
}

/// The sofa-logon service (lock-screen PIN pad) is installed.
pub fn logon_service_installed() -> bool {
    let mut key = Default::default();
    // SAFETY: valid NUL-terminated path; the key is closed right after a successful open.
    unsafe {
        let open = RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            w!(r"SYSTEM\CurrentControlSet\Services\sofa-logon"),
            None,
            KEY_READ,
            &mut key,
        );
        if open.is_ok() {
            let _ = RegCloseKey(key);
        }
        open.is_ok()
    }
}

/// Open a Windows Settings page (it comes up over the launcher).
pub fn open_windows_settings(page: WindowsPage) {
    let uri = match page {
        WindowsPage::Bluetooth => "ms-settings:bluetooth",
        WindowsPage::SignIn => "ms-settings:signinoptions",
    };
    if let Err(e) = crate::launch::shell_open(uri) {
        tracing::warn!(uri, "opening Windows Settings: {e:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn found_tv_needs_a_mac_and_tidies_the_name() {
        let ip = Ipv4Addr::new(192, 168, 1, 50);
        let mut info = DeviceInfo {
            name: Some("[TV] Samsung 6 Series (55)".into()),
            wifi_mac: Some("aa:bb:cc:dd:ee:ff".into()),
            ..Default::default()
        };
        let tv = found_tv(ip, &info).unwrap();
        assert_eq!(tv.name, "Samsung 6 Series (55)");
        assert_eq!(tv.ip, "192.168.1.50");
        assert_eq!(tv.mac, "AA:BB:CC:DD:EE:FF");
        info.wifi_mac = None;
        assert_eq!(found_tv(ip, &info), None);
    }

    /// Needs a Samsung TV that is on: `cargo test -p sofa-agent ssdp -- --ignored --nocapture`.
    #[test]
    #[ignore = "searches the real network"]
    fn ssdp_finds_the_tv() {
        let found = ssdp_search(SEARCH_WAIT);
        println!("{found:?}");
        assert!(!found.is_empty());
    }
}
