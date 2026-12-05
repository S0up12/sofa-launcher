//! MAC address parsing and the Wake-on-LAN magic packet.

use std::fmt;
use std::str::FromStr;

use crate::error::TvError;

/// Length of a Wake-on-LAN magic packet: 6 × `0xFF` followed by 16 copies of the MAC.
pub const MAGIC_PACKET_LEN: usize = 6 + 16 * 6;

/// A 48-bit Ethernet MAC address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MacAddr(pub [u8; 6]);

impl MacAddr {
    /// Builds the Wake-on-LAN magic packet for this address.
    pub fn magic_packet(&self) -> [u8; MAGIC_PACKET_LEN] {
        let mut packet = [0xFF_u8; MAGIC_PACKET_LEN];
        for chunk in packet[6..].as_chunks_mut::<6>().0 {
            *chunk = self.0;
        }
        packet
    }
}

impl FromStr for MacAddr {
    type Err = TvError;

    /// Accepts `AA:BB:CC:DD:EE:FF`, `AA-BB-CC-DD-EE-FF` and `AABBCCDDEEFF`
    /// (any letter case, surrounding whitespace ignored).
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let invalid = || TvError::InvalidMac(s.to_owned());
        let trimmed = s.trim();
        let hex: String = if trimmed.contains([':', '-']) {
            let sep = if trimmed.contains(':') { ':' } else { '-' };
            let parts: Vec<&str> = trimmed.split(sep).collect();
            if parts.len() != 6 || parts.iter().any(|p| p.len() != 2) {
                return Err(invalid());
            }
            parts.concat()
        } else {
            trimmed.to_owned()
        };
        if hex.len() != 12 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid());
        }
        let mut bytes = [0_u8; 6];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).map_err(|_| invalid())?;
        }
        Ok(MacAddr(bytes))
    }
}

impl fmt::Display for MacAddr {
    /// Formats as `AA:BB:CC:DD:EE:FF`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c, d, e, g] = self.0;
        write!(f, "{a:02X}:{b:02X}:{c:02X}:{d:02X}:{e:02X}:{g:02X}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAC: MacAddr = MacAddr([0xAA, 0xBB, 0xCC, 0x01, 0x02, 0x03]);

    #[test]
    fn parses_all_formats() {
        for s in [
            "AA:BB:CC:01:02:03",
            "aa-bb-cc-01-02-03",
            "AABBCC010203",
            "  aabbcc010203 ",
        ] {
            assert_eq!(s.parse::<MacAddr>().unwrap(), MAC, "{s}");
        }
    }

    #[test]
    fn rejects_bad_input() {
        for s in [
            "",
            "AA:BB:CC:01:02",
            "AA:BB:CC:01:02:03:04",
            "AABBCC01020",
            "AABBCC0102030",
            "GG:BB:CC:01:02:03",
            "AA:BB-CC:01:02:03",
            "A:BB:CC:01:02:033",
            "AA BB CC 01 02 03",
            "ÄA:BB:CC:01:02:03",
        ] {
            assert!(
                matches!(s.parse::<MacAddr>(), Err(TvError::InvalidMac(_))),
                "{s:?} should be rejected"
            );
        }
    }

    #[test]
    fn displays_colon_form() {
        assert_eq!(MAC.to_string(), "AA:BB:CC:01:02:03");
    }

    #[test]
    fn magic_packet_bytes() {
        let p = MAC.magic_packet();
        assert_eq!(p.len(), 102);
        assert_eq!(&p[..6], &[0xFF; 6]);
        for i in 0..16 {
            assert_eq!(&p[6 + i * 6..12 + i * 6], &MAC.0, "repetition {i}");
        }
    }
}
