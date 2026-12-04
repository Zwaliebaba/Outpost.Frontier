//! `FormatFmtStrMadLib` (`ids_strings.cpp`, the story star's formatter): a
//! mad-lib whose values are already text ids (`StoryStarResolveIds` turned
//! the names into them), written from its template. The NeuroNet's other
//! texts take `FmtStrSprintf` ([`super::news::fmt_sprintf`]), which looks
//! the names up itself.

use game_sim::protocol::fmtstr::{FmtStr, FmtValue};
use neuron_core::catalog::TextCatalogs;

use super::arrival_text::ids_text;
use super::repair::format_grouped_number_in;

/// `FormatFmtStrMadLib(fmt, buffer, chars, include_mission)`: the template
/// of the mad-lib with each `%<code><index>[v<digit>]` escape replaced by
/// its value's text: `%s`, `%S`, `%B`, `%G` and `%R` the value's text id
/// (2 is none), `%M` the same only with `include_mission`, `%F` a
/// faction's (its variant `value + v * 100 + 0x202fa`), `%Z` a zone's (a
/// sector below 0x40 as its grid cell), `%I` and `%L` an installation's
/// and a loot's by page, `%d` a grouped number when it fits, `%!` a nested
/// string; any other escape writes nothing. A string without a mad-lib is
/// empty; the text stops one short of `chars` (the reference copies the
/// template's own characters past the buffer, D1303).
pub(crate) fn format_fmt_str_mad_lib(
    catalogs: Option<&TextCatalogs>,
    fmt: &FmtStr,
    chars: usize,
    include_mission: bool,
) -> Vec<u16> {
    let mut out = Vec::new();
    if chars == 0 || fmt.mad_lib_id == 0 {
        return out;
    }
    let template = ids_text(catalogs, fmt.mad_lib_id, 0x1000);
    let limit = chars - 1;
    // `AppendIdsStringOrWarn`: the text with the room left (its copy stops
    // one short of the end).
    let ids = |out: &mut Vec<u16>, id: u32| {
        let room = chars - out.len();
        out.extend(ids_text(catalogs, id, room));
    };
    let digit = |u: u16| (u16::from(b'0')..=u16::from(b'9')).contains(&u);
    let mut escape = false;
    let mut i = 0;
    while i < template.len() && out.len() < limit {
        let code = template[i];
        i += 1;
        if code == u16::from(b'%') {
            escape = true;
            continue;
        }
        if !escape {
            out.push(code);
            continue;
        }
        escape = false;
        // Up to 64 digits, `_wtoi`'d into the byte index.
        let mut index: i32 = 0;
        let mut count = 0;
        while i < template.len() && digit(template[i]) && count < 0x40 {
            index = index
                .wrapping_mul(10)
                .wrapping_add(i32::from(template[i] - u16::from(b'0')));
            i += 1;
            count += 1;
        }
        let index = index as u8;
        // `v<digit>`: the digit is the low byte of the next character.
        let mut variant: i32 = -1;
        if template.get(i) == Some(&u16::from(b'v'))
            && let Some(next) = template.get(i + 1).copied()
            && digit(next & 0xff)
        {
            i += 2;
            variant = i32::from(next & 0xff) - i32::from(b'0');
        }
        let page = variant.max(0).cast_unsigned();
        // `FmtStrFindValue`: the first value of the tag and index.
        let found = fmt
            .values
            .iter()
            .find(|v| v.tag() == code && v.flags() == index);
        let value = match found {
            Some(FmtValue::Value { value, .. }) => Some(*value),
            _ => None,
        };
        match (code, found, value) {
            (0x21, Some(FmtValue::Nested { fmt: nested, .. }), _) => {
                let room = chars - out.len();
                let text = format_fmt_str_mad_lib(catalogs, nested, room, include_mission);
                out.extend(text);
            }
            (0x4d, _, Some(value)) if include_mission && value != 2 => ids(&mut out, value),
            (0x42 | 0x47 | 0x52 | 0x53 | 0x73, _, Some(value)) if value != 2 => {
                ids(&mut out, value);
            }
            (0x46, _, Some(value)) => {
                let id = if variant < 0 {
                    value
                } else {
                    value
                        .wrapping_add(page.wrapping_mul(100))
                        .wrapping_add(0x202fa)
                };
                ids(&mut out, id);
            }
            (0x64, _, Some(value)) => {
                let text = format_grouped_number_in(catalogs, value.cast_signed(), 0x1f);
                if out.len() + text.len() < chars {
                    out.extend(text);
                }
            }
            (0x5a, _, Some(zone)) => {
                let cell = |out: &mut Vec<u16>, head: u32| {
                    ids(out, head);
                    ids(out, 1);
                    ids(out, (zone & 7) + 0x514);
                    ids(out, ((zone >> 3) & 7) + 0x506);
                };
                match (variant < 0, zone >= 0x40) {
                    (true, true) => ids(&mut out, zone),
                    (true, false) => cell(&mut out, 0x331b),
                    (false, true) => ids(
                        &mut out,
                        zone.wrapping_add(page.wrapping_mul(200))
                            .wrapping_add(0x11349),
                    ),
                    (false, false) => cell(&mut out, page.wrapping_mul(200) + 0x50fa0),
                }
            }
            (0x49, _, Some(value)) => ids(
                &mut out,
                value
                    .wrapping_add(page.wrapping_mul(100))
                    .wrapping_add(0x507d0),
            ),
            (0x4c, _, Some(value)) => ids(
                &mut out,
                value
                    .wrapping_add(page.wrapping_mul(100))
                    .wrapping_add(0x50bb8),
            ),
            _ => {}
        }
    }
    out.truncate(limit);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use neuron_core::catalog::TextCatalog;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn catalogs() -> TextCatalogs {
        let mut catalog = TextCatalog::new();
        for (ids, text) in [
            (0x50_u16, "Meet %R0 at %B0 in %Z0, pay %d0."),
            (0x51, "Kira"),
            (0x52, "Freeport 7"),
            (0x331b, "Sector "),
            (1, " "),
            (0x516, "C"),
            (0x509, "3"),
            (0x60, "[%M0]%!0"),
            (0x61, "Mission"),
            (0x62, " and %s0"),
        ] {
            catalog.add_string(ids, wide(text)).unwrap();
        }
        let mut catalogs = TextCatalogs::new();
        catalogs.register(Some(catalog));
        catalogs
    }

    #[test]
    fn the_resolved_values_write_their_texts() {
        let catalogs = catalogs();
        let mut text = FmtStr::new(0x50);
        // `StoryStarResolveIds` left the names' text ids.
        text.append_rep_instance(0x51);
        text.append_base(0x52);
        text.append_zone_id(0x1a);
        text.append_int(12_500);
        assert_eq!(
            format_fmt_str_mad_lib(Some(&catalogs), &text, 0x100, true),
            wide("Meet Kira at Freeport 7 in Sector  C3, pay 12,500.")
        );
        // One short of the buffer.
        assert_eq!(
            format_fmt_str_mad_lib(Some(&catalogs), &text, 10, true),
            wide("Meet Kira")
        );
    }

    #[test]
    fn the_mission_escape_needs_its_flag_and_a_nested_string_follows() {
        let catalogs = catalogs();
        let mut nested = FmtStr::new(0x62);
        nested.append_string(0x52);
        let mut text = FmtStr::new(0x60);
        text.values.push(FmtValue::Value {
            tag: 0x4d,
            flags: 0,
            value: 0x61,
        });
        text.append_fmt_str(&nested);
        assert_eq!(
            format_fmt_str_mad_lib(Some(&catalogs), &text, 0x100, true),
            wide("[Mission] and Freeport 7")
        );
        assert_eq!(
            format_fmt_str_mad_lib(Some(&catalogs), &text, 0x100, false),
            wide("[] and Freeport 7")
        );
        assert!(
            format_fmt_str_mad_lib(Some(&catalogs), &FmtStr::default(), 0x100, true).is_empty()
        );
    }
}
