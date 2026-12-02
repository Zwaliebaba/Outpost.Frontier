use game_sim::protocol::fmtstr::{FmtStr, FmtValue};
use neuron_client::ui::widescreen::Surface;
use neuron_core::catalog::{TextCatalog, TextCatalogs};

use super::super::draw::LabelText;
use super::*;
use crate::hud::caption::VibeNames;

/// A string table, with `FmtStrSprintf`'s `%s<n>` and `%d<n>` escapes.
struct Table;

impl CaptionText for Table {
    fn ids(&mut self, ids: u32) -> Vec<u16> {
        let text = match ids {
            0x4a0 => "Unknown Planet",
            0x562 => " Base",
            0x3f23 => "%s0 %s1",
            0x3f24 => "%s0 %s1-%d0",
            10 => "Police",
            11 => "Interspace",
            12 => " ",
            30 => "Newark Station",
            31 => "Planet Manhattan",
            40 => "Juni",
            41 => "Hatcher",
            42 => "Alpha",
            50 => "Defender",
            _ => "",
        };
        text.encode_utf16().collect()
    }
    fn fmt(&mut self, fmt: &FmtStr, chars: usize) -> Vec<u16> {
        let template = String::from_utf16_lossy(&self.ids(fmt.mad_lib_id));
        let mut out = String::new();
        let mut it = template.chars();
        while let Some(c) = it.next() {
            if c != '%' {
                out.push(c);
                continue;
            }
            let code = it.next().unwrap_or(' ');
            let index = it.next().and_then(|d| d.to_digit(10)).unwrap_or(0);
            for v in &fmt.values {
                if let FmtValue::Value { tag, flags, value } = v
                    && u32::from(*flags) == index
                    && *tag == code as u16
                {
                    out.push_str(&if code == 's' {
                        String::from_utf16_lossy(&self.ids(*value))
                    } else {
                        value.to_string()
                    });
                }
            }
        }
        let mut units: Vec<u16> = out.encode_utf16().collect();
        units.truncate(chars - 1);
        units
    }
}

fn s(text: &[u16]) -> String {
    String::from_utf16_lossy(text)
}

/// An NPC fighter of the Police (`BuildNpcName`'s names), a leader with a
/// designation when `first` is given.
fn npc_ship(first: Option<u32>) -> LabelObject {
    let mut name1 = FmtStr::new(0);
    if let Some(desig) = first {
        name1 = FmtStr::new(0x3f24);
        name1.append_string(10);
        name1.append_string(desig);
        name1.append_int(3);
    }
    let mut name2 = FmtStr::new(0x3f23);
    name2.append_string(40);
    name2.append_string(41);
    LabelObject {
        id: 0x100,
        loot_units: 1,
        ship: true,
        caption: CaptionObject {
            type_bits: 0x1_0000,
            ids_name: 50,
            eq_obj: true,
            affiliation: Some(1),
            short_name: 10,
            names: Some(VibeNames {
                name1,
                name2,
                display_name: Vec::new(),
            }),
            ..CaptionObject::default()
        },
        toughness: 7,
        ..LabelObject::default()
    }
}

/// A planet (type 1, no `CEqObj` face here), unvisited or not.
fn planet(unvisited: bool) -> LabelObject {
    LabelObject {
        id: 0x200,
        loot_units: 1,
        unvisited,
        caption: CaptionObject {
            type_bits: 0x1,
            ids_name: 31,
            ..CaptionObject::default()
        },
        ..LabelObject::default()
    }
}

/// A docked station: its faction's base caption names it.
fn base() -> LabelObject {
    LabelObject {
        id: 0x300,
        loot_units: 1,
        docked: true,
        caption: CaptionObject {
            type_bits: 0x100,
            ids_name: 30,
            eq_obj: true,
            affiliation: Some(2),
            short_name: 11,
            docking_base: 5,
            ..CaptionObject::default()
        },
        ..LabelObject::default()
    }
}

