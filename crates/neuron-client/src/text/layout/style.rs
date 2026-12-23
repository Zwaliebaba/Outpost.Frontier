//! The style registry (`StyleCollection`, `common_renderdisplaylist.cpp`)
//! and the `[Style]` sections of `rich_fonts.ini` that fill it
//! (`LoadRichFontsFromIni`, `menu_fonts_load.cpp`).

use std::collections::BTreeMap;

use neuron_core::hash::eq_ignore_case;
use neuron_core::ini::IniReader;

use crate::text::rdl::{Justify, PackedAttributes, RdlNode, RenderDisplayList, TextAttributes};

/// `StyleCollection`: display lists by 16-bit style ID. A style node
/// executes its style's list; the layout lays that list out in its place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StyleCollection {
    styles: BTreeMap<u16, RenderDisplayList>,
    /// What a lookup of an unknown ID gives (the function-local static).
    empty: RenderDisplayList,
}

impl StyleCollection {
    #[must_use]
    pub fn new() -> StyleCollection {
        StyleCollection::default()
    }

    /// `set_style(Id, Rdl)`: the style becomes a clone of every node of
    /// `list`.
    pub fn set_style(&mut self, id: u16, list: &RenderDisplayList) {
        let nodes = list.nodes.iter().map(RdlNode::cloned).collect();
        self.styles.insert(id, RenderDisplayList { nodes });
    }

    /// `set_style(Id, Attrs)`: the style becomes one attribute node that
    /// sets every bit to `attrs`.
    pub fn set_style_attributes(&mut self, id: u16, attrs: PackedAttributes) {
        let node = RdlNode::Attributes(TextAttributes::new(attrs, 0xFFFF_FFFF, 0));
        self.styles
            .insert(id, RenderDisplayList { nodes: vec![node] });
    }

    /// `get_style`: the style's list, or an empty list for an unknown ID
    /// (nothing is inserted).
    #[must_use]
    pub fn get(&self, id: u16) -> &RenderDisplayList {
        self.styles.get(&id).unwrap_or(&self.empty)
    }

    /// The IDs registered, in order.
    pub fn ids(&self) -> impl Iterator<Item = u16> + '_ {
        self.styles.keys().copied()
    }
}

/// The style ID of a `name` value: CRC-16/CCITT seeded `0xFFFF`, no final
/// XOR, over the bytes. The reference's register keeps bits above the low
/// word; they never reach it.
#[must_use]
pub fn style_id(name: &[u8]) -> u16 {
    let mut crc: u32 = 0xFFFF;
    for &byte in name {
        let swapped = ((crc & 0xFF) << 8) | ((crc >> 8) & 0xFF);
        crc = (crc & 0xFFFF_0000) | u32::from(byte);
        crc ^= swapped;
        crc ^= (crc & 0xFF) >> 4;
        crc ^= crc << 12;
        crc ^= (crc & 0xFF) << 5;
    }
    (crc & 0xFFFF) as u16
}

