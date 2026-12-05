//! Minimal `.ico` file reader: picks one image to hand to `CreateIconFromResourceEx`.
//!
//! `LookupIconIdFromDirectoryEx` expects the *resource* directory layout (14-byte entries
//! with resource ids), not the 16-byte entries of an `.ico` file, so we parse it ourselves.

/// One image entry of an `.ico` directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Entry {
    size: u32,
    bit_count: u16,
    offset: usize,
    len: usize,
}

/// The image bytes (BMP DIB or PNG) best suited for a `size` x `size` icon: the smallest
/// image at least that large (deepest colour first), else the largest one available.
pub fn best_image(ico: &[u8], size: u32) -> Option<&[u8]> {
    let entries = entries(ico)?;
    let larger = entries
        .iter()
        .filter(|e| e.size >= size)
        .min_by_key(|e| (e.size, std::cmp::Reverse(e.bit_count)));
    let chosen = larger.or_else(|| entries.iter().max_by_key(|e| (e.size, e.bit_count)))?;
    ico.get(chosen.offset..chosen.offset.checked_add(chosen.len)?)
}

fn entries(ico: &[u8]) -> Option<Vec<Entry>> {
    let u16_at = |at: usize| Some(u16::from_le_bytes(ico.get(at..at + 2)?.try_into().ok()?));
    let u32_at = |at: usize| Some(u32::from_le_bytes(ico.get(at..at + 4)?.try_into().ok()?));
    if u16_at(0)? != 0 || u16_at(2)? != 1 {
        return None;
    }
    let count = usize::from(u16_at(4)?);
    (0..count)
        .map(|i| {
            let at = 6 + i * 16;
            let width = *ico.get(at)?;
            Some(Entry {
                size: if width == 0 { 256 } else { u32::from(width) },
                bit_count: u16_at(at + 6)?,
                len: u32_at(at + 8)? as usize,
                offset: u32_at(at + 12)? as usize,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP_ICON: &[u8] = include_bytes!("../../shell/src-tauri/icons/icon.ico");

    #[test]
    fn app_icon_has_a_small_image() {
        let image = best_image(APP_ICON, 16).expect("no image in icon.ico");
        // PNG or BITMAPINFOHEADER (size 40).
        assert!(image.starts_with(b"\x89PNG") || image.starts_with(&40u32.to_le_bytes()));
    }

    #[test]
    fn picks_smallest_large_enough_then_largest() {
        // Directory with 3 entries: 16px/32bpp, 32px/32bpp, 48px/8bpp, payloads 1 byte each.
        let mut ico = vec![0, 0, 1, 0, 3, 0];
        let header = 6 + 3 * 16;
        for (i, (w, bpp)) in [(16u8, 32u16), (32, 32), (48, 8)].into_iter().enumerate() {
            ico.extend_from_slice(&[w, w, 0, 0, 1, 0]);
            ico.extend_from_slice(&bpp.to_le_bytes());
            ico.extend_from_slice(&1u32.to_le_bytes());
            ico.extend_from_slice(&((header + i) as u32).to_le_bytes());
        }
        ico.extend_from_slice(&[16, 32, 48]);
        assert_eq!(best_image(&ico, 16), Some(&[16u8][..]));
        assert_eq!(best_image(&ico, 20), Some(&[32u8][..]));
        assert_eq!(best_image(&ico, 64), Some(&[48u8][..]));
        assert_eq!(best_image(&ico[..10], 16), None);
        assert_eq!(best_image(b"not an icon", 16), None);
    }
}
