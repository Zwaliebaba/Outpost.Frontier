//! GDI's font mapping arithmetic, for backends that read a face's tables
//! (the DirectWrite backend, `platform::dwrite`).
//!
//! GDI picks the em size of a TrueType face from `lfHeight`: a positive
//! height is the cell height, `usWinAscent + usWinDescent` scaled; a
//! negative one is the em height. The em size is a whole number of pixels,
//! and the text metrics are the font's design values scaled to it and
//! rounded. Windows does not document this; the arithmetic here is Wine's
//! reimplementation of it (`dlls/win32u/freetype.c`, FreeType's 16.16
//! fixed point). A face with a `VDMX` table (Arial, Segoe UI and most
//! Windows core faces) is realised from that table instead: its records
//! give the em size whose hinted extent fits the cell height, and the
//! ascent and descent at it ([`Vdmx`], Wine's `load_VDMX`). Below the
//! group's smallest extent GDI departs from Wine
//! ([`FaceTables::realise_below_vdmx`]). The face's `gasp` table says at
//! which em sizes GDI smooths its glyphs ([`Gasp`]).
//! The DirectWrite backend applies it to the em size and to the
//! GDI-compatible advances DirectWrite gives (divergence D290).

use super::TextMetrics;

/// The design values of a face that GDI's mapping reads: from `head`,
/// `hhea` and `OS/2`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FaceTables {
    pub units_per_em: u16,
    pub x_min: i16,
    pub x_max: i16,
    pub hhea_ascender: i16,
    pub hhea_descender: i16,
    pub hhea_line_gap: i16,
    pub advance_width_max: u16,
    pub win_ascent: u16,
    pub win_descent: u16,
    pub x_avg_char_width: i16,
}

fn be_u16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*bytes.get(at)?, *bytes.get(at + 1)?]))
}

fn be_i16(bytes: &[u8], at: usize) -> Option<i16> {
    be_u16(bytes, at).map(u16::cast_signed)
}

impl FaceTables {
    /// The values from the raw `head`, `hhea` and `OS/2` tables; `None`
    /// when a table is too short or the em is 0. An `OS/2` table without
    /// the Windows metrics (version 0, under 78 bytes) counts as missing,
    /// and the `hhea` values stand in for them.
    #[must_use]
    pub fn parse(head: &[u8], hhea: &[u8], os2: Option<&[u8]>) -> Option<FaceTables> {
        let units_per_em = be_u16(head, 18)?;
        if units_per_em == 0 {
            return None;
        }
        let hhea_ascender = be_i16(hhea, 4)?;
        let hhea_descender = be_i16(hhea, 6)?;
        let mut tables = FaceTables {
            units_per_em,
            x_min: be_i16(head, 36)?,
            x_max: be_i16(head, 40)?,
            hhea_ascender,
            hhea_descender,
            hhea_line_gap: be_i16(hhea, 8)?,
            advance_width_max: be_u16(hhea, 10)?,
            win_ascent: hhea_ascender.max(0).cast_unsigned(),
            win_descent: hhea_descender.saturating_neg().max(0).cast_unsigned(),
            x_avg_char_width: 0,
        };
        if let Some(os2) = os2.filter(|t| t.len() >= 78) {
            tables.x_avg_char_width = be_i16(os2, 2)?;
            tables.win_ascent = be_u16(os2, 74)?;
            tables.win_descent = be_u16(os2, 76)?;
        }
        Some(tables)
    }

    /// The whole-pixel em size GDI realises `lf_height` at: `MulDiv(em,
    /// height, winAscent + winDescent)` for a positive height (the `hhea`
    /// extent when those are 0), the height itself for a negative one, as
    /// for 16 for 0; at least 1.
    #[must_use]
    pub fn ppem_for_height(&self, lf_height: i32) -> u32 {
        let height = if lf_height == 0 { 16 } else { lf_height };
        let ppem = if height > 0 {
            let win = i32::from(self.win_ascent) + i32::from(self.win_descent);
            let extent = if win == 0 {
                i32::from(self.hhea_ascender) - i32::from(self.hhea_descender)
            } else {
                win
            };
            mul_div(i32::from(self.units_per_em), height, extent)
        } else {
            height.saturating_neg()
        };
        ppem.max(1).cast_unsigned()
    }