/// The `[Style]` part of `LoadRichFontsFromIni`: one style per section, in
/// file order, as `(id, list)`; a later section with the same ID replaces
/// an earlier one when they are registered.
///
/// A section starts from white, no style bits and an empty mask; `font`
/// puts its value in bits 3 to 7, `bold`, `italic` and `underline` set
/// their bits, `color = r, g, b` the colour bytes, each adding its bits to
/// the mask; `justify = left | center | right` (any case) appends a
/// justification node. The list is those justification nodes, then one
/// attribute node of the attributes under the mask. The ID comes from the
/// last `name` line and is not reset between sections; before the first
/// `name` it is 0 (the original reads an uninitialised stack slot; the
/// reference port starts at 0 too).
#[must_use]
pub fn read_rich_styles(contents: &[u8]) -> Vec<(u16, RenderDisplayList)> {
    let mut out = Vec::new();
    let mut reader = IniReader::new();
    if !reader.open_memory(contents) || !reader.read_header() {
        return out;
    }
    let mut id: u16 = 0;
    loop {
        if reader.is_header(b"Style") {
            let mut packed: u32 = 0xFFFF_FF00;
            let mut mask: u32 = 0;
            let mut list = RenderDisplayList::new();
            let set_flags = |packed: &mut u32, flags: u8| {
                *packed = (*packed & 0xFFFF_FF00) | u32::from(flags);
            };
            while reader.read_value() {
                let flags = (packed & 0xFF) as u8;
                if reader.is_value(b"name") {
                    id = style_id(&reader.value_string());
                } else if reader.is_value(b"font") {
                    let font = reader.value_int(0) as u8;
                    set_flags(&mut packed, (font << 3) ^ (flags & 7));
                    mask |= 0xF8;
                } else if reader.is_value(b"bold") {
                    let value = u8::from(reader.value_bool(0));
                    set_flags(&mut packed, flags ^ ((value ^ flags) & 1));
                    mask |= 1;
                } else if reader.is_value(b"italic") {
                    let value = u8::from(reader.value_bool(0));
                    set_flags(&mut packed, flags ^ (((value << 1) ^ flags) & 2));
                    mask |= 2;
                } else if reader.is_value(b"underline") {
                    let value = u8::from(reader.value_bool(0));
                    set_flags(&mut packed, flags ^ (((value << 2) ^ flags) & 4));
                    mask |= 4;
                } else if reader.is_value(b"color") {
                    let red = u32::from(reader.value_int(0) as u8);
                    let green = u32::from(reader.value_int(1) as u8);
                    let blue = u32::from(reader.value_int(2) as u8);
                    packed = (packed & 0xFF) | (red << 8) | (green << 16) | (blue << 24);
                    mask |= 0xFFFF_FF00;
                } else if reader.is_value(b"justify") {
                    let value = reader.value_string();
                    let justify = if eq_ignore_case(&value, b"left") {
                        Some(Justify::Left)
                    } else if eq_ignore_case(&value, b"center") {
                        Some(Justify::Center)
                    } else if eq_ignore_case(&value, b"right") {
                        Some(Justify::Right)
                    } else {
                        None
                    };
                    if let Some(justify) = justify {
                        list.push(RdlNode::Justify(justify));
                    }
                }
            }
            list.push(RdlNode::Attributes(TextAttributes::new(packed, mask, 0)));
            out.push((id, list));
        }
        if !reader.read_header() {
            break;
        }
    }
    out
}

/// [`read_rich_styles`] registered in order with
/// [`StyleCollection::set_style`].
pub fn apply_rich_styles(contents: &[u8], styles: &mut StyleCollection) {
    for (id, list) in read_rich_styles(contents) {
        styles.set_style(id, &list);
    }
}

