//! The images of an icon file (`.ico`), of which the window takes one for
//! its title bar and one for the taskbar and Alt+Tab (PT275): what
//! `LoadIconA` picks from the program's icon resource in the C++.

/// The bytes of the directory's header and of each of its entries.
const HEADER: usize = 6;
const ENTRY: usize = 16;

/// The image of `file` for `size` pixels: the smallest one that is not
/// smaller, else the largest; of one size the one with the most colours.
/// `None` for a file that is no icon or is cut off.
#[must_use]
pub fn image(file: &[u8], size: u32) -> Option<&[u8]> {
    let word = |at: usize| Some(u16::from_le_bytes(file.get(at..at + 2)?.try_into().ok()?));
    let long = |at: usize| Some(u32::from_le_bytes(file.get(at..at + 4)?.try_into().ok()?));
    if (word(0)?, word(2)?) != (0, 1) {
        return None;
    }
    let entries = (0..usize::from(word(4)?)).map(|i| {
        let at = HEADER + i * ENTRY;
        // A width of 0 stands for 256.
        let width = match *file.get(at)? {
            0 => 256,
            w => u32::from(w),
        };
        let (length, start) = (long(at + 8)? as usize, long(at + 12)? as usize);
        let bytes = file.get(start..start.checked_add(length)?)?;
        // Large enough before too small, then the nearest, then the most
        // colours.
        let rank = (
            width >= size,
            u32::MAX - width.abs_diff(size),
            word(at + 6)?,
        );
        Some((rank, bytes))
    });
    let entries: Vec<_> = entries.collect::<Option<_>>()?;
    let best = entries.into_iter().max_by_key(|(rank, _)| *rank)?;
    Some(best.1)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The program's icon: 48, 32 and 16 pixels, each with 16 and 256
    /// colours and with 32 bits.
    pub(crate) fn file() -> Vec<u8> {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../apps/outpost-frontier/resources/OutpostFrontier.ico"
        );
        std::fs::read(path).expect("the program's icon")
    }

    #[test]
    fn the_image_is_the_nearest_not_smaller_with_the_most_colours() {
        let file = file();
        // The image's own header: its width and its bits a pixel.
        let of = |size| {
            let i = image(&file, size).expect("an image");
            let width = u32::from_le_bytes(i[4..8].try_into().unwrap());
            (width, u16::from_le_bytes(i[14..16].try_into().unwrap()))
        };
        assert_eq!([16, 20, 32, 40].map(of), [16, 32, 32, 48].map(|w| (w, 32)));
        assert_eq!(of(64), (48, 32), "none is large enough: the largest");
    }

    #[test]
    fn a_file_that_is_no_icon_has_no_image() {
        let file = file();
        assert_eq!(image(b"", 16), None);
        assert_eq!(image(b"BM\0\0\0\0", 16), None);
        assert_eq!(image(&file[..file.len() - 1], 16), None, "cut off");
    }
}