    /// The em size and text metrics GDI realises `lf_height` at: from the
    /// `VDMX` group when the face has one that covers the height; below the
    /// group's smallest extent, as [`FaceTables::realise_below_vdmx`]
    /// does; from [`FaceTables::ppem_for_height`] and
    /// [`FaceTables::text_metrics`] otherwise.
    #[must_use]
    pub fn realise(&self, vdmx: Option<&Vdmx>, lf_height: i32) -> (u32, TextMetrics) {
        if let Some(v) = vdmx {
            if let Some(r) = v.for_height(lf_height) {
                let ppem = u32::from(r.ppem.max(1));
                let mut tm = self.text_metrics(ppem);
                tm.ascent = i32::from(r.y_max);
                tm.descent = -i32::from(r.y_min);
                tm.height = tm.ascent + tm.descent;
                tm.internal_leading = tm.height - ppem.cast_signed();
                return (ppem, tm);
            }
            if let Some(realised) = self.realise_below_vdmx(v, lf_height) {
                return realised;
            }
        }
        let ppem = self.ppem_for_height(lf_height);
        (ppem, self.text_metrics(ppem))
    }

    /// A cell height below the extent of the `VDMX` group's first record
    /// (Arial's group starts at an 8-pixel em, 10 pixels tall). GDI, as
    /// recorded on CI's runner (`tests/vectors/gdi_fonts.jsonl`, Arial at
    /// cell heights 6 to 9), scales the em from the cell height
    /// ([`FaceTables::ppem_for_height`]) but takes no em the group lists
    /// with a taller extent than the cell: lfHeight 9 scales to an 8-pixel
    /// em, whose record is 10 pixels tall, and is realised at 7, with the
    /// advances of lfHeight 8. The ascent and descent are the design ones
    /// scaled to the cell height and rounded, `MulDiv(height, winAscent,
    /// winAscent + winDescent)` and likewise (lfHeight 9: 7 and 2, where
    /// the 7-pixel em's own are 6 and 1). Wine scales from the em alone.
    /// `None` for an em height, a cell height the group does not start
    /// above, or a face without `winAscent + winDescent`.
    #[must_use]
    pub fn realise_below_vdmx(&self, vdmx: &Vdmx, lf_height: i32) -> Option<(u32, TextMetrics)> {
        let height = if lf_height == 0 { 16 } else { lf_height };
        let first = vdmx.records.first()?;
        let win = i32::from(self.win_ascent) + i32::from(self.win_descent);
        if height <= 0 || win == 0 || first.extent() <= height {
            return None;
        }
        let mut ppem = self.ppem_for_height(height);
        while ppem > 1
            && vdmx
                .records
                .iter()
                .any(|r| u32::from(r.ppem) == ppem && r.extent() > height)
        {
            ppem -= 1;
        }
        let mut tm = self.text_metrics(ppem);
        tm.ascent = mul_div(height, i32::from(self.win_ascent), win);
        tm.descent = mul_div(height, i32::from(self.win_descent), win);
        tm.height = tm.ascent + tm.descent;
        tm.internal_leading = tm.height - ppem.cast_signed();
        Some((ppem, tm))
    }

    /// FreeType's scale for `ppem`: 26.6 pixels per design unit in 16.16.
    #[must_use]
    pub fn scale(&self, ppem: u32) -> i64 {
        ft_div_fix(i64::from(ppem) << 6, i64::from(self.units_per_em))
    }

    /// A design length in whole pixels at `ppem`, rounded as GDI rounds
    /// metrics: `(FT_MulFix(value, scale) + 32) >> 6`.
    #[must_use]
    pub fn pixels(&self, ppem: u32, design: i32) -> i32 {
        let v = (ft_mul_fix(i64::from(design), self.scale(ppem)) + 32) >> 6;
        i32::try_from(v).unwrap_or(i32::MAX)
    }