#[test]
fn an_npc_ships_caption_is_its_faction_and_its_pilot() {
    let mut t = Table;
    // Mode 1 without the short name: the pilot; the faction in front.
    assert_eq!(
        s(&target_caption(&npc_ship(None), None, &mut t).unwrap()),
        "Police - Juni Hatcher"
    );
    // A leader's location line is the pilot as well.
    assert_eq!(
        s(&target_caption(&npc_ship(Some(42)), None, &mut t).unwrap()),
        "Police - Juni Hatcher"
    );
    // A lone space and the two left-out short names give no faction.
    for short in [12, 0x30386, 0x303b8] {
        let mut ship = npc_ship(None);
        ship.caption.short_name = short;
        assert_eq!(
            s(&target_caption(&ship, None, &mut t).unwrap()),
            "Juni Hatcher"
        );
    }
    // Without an affiliation the caption alone, and it fails for an NPC.
    let mut ship = npc_ship(None);
    ship.caption.affiliation = None;
    assert_eq!(target_caption(&ship, None, &mut t), None);
}

#[test]
fn a_solars_caption_is_its_name_or_unvisited_its_type() {
    let mut t = Table;
    assert_eq!(
        s(&target_caption(&planet(false), None, &mut t).unwrap()),
        "Planet Manhattan"
    );
    assert_eq!(
        s(&target_caption(&planet(true), None, &mut t).unwrap()),
        "Unknown Planet"
    );
    // A nameless solar has no caption.
    let mut nameless = planet(false);
    nameless.caption.ids_name = 0;
    assert_eq!(target_caption(&nameless, None, &mut t), None);
}

#[test]
fn a_docked_bases_caption_is_its_location_line() {
    let mut t = Table;
    assert_eq!(
        s(&target_caption(&base(), None, &mut t).unwrap()),
        "Newark Station"
    );
}

#[test]
fn the_toughness_text_is_shown_from_0_to_9999() {
    let text = |t| toughness_text(t).map(|v| s(&v));
    assert_eq!(text(0).as_deref(), Some("0"));
    assert_eq!(text(17).as_deref(), Some("17"));
    assert_eq!(text(9999).as_deref(), Some("9999"));
    assert_eq!(text(10000), None);
    assert_eq!(text(-1), None);
}

#[test]
fn the_tooltip_names_the_object_or_an_unvisited_solars_type() {
    let mut t = Table;
    // An NPC ship: its mode 2 caption with the faction, keyed by its id,
    // with its `ids_name`.
    let tip = object_tooltip(&npc_ship(None), -0x101, None, &mut t).unwrap();
    assert_eq!(tip.key, HoverKey::Ids(0x100));
    assert_eq!(tip.ids_alt, 50);
    assert_eq!(s(tip.caption.as_deref().unwrap()), "Police - Juni Hatcher");
    assert!(!tip.live);
    // A leader's mode 2 caption has both lines.
    let tip = object_tooltip(&npc_ship(Some(42)), 0, None, &mut t).unwrap();
    assert_eq!(
        s(tip.caption.as_deref().unwrap()),
        "Police Alpha-3\nJuni Hatcher"
    );
    // An unvisited solar: its type, keyed by the key given, no caption.
    let tip = object_tooltip(&planet(true), !0x200, None, &mut t).unwrap();
    assert_eq!(tip.key, HoverKey::Ids(!0x200));
    assert_eq!(tip.ids_alt, 0x4a0);
    assert_eq!(tip.caption, None);
    // A visited planet: its name (mode 2 with its location line).
    let tip = object_tooltip(&planet(false), !0x200, None, &mut t).unwrap();
    assert_eq!(tip.key, HoverKey::Ids(0x200));
    assert!(s(tip.caption.as_deref().unwrap()).starts_with("Planet Manhattan\n"));
    // No caption, no tooltip.
    let mut nameless = planet(false);
    nameless.caption.ids_name = 0;
    assert_eq!(object_tooltip(&nameless, 0, None, &mut t), None);
}

fn ui() -> Ui {
    let mut ui = Ui::new(Surface::new(1024, 768));
    let mut catalog = TextCatalog::new();
    for (ids, text) in [(11_u16, "Interspace"), (30, "Newark Station")] {
        catalog
            .add_string(ids, text.encode_utf16().collect())
            .unwrap();
    }
    let mut catalogs = TextCatalogs::new();
    catalogs.register(Some(catalog));
    ui.catalogs = Some(std::rc::Rc::new(catalogs));
    ui
}

fn captions() -> Captions {
    Captions {
        target_name: Some(super::super::draw::new_label_text()),
        target_info: Some(super::super::draw::new_label_text()),
        toughness: Some(super::super::draw::new_label_text()),
        ..Captions::default()
    }
}