/// `ChatRegisterTextStyles` (`chat_init.cpp:95`): the client's compiled-in
/// text styles, registered before `rich_fonts.ini`'s (`InitializeEngine`
/// runs it before `LoadClientIniData`, which loads the fonts), so the ones
/// they share are the file's. Each is one attribute node that sets every
/// bit (`set_style(id, attrs)`), but for 0x4433, a list of the HUD
/// chrome's colour in font 1 and a centred justify. Four take the HUD
/// chrome colour (`chrome`, bytes R, G, B) and 0x3d0a the pulse amber
/// (`amber`), over their record's flag byte (`ChatStyleTakeColor`);
/// 0x9ca4 is the NeuroNet's rich-text body style (font 0, the chrome).
pub fn register_chat_styles(styles: &mut StyleCollection, chrome: [u8; 3], amber: [u8; 3]) {
    const FIXED: [(u16, PackedAttributes); 23] = [
        (0xd5ec, 0xffff_ff10),
        (0x73f7, 0x1dbf_3b16),
        (0xd681, 0xffff_ff00),
        (0xd801, 0xe0c3_8700),
        (0x1d9d, 0x1dbf_3b00),
        (0x8283, 0x1dbf_3b02),
        (0xe784, 0xffff_ff01),
        (0x3ea8, 0x1d1d_bf01),
        (0xba28, 0xfd7e_ff00),
        (0x66b7, 0x52ea_f501),
        (0x2b34, 0x52ea_f506),
        (0x66ac, 0xffff_ff00),
        (0x828b, 0xe0c3_8708),
        (0x1df5, 0xe0c3_8718),
        (0x43e0, 0xe0c3_8718),
        (0xd824, 0xe0c3_8708),
        (0xd190, 0x52ea_f508),
        (0x69f5, 0xe0c3_8700),
        (0x3343, 0x52ea_f500),
        (0xbb80, 0xb6b6_b600),
        (0x5203, 0xe0c3_8708),
        (0x3dbc, 0x52ea_f508),
        (0x867f, 0xb6b6_b608),
    ];
    for (id, attrs) in FIXED {
        styles.set_style_attributes(id, attrs);
    }
    // `ChatStyleTakeColor`: the record's flag byte under the colour.
    let take = |attrs: PackedAttributes, rgb: [u8; 3]| {
        (attrs & 0xFF)
            | (u32::from(rgb[0]) << 8)
            | (u32::from(rgb[1]) << 16)
            | (u32::from(rgb[2]) << 24)
    };
    let body = take(0xe0c3_8700, chrome);
    styles.set_style_attributes(0x9ca4, body);
    styles.set_style_attributes(0x76ec, body);
    styles.set_style_attributes(0x686c, take(0xe0c3_8728, chrome));
    styles.set_style_attributes(0x0f64, take(0xe0c3_8701, chrome));
    styles.set_style_attributes(0x3d0a, take(body, amber));
    let list = RenderDisplayList {
        nodes: vec![
            RdlNode::Attributes(TextAttributes::new(0xe0c3_8708, 0xFFFF_FFFF, 0)),
            RdlNode::Justify(Justify::Center),
        ],
    };
    styles.set_style(0x4433, &list);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_sections_build_lists() {
        let text = b"[TrueType]\nfont = 0, Arial, 10\n[Style]\nname = STYLE_A\nfont = 5\nbold = true\nitalic = false\ncolor = 135, 195, 224\njustify = Center\n[Style]\nunderline = true\njustify = middle\n";
        let styles = read_rich_styles(text);
        assert_eq!(styles.len(), 2);
        let id = style_id(b"STYLE_A");
        assert_eq!(styles[0].0, id);
        assert_eq!(
            styles[0].1.nodes,
            [
                RdlNode::Justify(Justify::Center),
                RdlNode::Attributes(TextAttributes::new(0xE0C3_8729, 0xFFFF_FFFB, 0)),
            ]
        );
        // The second section keeps the first one's ID.
        assert_eq!(styles[1].0, id);
        assert_eq!(
            styles[1].1.nodes,
            [RdlNode::Attributes(TextAttributes::new(0xFFFF_FF04, 4, 0))]
        );
        let mut collection = StyleCollection::new();
        apply_rich_styles(text, &mut collection);
        assert_eq!(collection.get(id).nodes.len(), 1);
        assert!(collection.get(id.wrapping_add(1)).nodes.is_empty());
    }

    #[test]
    fn style_ids_are_crc_ccitt() {
        // CRC-16/CCITT-FALSE of "123456789".
        assert_eq!(style_id(b"123456789"), 0x29B1);
        assert_eq!(style_id(b""), 0xFFFF);
    }

    /// `ChatRegisterTextStyles`: the NeuroNet body style 0x9ca4 is font 0
    /// in the HUD chrome; 0x3d0a is the amber over the same record; 0x4433
    /// is the chrome in font 1, centred. An ini style they share (0x828b,
    /// `STYLE_BUTTON`) is the ini's, read after them.
    #[test]
    fn the_chat_styles_give_the_body_style_and_the_ini_comes_after_them() {
        let mut styles = StyleCollection::new();
        register_chat_styles(&mut styles, [0x87, 0xC3, 0xE0], [0xF5, 0xEA, 0x52]);
        let one = |id: u16| match styles.get(id).nodes.as_slice() {
            [RdlNode::Attributes(a)] => *a,
            other => panic!("{id:#x}: {other:?}"),
        };
        assert_eq!(
            one(0x9ca4),
            TextAttributes::new(0xe0c3_8700, 0xFFFF_FFFF, 0)
        );
        assert_eq!(one(0x76ec), one(0x9ca4));
        assert_eq!(
            one(0x828b),
            TextAttributes::new(0xe0c3_8708, 0xFFFF_FFFF, 0)
        );
        assert_eq!(
            one(0x3d0a),
            TextAttributes::new(0x52ea_f500, 0xFFFF_FFFF, 0)
        );
        assert_eq!(
            one(0x686c),
            TextAttributes::new(0xe0c3_8728, 0xFFFF_FFFF, 0)
        );
        assert_eq!(
            styles.get(0x4433).nodes,
            [
                RdlNode::Attributes(TextAttributes::new(0xe0c3_8708, 0xFFFF_FFFF, 0)),
                RdlNode::Justify(Justify::Center),
            ]
        );
        let ini = b"[Style]\nname = STYLE_BUTTON\nfont = 6\ncolor = 1, 2, 3\n";
        apply_rich_styles(ini, &mut styles);
        let button = styles.get(0x828b).nodes.clone();
        let RdlNode::Attributes(button) = &button[0] else {
            panic!("{button:?}");
        };
        assert_eq!(button.attrs, 0x0302_0130);
    }
}