    /// The `TEXTMETRIC` of the face at `ppem`.
    #[must_use]
    pub fn text_metrics(&self, ppem: u32) -> TextMetrics {
        let ascent = self.pixels(ppem, i32::from(self.win_ascent));
        let descent = self.pixels(ppem, i32::from(self.win_descent));
        let height = ascent + descent;
        let hhea_extent = i32::from(self.hhea_ascender) - i32::from(self.hhea_descender);
        let win_extent = i32::from(self.win_ascent) + i32::from(self.win_descent);
        let external = self.pixels(
            ppem,
            i32::from(self.hhea_line_gap) - (win_extent - hhea_extent),
        );
        TextMetrics {
            height,
            ascent,
            descent,
            internal_leading: height - ppem.cast_signed(),
            external_leading: external.max(0),
            ave_char_width: self.pixels(ppem, i32::from(self.x_avg_char_width)),
            max_char_width: self.pixels(ppem, i32::from(self.x_max) - i32::from(self.x_min)),
        }
    }
}

/// One record of a `VDMX` group: the hinted extent of the face at an em
/// size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VdmxRecord {
    pub ppem: u16,
    pub y_max: i16,
    pub y_min: i16,
}

impl VdmxRecord {
    /// The record's hinted cell height, `yMax - yMin`.
    #[must_use]
    pub fn extent(&self) -> i32 {
        i32::from(self.y_max) - i32::from(self.y_min)
    }
}

/// The `VDMX` group GDI uses on a 1:1 (96 x 96 DPI) device, in the
/// table's order (ascending em size).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Vdmx {
    pub records: Vec<VdmxRecord>,
}

impl Vdmx {
    /// The group of the first ratio record that applies to a 1:1 device:
    /// one for every ratio (0:0-0), or one with `xRatio` 1 and 1 between
    /// its `yStartRatio` and `yEndRatio`. As in Wine, ratio records with
    /// `bCharSet` 0 are passed over. `None` when the table is malformed or
    /// no ratio applies.
    #[must_use]
    pub fn parse(table: &[u8]) -> Option<Vdmx> {
        let num_ratios = usize::from(be_u16(table, 4)?);
        let mut group = None;
        for i in 0..num_ratios {
            let at = 6 + i * 4;
            let (char_set, x, y_start, y_end) = (
                *table.get(at)?,
                *table.get(at + 1)?,
                *table.get(at + 2)?,
                *table.get(at + 3)?,
            );
            if char_set == 0 {
                continue;
            }
            if (x == 0 && y_start == 0 && y_end == 0) || (x == 1 && y_start <= 1 && y_end >= 1) {
                group = Some(usize::from(be_u16(table, 6 + num_ratios * 4 + i * 2)?));
                break;
            }
        }
        let group = group?;
        let recs = usize::from(be_u16(table, group)?);
        let mut records = Vec::with_capacity(recs);
        for i in 0..recs {
            let at = group + 4 + i * 6;
            records.push(VdmxRecord {
                ppem: be_u16(table, at)?,
                y_max: be_i16(table, at + 2)?,
                y_min: be_i16(table, at + 4)?,
            });
        }
        Some(Vdmx { records })
    }

    /// The record GDI realises `lf_height` at (0 counts as 16): for a cell
    /// height, the last record whose `yMax - yMin` does not exceed it; for
    /// an em height, the record of that em size. `None` when the group does
    /// not cover the height, or the record's `yMax` is 0 (Wine's test for
    /// "found"); GDI then scales the design metrics.
    #[must_use]
    pub fn for_height(&self, lf_height: i32) -> Option<VdmxRecord> {
        let height = if lf_height == 0 { 16 } else { lf_height };
        let found = if height > 0 {
            let mut found = None;
            for (i, r) in self.records.iter().enumerate() {
                let extent = i32::from(r.y_max) - i32::from(r.y_min);
                if extent == height {
                    found = Some(*r);
                    break;
                }
                if extent > height {
                    found = i.checked_sub(1).map(|j| self.records[j]);
                    break;
                }
            }
            found
        } else {
            self.records
                .iter()
                .find(|r| i32::from(r.ppem) == height.saturating_neg())
                .copied()
        };
        found.filter(|r| r.y_max != 0)
    }
}