fn empty(text: Option<&[u16]>) -> bool {
    text.is_none_or(<[u16]>::is_empty)
}

#[test]
fn the_caption_is_rebuilt_only_when_its_keys_change() {
    let mut ui = ui();
    let mut captions = captions();
    let mut labels = TargetLabels::default();
    let station = base();
    let which = labels.update_caption(&mut ui, &mut captions, &station, None, 0.1);
    assert_eq!(which, CaptionString::Name);
    assert_eq!(
        s(captions.text(LabelText::TargetName).unwrap()),
        "Newark Station"
    );
    assert_eq!(
        (labels.cache_id, labels.cache_units, labels.cache_visited),
        (0x300, 1, 1)
    );
    // The same keys keep the string, even when the name has changed.
    let mut renamed = base();
    renamed.caption.ids_name = 11;
    labels.update_caption(&mut ui, &mut captions, &renamed, None, 0.1);
    assert_eq!(
        s(captions.text(LabelText::TargetName).unwrap()),
        "Newark Station"
    );
    // Another id rebuilds it; a failed caption clears the keys and the
    // string.
    renamed.id = 0x301;
    labels.update_caption(&mut ui, &mut captions, &renamed, None, 0.1);
    assert_eq!(
        s(captions.text(LabelText::TargetName).unwrap()),
        "Interspace"
    );
    let mut nameless = planet(false);
    nameless.caption.ids_name = 0;
    labels.update_caption(&mut ui, &mut captions, &nameless, None, 0.1);
    assert_eq!(
        (labels.cache_id, labels.cache_units, labels.cache_visited),
        (0, -1, -1)
    );
}

#[test]
fn a_type_0x80_caption_expires_after_ten_seconds_at_twice_the_frame_time() {
    let mut ui = ui();
    let mut captions = captions();
    let mut labels = TargetLabels::default();
    let mut ring = base();
    ring.caption.type_bits = 0x80;
    labels.update_caption(&mut ui, &mut captions, &ring, None, 2.0);
    assert_eq!(labels.cache_timer, 4.0);
    assert_eq!(labels.cache_id, 0x300);
    labels.update_caption(&mut ui, &mut captions, &ring, None, 2.0);
    assert_eq!(labels.cache_id, 0x300);
    // 8 + 2 is not past 10; 12 is.
    labels.update_caption(&mut ui, &mut captions, &ring, None, 2.0);
    assert_eq!(labels.cache_id, 0);
    // The next frame rebuilds it and resets the timer.
    labels.update_caption(&mut ui, &mut captions, &ring, None, 0.5);
    assert_eq!((labels.cache_id, labels.cache_timer), (0x300, 1.0));
}

#[test]
fn a_player_owned_ship_uses_the_info_string() {
    let mut ui = ui();
    let mut captions = captions();
    let mut labels = TargetLabels::default();
    let mut ship = npc_ship(None);
    ship.caption.owner_player = 3;
    ship.caption.names.as_mut().unwrap().display_name = "Trent".encode_utf16().collect();
    let which = labels.update_caption(&mut ui, &mut captions, &ship, None, 0.1);
    assert_eq!(which, CaptionString::Info);
    // The short name's text is not in this table: an empty faction is
    // followed by " - " all the same.
    assert_eq!(s(captions.text(LabelText::TargetInfo).unwrap()), " - Trent");
    assert!(empty(captions.text(LabelText::TargetName)));
}

#[test]
fn the_toughness_string_follows_its_key() {
    let mut ui = ui();
    let mut captions = captions();
    let mut labels = TargetLabels::default();
    labels.update_toughness(&mut ui, &mut captions, 12);
    assert_eq!(s(captions.text(LabelText::Toughness).unwrap()), "12");
    assert_eq!(labels.toughness_key, 12);
    // Out of range: emptied with the key kept, so the old value does not
    // come back until another value does.
    labels.update_toughness(&mut ui, &mut captions, 10000);
    assert!(empty(captions.text(LabelText::Toughness)));
    assert_eq!(labels.toughness_key, 12);
    labels.update_toughness(&mut ui, &mut captions, 12);
    assert!(empty(captions.text(LabelText::Toughness)));
    labels.update_toughness(&mut ui, &mut captions, 3);
    assert_eq!(s(captions.text(LabelText::Toughness).unwrap()), "3");
}