/// The face's `gasp` table: how it wants to be drawn at each em size. GDI
/// follows it for `ANTIALIASED_QUALITY` too: where the range of the em size
/// lacks the smoothing flag, it draws without antialiasing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Gasp {
    /// The last em size of each range and the range's flags, in the table's
    /// order (ascending em size, the last one 0xFFFF).
    pub ranges: Vec<(u16, u16)>,
}

impl Gasp {
    /// `GASP_DOGRAY`: smooth the glyphs of the range.
    pub const DO_GRAY: u16 = 0x0002;

    /// `None` when the table is shorter than its ranges.
    #[must_use]
    pub fn parse(table: &[u8]) -> Option<Gasp> {
        let ranges = (0..usize::from(be_u16(table, 2)?))
            .map(|i| Some((be_u16(table, 4 + i * 4)?, be_u16(table, 6 + i * 4)?)))
            .collect::<Option<_>>()?;
        Some(Gasp { ranges })
    }

    /// Whether glyphs of the em size are smoothed: the flag of the first
    /// range that reaches it; true past the last range.
    #[must_use]
    pub fn smooths(&self, ppem: u32) -> bool {
        self.ranges
            .iter()
            .find(|&&(last, _)| ppem <= u32::from(last))
            .is_none_or(|&(_, flags)| flags & Gasp::DO_GRAY != 0)
    }
}

/// `MulDiv`: `a * b / c` in 64 bits, rounded half away from zero; -1 for
/// a zero divisor.
#[must_use]
pub fn mul_div(a: i32, b: i32, c: i32) -> i32 {
    if c == 0 {
        return -1;
    }
    let product = i64::from(a) * i64::from(b);
    let c = i64::from(c);
    let half = c.abs() / 2;
    let q = if (product < 0) == (c < 0) {
        (product.abs() + half) / c.abs()
    } else {
        -((product.abs() + half) / c.abs())
    };
    i32::try_from(q).unwrap_or(-1)
}

/// `FT_DivFix`: `(a << 16) / b`, rounded, sign kept.
fn ft_div_fix(a: i64, b: i64) -> i64 {
    if b == 0 {
        return 0x7FFF_FFFF;
    }
    let negative = (a < 0) != (b < 0);
    let q = ((a.abs() << 16) + b.abs() / 2) / b.abs();
    if negative { -q } else { q }
}

/// `FT_MulFix`: `(a * b) >> 16`, rounded, sign kept.
fn ft_mul_fix(a: i64, b: i64) -> i64 {
    let negative = (a < 0) != (b < 0);
    let q = (a.abs() * b.abs() + 0x8000) >> 16;
    if negative { -q } else { q }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Arial's design values (version 7 of `arial.ttf`).
    fn arial() -> FaceTables {
        FaceTables {
            units_per_em: 2048,
            x_min: -1361,
            x_max: 4096,
            hhea_ascender: 1854,
            hhea_descender: -434,
            hhea_line_gap: 67,
            advance_width_max: 4096,
            win_ascent: 1854,
            win_descent: 434,
            x_avg_char_width: 904,
        }
    }

    #[test]
    fn mul_div_rounds_half_away_from_zero() {
        assert_eq!(mul_div(3, 1, 2), 2);
        assert_eq!(mul_div(-3, 1, 2), -2);
        assert_eq!(mul_div(5, 5, 0), -1);
        assert_eq!(mul_div(2048, 16, 2288), 14);
    }

    #[test]
    fn arial_at_cell_heights() {
        let a = arial();
        // Without a VDMX table, lfHeight 16 is a 14-pixel em: tmHeight
        // 16, ascent 13. (Arial has one; GDI realises it at 13, see
        // `vdmx_picks_the_largest_fitting_em`.)
        assert_eq!(a.ppem_for_height(16), 14);
        let tm = a.text_metrics(14);
        assert_eq!((tm.height, tm.ascent, tm.descent), (16, 13, 3));
        assert_eq!(tm.internal_leading, 2);
        assert_eq!(tm.ave_char_width, 6);
        // A negative height is the em itself.
        assert_eq!(a.ppem_for_height(-12), 12);
        let tm = a.text_metrics(12);
        assert_eq!((tm.height, tm.ascent, tm.descent), (14, 11, 3));
    }

    #[test]
    fn tables_parse_from_bytes() {
        let mut head = vec![0u8; 54];
        head[18..20].copy_from_slice(&2048u16.to_be_bytes());
        head[36..38].copy_from_slice(&(-1361i16).to_be_bytes());
        head[40..42].copy_from_slice(&4096i16.to_be_bytes());
        let mut hhea = vec![0u8; 36];
        hhea[4..6].copy_from_slice(&1854i16.to_be_bytes());
        hhea[6..8].copy_from_slice(&(-434i16).to_be_bytes());
        hhea[8..10].copy_from_slice(&67i16.to_be_bytes());
        hhea[10..12].copy_from_slice(&4096u16.to_be_bytes());
        let mut os2 = vec![0u8; 96];
        os2[2..4].copy_from_slice(&904i16.to_be_bytes());
        os2[74..76].copy_from_slice(&1854u16.to_be_bytes());
        os2[76..78].copy_from_slice(&434u16.to_be_bytes());
        assert_eq!(FaceTables::parse(&head, &hhea, Some(&os2)), Some(arial()));
        let no_os2 = FaceTables::parse(&head, &hhea, Some(&os2[..68])).unwrap();
        assert_eq!((no_os2.win_ascent, no_os2.win_descent), (1854, 434));
        assert_eq!(FaceTables::parse(&head[..20], &hhea, None), None);
    }

    /// A `VDMX` table with a charset-0 ratio (skipped), then a 1:1 ratio,
    /// whose group holds `records`.
    fn vdmx_bytes(records: &[(u16, i16, i16)]) -> Vec<u8> {
        let mut t = Vec::new();
        t.extend_from_slice(&1u16.to_be_bytes()); // version
        t.extend_from_slice(&1u16.to_be_bytes()); // numRecs
        t.extend_from_slice(&2u16.to_be_bytes()); // numRatios
        t.extend_from_slice(&[0, 0, 0, 0]);
        t.extend_from_slice(&[1, 1, 1, 1]);
        let group = (t.len() + 4) as u16;
        t.extend_from_slice(&group.to_be_bytes());
        t.extend_from_slice(&group.to_be_bytes());
        t.extend_from_slice(&(records.len() as u16).to_be_bytes());
        t.extend_from_slice(&[8, 40]);
        for &(ppem, y_max, y_min) in records {
            t.extend_from_slice(&ppem.to_be_bytes());
            t.extend_from_slice(&y_max.to_be_bytes());
            t.extend_from_slice(&y_min.to_be_bytes());
        }
        t
    }

    #[test]
    fn vdmx_picks_the_largest_fitting_em() {
        // Arial's hinted extents as GDI reported them on the CI runner
        // (tests/vectors/gdi_fonts.jsonl): lfHeight 12 is a 9-pixel em,
        // ascent 9, descent 3; lfHeight -12 a 12-pixel em, 12 + 3.
        let v = Vdmx::parse(&vdmx_bytes(&[
            (9, 9, -3),
            (10, 10, -3),
            (11, 11, -3),
            (12, 12, -3),
            (13, 13, -3),
        ]))
        .unwrap();
        assert_eq!(v.records.len(), 5);
        let r = v.for_height(12).unwrap();
        assert_eq!((r.ppem, r.y_max, r.y_min), (9, 9, -3));
        assert_eq!(v.for_height(14).unwrap().ppem, 11);
        assert_eq!(v.for_height(16).unwrap().ppem, 13);
        assert_eq!(v.for_height(11), None);
        assert_eq!(v.for_height(17), None);
        assert_eq!(v.for_height(-12).unwrap().ppem, 12);
        assert_eq!(v.for_height(-20), None);

        let a = arial();
        let (ppem, tm) = a.realise(Some(&v), 12);
        assert_eq!(ppem, 9);
        assert_eq!(
            (tm.height, tm.ascent, tm.descent, tm.internal_leading),
            (12, 9, 3, 3)
        );
        let (ppem, tm) = a.realise(Some(&v), -12);
        assert_eq!((ppem, tm.height, tm.internal_leading), (12, 15, 3));
        // Beyond the group, the design metrics scale.
        assert_eq!(a.realise(Some(&v), 40).0, a.ppem_for_height(40));
        assert_eq!(a.realise(None, 16).0, 14);
    }

    /// Below the group: Arial's cell heights 6 to 9 as GDI realised them on
    /// the CI runner (`gdi_fonts.jsonl`, `Agency FB` substituted by Arial):
    /// tm 6 5 1 1, 7 6 1 1, 8 6 2 1 and 9 7 2 2, the last at the 7-pixel em
    /// of lfHeight 8 (the same advances), lfHeight 10 at the group's 8.
    #[test]
    fn below_the_vdmx_group_no_em_taller_than_the_cell() {
        let v = Vdmx::parse(&vdmx_bytes(&[(8, 8, -2), (9, 9, -3), (10, 10, -3)])).unwrap();
        let a = arial();
        for (height, ppem, tm) in [
            (6, 5, (6, 5, 1, 1)),
            (7, 6, (7, 6, 1, 1)),
            (8, 7, (8, 6, 2, 1)),
            (9, 7, (9, 7, 2, 2)),
            (10, 8, (10, 8, 2, 2)),
        ] {
            let (p, m) = a.realise(Some(&v), height);
            assert_eq!(
                (p, (m.height, m.ascent, m.descent, m.internal_leading)),
                (ppem, tm),
                "lfHeight {height}"
            );
        }
        // Not below the group: an em height, or no group at all.
        assert_eq!(a.realise_below_vdmx(&v, 10), None);
        assert_eq!(a.realise_below_vdmx(&v, -7), None);
        assert_eq!(a.realise_below_vdmx(&Vdmx::default(), 9), None);
        assert_eq!(a.realise(None, 9).0, 8);
    }

    /// Arial's and Arial Bold's ranges on the CI runner (run 51197900347),
    /// where GDI drew Arial at a 17-pixel em without antialiasing and at 20
    /// with it.
    #[test]
    fn gasp_names_the_sizes_without_smoothing() {
        let table = |ranges: &[(u16, u16)]| {
            let mut t = 1u16.to_be_bytes().to_vec();
            t.extend((ranges.len() as u16).to_be_bytes());
            for &(last, flags) in ranges {
                t.extend(last.to_be_bytes());
                t.extend(flags.to_be_bytes());
            }
            t
        };
        let sharp = |gasp: &Gasp| -> Vec<u32> { (1..100).filter(|&p| !gasp.smooths(p)).collect() };
        let regular = table(&[(8, 10), (17, 5), (0xFFFF, 15)]);
        let gasp = Gasp::parse(&regular).unwrap();
        assert_eq!(sharp(&gasp), (9..=17).collect::<Vec<_>>());
        let bold = Gasp::parse(&table(&[(8, 2), (10, 1), (0xFFFF, 3)])).unwrap();
        assert_eq!(sharp(&bold), [9, 10]);
        // Past the last range, and without ranges, smooth.
        let short = Gasp::parse(&table(&[(8, 1)])).unwrap();
        assert!(!short.smooths(8) && short.smooths(9));
        assert!(Gasp::default().smooths(12));
        assert_eq!(Gasp::parse(&regular[..regular.len() - 1]), None);
        assert_eq!(Gasp::parse(&[0, 1]), None);
    }

    #[test]
    fn vdmx_without_a_matching_ratio_is_none() {
        let mut t = vdmx_bytes(&[(9, 9, -3)]);
        t[10..14].copy_from_slice(&[1, 2, 1, 1]);
        assert_eq!(Vdmx::parse(&t), None);
        assert_eq!(Vdmx::parse(&t[..5]), None);
    }
}
